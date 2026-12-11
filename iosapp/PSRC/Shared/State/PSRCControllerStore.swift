import Foundation
import GameController
import Observation

@MainActor
@Observable
final class PSRCControllerStore {
    private static let storageKey = "com.xuasir.psrc.ios.controller.v2"
    private let defaults: UserDefaults

    var connectedControllers: [PSConnectedControllerInfo] = []
    var inputSnapshot: PSControllerInputSnapshot = PSControllerInputSnapshot()
    var isPollingActive: Bool = false

    var preferences: PSControllerPreferences {
        didSet {
            guard oldValue != preferences else { return }
            persist(); updateSensors()
            if oldValue.rumbleIntensity != preferences.rumbleIntensity
                || oldValue.enhancedControllerHaptics != preferences.enhancedControllerHaptics
                || oldValue.adaptiveTriggerFollowConsole != preferences.adaptiveTriggerFollowConsole
                || oldValue.adaptiveTriggerStrength != preferences.adaptiveTriggerStrength {
                feedback.stop()
            }
            onConfigurationChanged?(); publishVirtualInput()
        }
    }

    @ObservationIgnored private nonisolated(unsafe) var observerTokens: [NSObjectProtocol] = []
    var selectedControllerID: String?
    var feedbackError: String?
    private(set) var feedbackStopCount: UInt64 = 0
    @ObservationIgnored private var hardware: [String: GCController] = [:]
    @ObservationIgnored private var automaticSelection = true
    @ObservationIgnored private var deviceGeneration: UInt64 = 1
    @ObservationIgnored private var rawPhysicalInput = PSControllerInputSnapshot()
    @ObservationIgnored private var lastPublication = Date.distantPast
    @ObservationIgnored private var feedback = PSControllerFeedback()
    @ObservationIgnored var onPhysicalButton: ((PSDualSenseButton) -> Void)?
    @ObservationIgnored private var attitudeReference: [Float]?
    @ObservationIgnored var onRawInput: ((PSControllerInputSnapshot, UInt8, UInt64) -> Void)?
    @ObservationIgnored var onConfigurationChanged: (() -> Void)?
    @ObservationIgnored var onDiagnostic: ((String) -> Void)?
    @ObservationIgnored var onMotionReset: (() -> Void)?
    @ObservationIgnored var onMicrophoneToggle: (() -> Void)?
    @ObservationIgnored private var microphoneButtonHeld = false
    @ObservationIgnored private var pollingTask: Task<Void, Never>?
    @ObservationIgnored private var rawVirtualInput = PSControllerInputSnapshot()
    @ObservationIgnored var onVirtualInput: ((PSControllerInputSnapshot) -> Void)?
    @ObservationIgnored private var quickButtons: Set<PSDualSenseButton> = []
    @ObservationIgnored private var quickTasks: [PSDualSenseButton: Task<Void, Never>] = [:]
    private(set) var virtualInputSnapshot = PSControllerInputSnapshot()

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let initial = PSControllerPreferences()
        if let data = defaults.data(forKey: Self.storageKey),
           let saved = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let baseData = try? JSONEncoder().encode(initial),
           var base = try? JSONSerialization.jsonObject(with: baseData) as? [String: Any] {
            base.merge(saved) { _, saved in saved }
            self.preferences = (try? JSONSerialization.data(withJSONObject: base)).flatMap {try? JSONDecoder().decode(PSControllerPreferences.self, from: $0)} ?? initial
        } else { self.preferences = initial }
        refreshConnectedControllers()
        startControllerObservers()
    }

    deinit {
        for token in observerTokens {
            NotificationCenter.default.removeObserver(token)
        }
    }

    var hasPhysicalControllerConnected: Bool {
        !connectedControllers.isEmpty
    }

    var selectedController: PSConnectedControllerInfo? { connectedControllers.first { $0.id == selectedControllerID } }
    func refreshConnectedControllers() {
        let previousSelection = selectedControllerID
        let connected = GCController.controllers().filter { $0.extendedGamepad != nil }
        for (id, controller) in hardware where !connected.contains(where: { $0 === controller }) {
            controller.extendedGamepad?.valueChangedHandler = nil; controller.motion?.valueChangedHandler = nil
            microphoneButton(controller)?.pressedChangedHandler = nil
            configureTouchpadHandlers(controller, id: nil)
            controller.motion?.sensorsActive = false; hardware.removeValue(forKey: id)
            if selectedControllerID == id { feedback.stop(); attitudeReference = nil; selectedControllerID = nil; deviceGeneration &+= 1; rawPhysicalInput = .init(); onRawInput?(rawPhysicalInput, 1, deviceGeneration) }
        }
        for controller in connected where !hardware.values.contains(where: { $0 === controller }) {
            let id = UUID().uuidString; hardware[id] = controller; controller.handlerQueue = .main
            controller.extendedGamepad?.valueChangedHandler = { [weak self, weak controller] _, _ in
                MainActor.assumeIsolated { guard let controller else { return }; self?.sample(controller, id: id) }
            }
            microphoneButton(controller)?.pressedChangedHandler = { [weak self] _, _, pressed in
                MainActor.assumeIsolated {
                    guard let self, self.selectedControllerID == id else {return}
                    self.sampleMicrophoneButton(pressed: pressed)
                }
            }
            controller.motion?.valueChangedHandler = { [weak self, weak controller] _ in
                MainActor.assumeIsolated { guard let controller else { return }; self?.sample(controller, id: id) }
            }
            configureTouchpadHandlers(controller, id: id)
            if selectedControllerID == nil && automaticSelection { selectedControllerID = id; deviceGeneration &+= 1 }
        }
        connectedControllers = hardware.map { id, controller in
            let level = controller.battery?.batteryLevel ?? -1
            return PSConnectedControllerInfo(id: id, productName: controller.vendorName ?? "Game Controller", vendorCategory: controller.productCategory,
                batteryLevel: level >= 0 ? level : nil, supportsHaptics: controller.haptics != nil,
                supportsAdaptiveTriggers: controller.extendedGamepad is GCDualSenseGamepad,
                supportsMotion: controller.motion.map { $0.hasRotationRate || $0.hasAttitude } ?? false, supportsTouchpad: controller.extendedGamepad is GCDualSenseGamepad || controller.extendedGamepad is GCDualShockGamepad)
        }.sorted { $0.productName < $1.productName }
        updateSensors()
        if previousSelection != selectedControllerID { microphoneButtonHeld = false; onConfigurationChanged?() }
        if let id = selectedControllerID, let controller = hardware[id] { sample(controller, id: id) }
        if connectedControllers.isEmpty { stopInputPolling() }
    }
    func selectController(_ id: String?) {
        microphoneButtonHeld = false
        feedback.stop(); automaticSelection = id != nil; attitudeReference = nil; selectedControllerID = id; deviceGeneration &+= 1; rawPhysicalInput = .init()
        onRawInput?(rawPhysicalInput, 1, deviceGeneration); updateSensors(); onConfigurationChanged?()
        if let id, let controller = hardware[id] { sample(controller, id: id) }
    }
    private func updateSensors() {
        for (id, controller) in hardware {controller.motion?.sensorsActive = id == selectedControllerID && preferences.gyroscopeEnabled}
    }
    func startInputPolling() {
        guard !connectedControllers.isEmpty, pollingTask == nil else { return }
        isPollingActive = true
        pollingTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {self?.refreshRawInput(); try? await Task.sleep(for: .milliseconds(100))}
        }
    }
    func refreshRawInput() {
        if let id = selectedControllerID, let controller = hardware[id] {sample(controller, id: id)}
        else {onRawInput?(.init(), 1, deviceGeneration)}
        var raw = rawVirtualInput; raw.pressedButtons.formUnion(quickButtons)
        raw.l2Pressure = raw.pressedButtons.contains(.l2) ? 1 : raw.l2Pressure; raw.r2Pressure = raw.pressedButtons.contains(.r2) ? 1 : raw.r2Pressure
        onRawInput?(raw, 0, deviceGeneration)
    }
    var nativeConfiguration: [String: Any] {
        let motion = selectedControllerID.flatMap {hardware[$0]?.motion}
        let order = PSDualSenseButton.protocolOrder
        let mapping = order.enumerated().map { index, button in preferences.buttonRemapping[button].flatMap {order.firstIndex(of: $0)} ?? index }
        func combo(_ buttons: [PSDualSenseButton]) -> UInt32 { buttons.reduce(0) {mask, button in guard let i = order.firstIndex(of: button), i < 18 else { return mask }; return mask | UInt32(1 << i)} }
        return ["mapping": mapping, "deadzone": min(0.5, max(0, preferences.stickDeadzone)), "swapCrossCircle": preferences.swapCrossAndCircle,
            "gyro": preferences.gyroscopeEnabled, "motionFusion": motion.map { !$0.hasAttitude && $0.hasRotationRate } ?? false, "rumble": preferences.rumbleIntensity.controllerGain,
            "enhancedHaptics": preferences.enhancedControllerHaptics, "menuCombo": preferences.streamMenuShortcutEnabled ? combo(preferences.streamMenuCombo) : 0,
            "dpadTouch": preferences.dpadTouchpadEmulationEnabled, "dpadTouchCombo": combo(preferences.dpadTouchpadToggleCombo)]
    }
    var capabilitySummary: String {
        guard let id = selectedControllerID, let controller = hardware[id] else {return "controller_capabilities selected=none"}
        let motion = controller.motion
        let buttons = controller.physicalInputProfile.buttons.keys.sorted().joined(separator: ",")
        return "controller_capabilities category=\(controller.productCategory) haptics=\(controller.haptics != nil) localities=\(controller.haptics?.supportedLocalities.map { $0.rawValue }.sorted().joined(separator: ",") ?? "") triggers=\(controller.extendedGamepad is GCDualSenseGamepad) rotationRate=\(motion?.hasRotationRate ?? false) attitude=\(motion?.hasAttitude ?? false) sensorsActive=\(motion?.sensorsActive ?? false) motionFusion=\(nativeConfiguration["motionFusion"] ?? false) muteButton=\(microphoneButton(controller) != nil) buttons=\(buttons) myMac=\(ProcessInfo.processInfo.isiOSAppOnMac)"
    }
    var supportsMicrophoneButton: Bool {selectedControllerID.flatMap {hardware[$0]}.map {microphoneButton($0) != nil} ?? false}
    private func microphoneButton(_ controller: GCController) -> GCControllerButtonInput? {
        controller.physicalInputProfile.buttons.sorted { $0.key < $1.key }.first { key, button in
            Self.isMicrophoneButton(key) || button.aliases.contains(where: Self.isMicrophoneButton)
        }?.value
    }
    static func isMicrophoneButton(_ alias: String) -> Bool {
        let name = alias.lowercased().filter {$0.isLetter}
        return name.contains("mute") || name.contains("microphone") || ["mic", "禁音", "静音"].contains(name)
    }
    func sampleMicrophoneButton(pressed: Bool) {
        // 与 example 一致，在完整按下/释放后切换本地会话语音。
        if microphoneButtonHeld && !pressed {onDiagnostic?("controller_microphone_toggle"); onMicrophoneToggle?()}
        microphoneButtonHeld = pressed
    }
    func setGameplayActive(_ active: Bool) {
        for (id, controller) in hardware {
            let state: GCControllerElement.SystemGestureState = active && id == selectedControllerID ? .disabled : .enabled
            controller.extendedGamepad?.buttonMenu.preferredSystemGestureState = state
            controller.extendedGamepad?.buttonOptions?.preferredSystemGestureState = state
            controller.extendedGamepad?.buttonHome?.preferredSystemGestureState = state
        }
    }
    func stopFeedback() { feedbackStopCount &+= 1; feedback.stop() }
    func consumeFeedback(_ packet: PSNativeMediaPacket) {
        guard let id = selectedControllerID, let controller = hardware[id] else { return }
        do {
            try feedback.consume(packet, controller: controller, preferences: preferences)
            if feedback.motionReset {
                if let motion = controller.motion, motion.hasAttitude {
                    let q = motion.attitude; attitudeReference = [Float(q.x), Float(q.y), Float(q.z), Float(q.w)]
                }
                onMotionReset?()
            }
        } catch {
            let message = String(describing: error)
            if feedbackError != message { onDiagnostic?("controller_feedback_error=\(message)") }
            feedbackError = psLocalizedString("controller.haptics.error_unavailable")
        }
    }
    func testRumble() {
        guard let id = selectedControllerID, let controller = hardware[id] else {
            feedbackError = psLocalizedString("controller.haptics.error_no_controller")
            return
        }
        let intensity = Float(preferences.rumbleIntensity.controllerGain) * 0.4
        do {
            try feedback.test(controller: controller, intensity: intensity)
            feedbackError = nil
        } catch {
            onDiagnostic?("controller_feedback_test_error=\(String(describing: error))")
            feedbackError = psLocalizedString("controller.haptics.error_unavailable")
        }
    }
    func stopInputPolling() {
        pollingTask?.cancel()
        pollingTask = nil
        isPollingActive = false
    }

    // MARK: - 虚拟测试与按键映射

    func setSimulatedButton(_ button: PSDualSenseButton, pressed: Bool) {
        if pressed {
            rawVirtualInput.pressedButtons.insert(button)
        } else {
            rawVirtualInput.pressedButtons.remove(button)
        }
        publishVirtualInput()
    }

    func updateSimulatedSticks(leftX: Double, leftY: Double, rightX: Double, rightY: Double) {
        rawVirtualInput.leftStickX = leftX
        rawVirtualInput.leftStickY = leftY
        rawVirtualInput.rightStickX = rightX
        rawVirtualInput.rightStickY = rightY
        publishVirtualInput()
    }

    func updateTouchpad(active: Bool, x: Double, y: Double) {
        rawVirtualInput.touchpadActive = active
        rawVirtualInput.touchpadX = min(max(x, 0), 1)
        rawVirtualInput.touchpadY = min(max(y, 0), 1)
        publishVirtualInput()
    }

    func applyVirtualInput(_ snapshot: PSControllerInputSnapshot) {
        rawVirtualInput = snapshot
        publishVirtualInput()
    }

    func resetVirtualInput() {
        for task in quickTasks.values { task.cancel() }
        quickTasks.removeAll(); quickButtons.removeAll()
        rawVirtualInput = PSControllerInputSnapshot()
        publishVirtualInput()
    }

    func pulseVirtualButton(_ button: PSDualSenseButton) {
        quickTasks[button]?.cancel(); quickButtons.insert(button); publishVirtualInput()
        quickTasks[button] = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled, let self else { return }
            self.quickButtons.remove(button); self.quickTasks.removeValue(forKey: button); self.publishVirtualInput()
        }
    }

    private func publishVirtualInput() {
        var output = rawVirtualInput
        // 聚合原始按键后再映射，多个来源指向同一目标时按住状态保持完整。
        output.pressedButtons = Set(rawVirtualInput.pressedButtons.union(quickButtons).map(effectiveButton))
        output.l2Pressure = output.pressedButtons.contains(.l2) ? 1 : 0
        output.r2Pressure = output.pressedButtons.contains(.r2) ? 1 : 0
        virtualInputSnapshot = output
        inputSnapshot = output
        onVirtualInput?(output)
        var raw = rawVirtualInput; raw.pressedButtons.formUnion(quickButtons)
        raw.l2Pressure = raw.pressedButtons.contains(.l2) ? 1 : raw.l2Pressure; raw.r2Pressure = raw.pressedButtons.contains(.r2) ? 1 : raw.r2Pressure
        onRawInput?(raw, 0, deviceGeneration)
    }

    func remap(source: PSDualSenseButton, to target: PSDualSenseButton) {
        if source == target {
            preferences.buttonRemapping.removeValue(forKey: source)
        } else {
            preferences.buttonRemapping[source] = target
        }
    }

    func resetMappings() {
        preferences.buttonRemapping.removeAll()
        preferences.swapCrossAndCircle = false
    }

    func effectiveButton(for input: PSDualSenseButton) -> PSDualSenseButton {
        if let custom = preferences.buttonRemapping[input] {
            return custom
        }
        if preferences.swapCrossAndCircle {
            if input == .cross { return .circle }
            if input == .circle { return .cross }
        }
        return input
    }

    // MARK: - 内部硬件采样与通知

    private func startControllerObservers() {
        let connectToken = NotificationCenter.default.addObserver(
            forName: .GCControllerDidConnect,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in
                self?.refreshConnectedControllers()
            }
        }
        let disconnectToken = NotificationCenter.default.addObserver(
            forName: .GCControllerDidDisconnect,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in
                self?.refreshConnectedControllers()
            }
        }
        observerTokens = [connectToken, disconnectToken]
    }

    private func sample(_ controller: GCController, id: String) {
        guard id == selectedControllerID, hardware[id] === controller, let gamepad = controller.extendedGamepad else { return }
        sampleMicrophoneButton(pressed: microphoneButton(controller)?.isPressed ?? false)
        var snapshot = PSControllerInputSnapshot()
        let buttons: [(PSDualSenseButton, GCControllerButtonInput?)] = [(.cross, gamepad.buttonA), (.circle, gamepad.buttonB), (.square, gamepad.buttonX), (.triangle, gamepad.buttonY),
            (.dpadUp, gamepad.dpad.up), (.dpadDown, gamepad.dpad.down), (.dpadLeft, gamepad.dpad.left), (.dpadRight, gamepad.dpad.right),
            (.l1, gamepad.leftShoulder), (.r1, gamepad.rightShoulder), (.l3, gamepad.leftThumbstickButton), (.r3, gamepad.rightThumbstickButton),
            (.options, gamepad.buttonMenu), (.create, gamepad.buttonOptions), (.ps, gamepad.buttonHome)]
        for (button, value) in buttons where value?.isPressed == true {
            let target = preferences.mapButtonsByPosition ? button : Self.faceButton(symbol: value?.unmappedSfSymbolsName, position: button)
            snapshot.pressedButtons.insert(target)
        }
        snapshot.leftStickX = Double(gamepad.leftThumbstick.xAxis.value); snapshot.leftStickY = Double(gamepad.leftThumbstick.yAxis.value)
        snapshot.rightStickX = Double(gamepad.rightThumbstick.xAxis.value); snapshot.rightStickY = Double(gamepad.rightThumbstick.yAxis.value)
        snapshot.l2Pressure = Double(gamepad.leftTrigger.value); snapshot.r2Pressure = Double(gamepad.rightTrigger.value)
        if snapshot.l2Pressure > 0 {snapshot.pressedButtons.insert(.l2)}; if snapshot.r2Pressure > 0 {snapshot.pressedButtons.insert(.r2)}
        let pads: [GCControllerDirectionPad]
        if let g = gamepad as? GCDualSenseGamepad {pads = [g.touchpadPrimary, g.touchpadSecondary]; if g.touchpadButton.isPressed {snapshot.pressedButtons.insert(.touchpadClick)}}
        else if let g = gamepad as? GCDualShockGamepad {pads = [g.touchpadPrimary, g.touchpadSecondary]; if g.touchpadButton.isPressed {snapshot.pressedButtons.insert(.touchpadClick)}}
        else {pads = []}
        // 系统提供触点生命周期时保留中心接触；旧方向轴接口沿公开坐标语义回退。
        for (index, pad) in pads.enumerated() {
            let touch = touchpads(controller).first { $0.touchSurface === pad }
            guard Self.touchIsActive(state: touch?.touchState, x: pad.xAxis.value, y: pad.yAxis.value) else { continue }
            snapshot.touches.append(.init(id: UInt8(index), x: Double((pad.xAxis.value + 1) * 0.5), y: Double((1 - pad.yAxis.value) * 0.5)))
        }
        snapshot.touchpadActive = !snapshot.touches.isEmpty
        if let touch = snapshot.touches.first {snapshot.touchpadX = touch.x; snapshot.touchpadY = touch.y}
        if let m = controller.motion, preferences.gyroscopeEnabled {
            let r = m.rotationRate, a = m.acceleration, q = m.attitude
            snapshot.gyro = [Float(r.x), Float(r.y), Float(r.z)]; snapshot.accel = [Float(a.x), Float(a.y), Float(a.z)]
            snapshot.orientation = [Float(q.x), Float(q.y), Float(q.z), Float(q.w)]
        }
        let rising = snapshot.pressedButtons.subtracting(rawPhysicalInput.pressedButtons)
        if let button = PSDualSenseButton.protocolOrder.first(where: {rising.contains($0)}) {onPhysicalButton?(button)}
        if let q = attitudeReference {
            let x = snapshot.orientation[0], y = snapshot.orientation[1], z = snapshot.orientation[2], w = snapshot.orientation[3]
            let rx = -q[0], ry = -q[1], rz = -q[2], rw = q[3]
            snapshot.orientation = [rw*x + rx*w + ry*z - rz*y, rw*y - rx*z + ry*w + rz*x, rw*z + rx*y - ry*x + rz*w, rw*w - rx*x - ry*y - rz*z]
        }
        rawPhysicalInput = snapshot; onRawInput?(snapshot, 1, deviceGeneration)
        if Date().timeIntervalSince(lastPublication) >= 0.1 {
            lastPublication = Date(); snapshot.pressedButtons = Set(snapshot.pressedButtons.map(effectiveButton)); inputSnapshot = snapshot
        }
    }

    static func faceButton(symbol: String?, position: PSDualSenseButton) -> PSDualSenseButton {
        guard [.cross, .circle, .square, .triangle].contains(position) else { return position }
        switch symbol?.split(separator: ".").first {
        case "a", "xmark": return .cross
        case "b", "circle": return .circle
        case "x", "square": return .square
        case "y", "triangle": return .triangle
        default: return position
        }
    }

    static func touchIsActive(state: GCControllerTouchpad.TouchState?, x: Float, y: Float) -> Bool {
        if let state { return state != .up }
        return x != 0 || y != 0
    }

    private func touchpads(_ controller: GCController) -> [GCControllerTouchpad] {
        var result = Array(controller.physicalInputProfile.allTouchpads)
        let gamepad = controller.extendedGamepad
        let pads: [GCControllerDirectionPad]
        if let g = gamepad as? GCDualSenseGamepad { pads = [g.touchpadPrimary, g.touchpadSecondary] }
        else if let g = gamepad as? GCDualShockGamepad { pads = [g.touchpadPrimary, g.touchpadSecondary] }
        else { pads = [] }
        for pad in pads {
            if let touch = pad.collection as? GCControllerTouchpad, !result.contains(where: { $0 === touch }) { result.append(touch) }
        }
        return result
    }

    private func configureTouchpadHandlers(_ controller: GCController, id: String?) {
        for touch in touchpads(controller) {
            touch.reportsAbsoluteTouchSurfaceValues = true
            if let id {
                touch.touchDown = { [weak self, weak controller] _, _, _, _, _ in
                    MainActor.assumeIsolated { guard let controller else { return }; self?.sample(controller, id: id) }
                }
                touch.touchMoved = touch.touchDown; touch.touchUp = touch.touchDown
            } else { touch.touchDown = nil; touch.touchMoved = nil; touch.touchUp = nil }
        }
    }

    private func persist() {
        if let data = try? JSONEncoder().encode(preferences) {
            defaults.set(data, forKey: Self.storageKey)
        }
    }
}
