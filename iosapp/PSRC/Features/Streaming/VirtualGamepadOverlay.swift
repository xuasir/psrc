import SwiftUI
import UIKit

struct PSVirtualGamepadOverlay: View {
    let mode: PSTouchOverlayMode
    let opacity: Double
    let scale: Double
    let hapticsEnabled: Bool
    @Bindable var controllerStore: PSRCControllerStore

    var body: some View {
        let preferences = controllerStore.preferences
        let style = mode == .fullGamepad ? preferences.gamepadStyle : .dualSense
        PSVirtualGamepadSurface(
            mode: mode, style: style, opacity: opacity, scale: scale,
            hapticsEnabled: hapticsEnabled,
            tapToClick: preferences.touchpadTapToClick,
            layouts: preferences.layouts(for: style),
            onInput: controllerStore.applyVirtualInput
        )
        .ignoresSafeArea()
        .accessibilityIdentifier("stream-virtual-gamepad")
    }
}

/// 参考 xbxrc：竖屏使用下半区，横屏左右分区；触摸空白透传给画面菜单。
enum PSVirtualGamepadGeometry {
    enum Kind: Equatable {
        case button(PSDualSenseButton), dpad, stick(left: Bool), touchpad, touchpadPoint
        var id: String {
            switch self {
            case .button(let button): button.rawValue
            case .dpad: "dpad"
            case .stick(let left): left ? "leftStick" : "rightStick"
            case .touchpad, .touchpadPoint: "touchpad"
            }
        }
        var label: String {
            switch self {
            case .button(let button): button.symbolLabel
            case .dpad: psLocalizedString("controller.virtual.dpad")
            case .stick(let left): psLocalizedString(left ? "controller.virtual.left_stick" : "controller.virtual.right_stick")
            case .touchpad, .touchpadPoint: psLocalizedString("stream.touchpad.label")
            }
        }
    }
    struct Control: Equatable {
        let kind: Kind
        let frame: CGRect
        var hidden: Bool = false
        // 融合布局的摇杆触区随视口划分。
        var inputRegion: CGRect?
        var id: String { kind.id }
        var isAimRegion: Bool { inputRegion != nil && kind == .stick(left: false) }
        var label: String {
            guard inputRegion != nil, case .stick(let left) = kind else { return kind.label }
            return psLocalizedString(left ? "controller.layout.fusion.move" : "controller.layout.fusion.aim")
        }
    }
    static func safeBounds(size: CGSize, insets: UIEdgeInsets) -> CGRect {
        CGRect(x: max(14, insets.left + 10), y: max(12, insets.top),
               width: max(44, size.width - max(14, insets.left + 10) - max(14, insets.right + 10)),
               height: max(44, size.height - max(12, insets.top) - max(12, insets.bottom)))
    }
    static func controls(size: CGSize, insets: UIEdgeInsets, mode: PSTouchOverlayMode, scale: Double,
                         style: PSVirtualGamepadStyle = .dualSense, layout: PSVirtualGamepadLayout = .init(),
                         includesHidden: Bool = false) -> [Control] {
        guard mode != .hidden, size.width > 0, size.height > 0 else { return [] }
        let safe = safeBounds(size: size, insets: insets)
        let usesFusion = style == .fusion && mode == .fullGamepad
        var base = usesFusion ? fusionControls(size: size, safe: safe, scale: scale)
            : standardControls(size: size, insets: insets, mode: mode,
                               scale: layout.preset == .compact ? scale * 0.85 : scale)
        if !usesFusion, layout.preset == .sticksFirst, let pad = base.firstIndex(where: { $0.kind == .dpad }),
           let stick = base.firstIndex(where: { $0.kind == .stick(left: true) }) {
            let padFrame = base[pad].frame, stickFrame = base[stick].frame
            base[pad] = .init(kind: .dpad, frame: CGRect(x: stickFrame.midX - padFrame.width / 2, y: stickFrame.midY - padFrame.height / 2, width: padFrame.width, height: padFrame.height))
            base[stick] = .init(kind: .stick(left: true), frame: CGRect(x: padFrame.midX - stickFrame.width / 2, y: padFrame.midY - stickFrame.height / 2, width: stickFrame.width, height: stickFrame.height))
        }
        return base.compactMap { control in
            let placement = layout.controls[control.id] ?? .init()
            guard includesHidden || !placement.hidden else { return nil }
            if control.inputRegion != nil {
                var region = control
                region.hidden = placement.hidden
                return region
            }
            func finite(_ value: Double?, fallback: Double) -> Double { value.flatMap { $0.isFinite ? $0 : nil } ?? fallback }
            let width = min(safe.width, max(44, control.frame.width))
            let height = min(safe.height, max(44, control.frame.height))
            let x = safe.minX + finite(placement.x, fallback: (control.frame.midX - safe.minX) / safe.width) * safe.width
            let y = safe.minY + finite(placement.y, fallback: (control.frame.midY - safe.minY) / safe.height) * safe.height
            let frame = CGRect(x: min(safe.maxX - width, max(safe.minX, x - width / 2)),
                               y: min(safe.maxY - height, max(safe.minY, y - height / 2)), width: width, height: height)
            return .init(kind: control.kind, frame: frame, hidden: placement.hidden)
        }
    }
    private static func standardControls(size: CGSize, insets: UIEdgeInsets, mode: PSTouchOverlayMode, scale: Double) -> [Control] {
        let portrait = size.height > size.width
        let bottom = size.height - max(12, insets.bottom)
        let left = max(14, insets.left + 10), right = size.width - max(14, insets.right + 10)
        let s = min(1.3, max(0.75, scale), (right - left) / 340, portrait ? 1.3 : (bottom - max(66, insets.top)) / 310)
        let b = max(44, min(56, 46 * s))
        func control(_ kind: Kind, x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) -> Control {
            .init(kind: kind, frame: CGRect(x: x - width / 2, y: y - height / 2, width: width, height: height))
        }
        if mode == .touchpadOnly {
            return [control(.touchpad, x: size.width / 2, y: bottom - 58, width: min(260 * s, right - left), height: 100)]
        }
        let stickSize = max(88, min(112, 96 * s))
        let clusterSize = max(132, 132 * s)
        let top = portrait ? min(size.height * 0.5, bottom - 160 - clusterSize - stickSize) : max(66, insets.top)
        let lx = left + clusterSize / 2, rx = right - clusterSize / 2
        let stickY = bottom - stickSize / 2 - 4
        let clusterY = max(top + 110, stickY - stickSize / 2 - clusterSize / 2 - 8)
        let shoulderY = top + 28
        var result: [Control] = [
            control(.button(.l2), x: left + b / 2, y: shoulderY, width: b, height: 44),
            control(.button(.l1), x: left + b * 1.6, y: shoulderY, width: b, height: 44),
            control(.button(.r1), x: right - b * 1.6, y: shoulderY, width: b, height: 44),
            control(.button(.r2), x: right - b / 2, y: shoulderY, width: b, height: 44),
            control(.dpad, x: lx, y: clusterY, width: clusterSize, height: clusterSize),
            control(.stick(left: true), x: lx, y: stickY, width: stickSize, height: stickSize),
            control(.stick(left: false), x: rx, y: stickY, width: stickSize, height: stickSize)
        ]
        let step = b * 1.02
        for (button, dx, dy): (PSDualSenseButton, CGFloat, CGFloat) in [(.triangle, 0, -step), (.square, -step, 0), (.circle, step, 0), (.cross, 0, step)] {
            result.append(control(.button(button), x: rx + dx, y: clusterY + dy, width: b, height: b))
        }
        let center = size.width / 2
        let systemY = portrait ? top + 88 : bottom - 24
        // 中央触控板与肩键共用顶部一行，宽度按两侧肩键余量收缩。
        result.append(control(.touchpad, x: center, y: shoulderY, width: min(156 * s, max(44, right - left - b * 4.2 - 16)), height: 54))
        for (button, x): (PSDualSenseButton, CGFloat) in [(.create, center - 52), (.ps, center), (.options, center + 52)] {
            result.append(control(.button(button), x: x, y: systemY, width: 48, height: 44))
        }
        let clickY = stickY - stickSize / 2 + 22
        result.append(control(.button(.l3), x: portrait ? center : center - 24, y: portrait ? stickY - 24 : clickY, width: 44, height: 44))
        result.append(control(.button(.r3), x: portrait ? center : center + 24, y: portrait ? stickY + 24 : clickY, width: 44, height: 44))
        return result
    }

    private static func fusionControls(size: CGSize, safe: CGRect, scale: Double) -> [Control] {
        let portrait = size.height > size.width
        let touchPointSize = PSControlMetrics.minimumHitTarget
        let touchPointGap: CGFloat = 12
        let touchPointSpace = touchPointSize + 2 * touchPointGap
        let minimumHeight = 4 * PSControlMetrics.minimumHitTarget + touchPointSpace
        // 竖屏让出画面，短视口提前开始操作区以保留 44pt 按键。
        let top = portrait ? max(safe.minY, min(size.height / 2, safe.maxY - minimumHeight)) : safe.minY
        let height = safe.maxY - top
        // 同一列依次放置系统键、触点和三排游戏键。
        let diameter = max(PSControlMetrics.minimumHitTarget,
                           min(56, 48 * scale, (safe.width - 22) / 6, (height - touchPointSpace) / 4))
        let radius = diameter / 2
        let column = diameter + 4
        let row = min(column, max(diameter, (height - 2 * diameter - touchPointSpace) / 2))
        let left = safe.minX + radius, right = safe.maxX - radius
        let topY = top + radius, bottomY = safe.maxY - radius
        let triggerY = bottomY - 2 * row
        let bumperY = triggerY - row
        let faceX = right - column, faceY = bottomY - row

        func control(_ kind: Kind, x: CGFloat, y: CGFloat, width: CGFloat? = nil,
                     height: CGFloat? = nil) -> Control {
            let width = width ?? diameter, height = height ?? diameter
            return .init(kind: kind, frame: CGRect(x: x - width / 2, y: y - height / 2, width: width, height: height))
        }

        let touchPoint = control(.touchpadPoint, x: faceX, y: top + diameter + touchPointGap + touchPointSize / 2,
                                 width: touchPointSize, height: touchPointSize)
        // 低矮视口把 R1 向内收，触点继续与 Options 同列。
        let bumperX = bumperY - radius >= touchPoint.frame.maxY + touchPointGap
            ? faceX : faceX - radius - touchPointSize / 2 - touchPointGap
        let regionTop = top + diameter + 8
        let regionWidth = min(260, safe.width * 0.46)
        let regions: [Control] = [true, false].map { leftSide in
            let region = CGRect(x: leftSide ? safe.minX : safe.maxX - regionWidth, y: regionTop,
                                width: regionWidth, height: max(0, safe.maxY - regionTop))
            return .init(kind: .stick(left: leftSide), frame: region, inputRegion: region)
        }

        return [
            control(.button(.l2), x: left, y: triggerY),
            control(.button(.l1), x: left + column, y: bumperY),
            control(.button(.r1), x: bumperX, y: bumperY),
            control(.button(.r2), x: right, y: triggerY),
            control(.dpad, x: safe.minX + diameter, y: safe.maxY - diameter, width: 2 * diameter, height: 2 * diameter),
            control(.button(.l3), x: left + 2 * column, y: bottomY),
            control(.button(.r3), x: faceX - column, y: bottomY),
            control(.button(.triangle), x: faceX, y: triggerY),
            control(.button(.square), x: faceX - column, y: faceY),
            control(.button(.circle), x: right, y: faceY),
            control(.button(.cross), x: faceX, y: bottomY),
            touchPoint,
            control(.button(.create), x: faceX - column, y: topY),
            control(.button(.options), x: faceX, y: topY),
            control(.button(.ps), x: right, y: topY),
        ] + regions
    }

    static func hitIndex(at point: CGPoint, in controls: [Control]) -> Int? {
        controls.lastIndex { $0.inputRegion == nil && $0.frame.contains(point) }
            ?? controls.lastIndex { $0.inputRegion?.contains(point) == true }
    }

    static func stick(location: CGPoint, frame: CGRect) -> CGPoint {
        stick(from: CGPoint(x: frame.midX, y: frame.midY), to: location, radius: frame.width * 0.34)
    }

    static func stick(from origin: CGPoint, to location: CGPoint, radius: CGFloat) -> CGPoint {
        var x = (location.x - origin.x) / radius
        var y = (origin.y - location.y) / radius
        let length = hypot(x, y)
        if length < 0.08 { return .zero }
        if length > 1 { x /= length; y /= length }
        return CGPoint(x: x, y: y)
    }

    static func directions(location: CGPoint, frame: CGRect) -> Set<PSDualSenseButton> {
        let x = (location.x - frame.midX) / (frame.width / 2)
        let y = (location.y - frame.midY) / (frame.height / 2)
        guard hypot(x, y) > 0.18 else { return [] }
        var result: Set<PSDualSenseButton> = []
        if x < -0.38 { result.insert(.dpadLeft) }
        if x > 0.38 { result.insert(.dpadRight) }
        if y < -0.38 { result.insert(.dpadUp) }
        if y > 0.38 { result.insert(.dpadDown) }
        return result
    }
}

private struct PSVirtualGamepadSurface: UIViewRepresentable {
    let mode: PSTouchOverlayMode
    let style: PSVirtualGamepadStyle
    let opacity: Double
    let scale: Double
    let hapticsEnabled: Bool
    let tapToClick: Bool
    let layouts: PSVirtualGamepadLayouts
    let onInput: (PSControllerInputSnapshot) -> Void

    func makeUIView(context: Context) -> PSVirtualGamepadSurfaceView { PSVirtualGamepadSurfaceView() }
    func updateUIView(_ view: PSVirtualGamepadSurfaceView, context: Context) {
        view.onInput = onInput
        view.hapticsEnabled = hapticsEnabled
        view.tapToClick = tapToClick
        view.controlOpacity = opacity
        if view.mode != mode || view.style != style || view.controlScale != scale || view.layouts != layouts { view.cancelAll() }
        view.mode = mode; view.controlScale = scale
        view.style = style
        view.layouts = layouts
        view.setNeedsLayout(); view.setNeedsDisplay()
    }
    static func dismantleUIView(_ view: PSVirtualGamepadSurfaceView, coordinator: ()) { view.cancelAll(); view.onInput = nil }
}

@MainActor
final class PSVirtualGamepadSurfaceView: UIView {
    private static let touchpadTapWindow: TimeInterval = 0.3
    var mode: PSTouchOverlayMode = .hidden
    var style: PSVirtualGamepadStyle = .dualSense
    var controlScale: Double = 1
    var controlOpacity: Double = 0.78
    var hapticsEnabled = true
    var tapToClick = true
    var layouts = PSVirtualGamepadLayouts()
    var editing = false { didSet { if editing != oldValue { rebuildAccessibility() } } }
    var usesViewportSafeArea = true
    var selectedControlID: String?
    var onSelectControl: ((String) -> Void)?
    var onEditControl: ((String, PSVirtualControlPlacement) -> Void)?
    var onEditingChanged: ((Bool) -> Void)?
    private var editPointer: ObjectIdentifier?
    private var editOrigin = CGPoint.zero
    private var editCenter = CGPoint.zero
    private var previousLayoutSize = CGSize.zero
    private var currentLayout: PSVirtualGamepadLayout { layouts[bounds.height > bounds.width ? .portrait : .landscape] }
    private var controlInsets: UIEdgeInsets { usesViewportSafeArea ? safeAreaInsets : .zero }
    var onInput: ((PSControllerInputSnapshot) -> Void)?
    private(set) var controls: [PSVirtualGamepadGeometry.Control] = []
    private struct Pointer {
        let control: Int
        let id: UInt8
        let beganAt: TimeInterval
        let origin: CGPoint
        var location: CGPoint
        var moved = false
        var swipeOrigin: CGPoint?
        var sampledAt: TimeInterval?
        var aim = CGPoint.zero
    }
    private var pointers: [ObjectIdentifier: Pointer] = [:]
    private var nextTouchID: UInt8 = 0
    private var snapshot = PSControllerInputSnapshot()
    private var clickTask: Task<Void, Never>?
    private var clickActive = false
    private var touchpadPointTapAt: TimeInterval?
    private var aimStopTask: Task<Void, Never>?
    private var aimDeadline = ContinuousClock.now
    private var accessibleButton: PSDualSenseButton?
    private var accessibleTask: Task<Void, Never>?
    private let feedback = UIImpactFeedbackGenerator(style: .light)

    init() {
        super.init(frame: .zero)
        backgroundColor = .clear; isOpaque = false
        isMultipleTouchEnabled = true
        accessibilityIdentifier = "virtual-gamepad-surface"
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func layoutSubviews() {
        super.layoutSubviews()
        if previousLayoutSize != bounds.size {
            editPointer = nil; onEditingChanged?(false); previousLayoutSize = bounds.size
        }
        let next = PSVirtualGamepadGeometry.controls(size: bounds.size, insets: controlInsets, mode: mode, scale: controlScale,
                                                   style: style, layout: currentLayout, includesHidden: editing)
        if next != controls { cancelAll(); controls = next; rebuildAccessibility() }
    }
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard isUserInteractionEnabled, !isHidden, alpha > 0.01,
              bounds.contains(point),
              editing || PSVirtualGamepadGeometry.hitIndex(at: point, in: controls) != nil else { return nil }
        return self
    }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { beginPointer(ObjectIdentifier(touch), at: touch.location(in: self), timestamp: touch.timestamp) }
    }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches {
            movePointer(ObjectIdentifier(touch), to: touch.location(in: self), timestamp: touch.timestamp)
        }
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { endPointer(ObjectIdentifier(touch), timestamp: touch.timestamp) }
    }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { endPointer(ObjectIdentifier(touch), timestamp: touch.timestamp, cancelled: true) }
    }
    func beginPointer(_ key: ObjectIdentifier, at point: CGPoint, timestamp: TimeInterval) {
        if editing {
            guard editPointer == nil,
                  let control = controls.last(where: { $0.inputRegion == nil && $0.frame.contains(point) }) else { return }
            selectedControlID = control.id; onSelectControl?(control.id)
            editPointer = key; editOrigin = point; editCenter = CGPoint(x: control.frame.midX, y: control.frame.midY)
            onEditingChanged?(true)
            setNeedsDisplay(); return
        }
        guard pointers[key] == nil, let index = PSVirtualGamepadGeometry.hitIndex(at: point, in: controls) else { return }
        let control = controls[index]
        let limit: Int
        switch control.kind {
        case .touchpad: limit = 2
        case .button where style == .fusion: limit = 2
        default: limit = 1
        }
        guard pointers.values.filter({ $0.control == index }).count < limit else { return }
        repeat { nextTouchID = (nextTouchID &+ 1) & 127 }
        while pointers.values.contains(where: { $0.id == nextTouchID })
        pointers[key] = Pointer(control: index, id: nextTouchID, beganAt: timestamp, origin: point, location: point)
        if hapticsEnabled, control.inputRegion == nil, control.kind != .touchpadPoint { feedback.impactOccurred() }
        publish()
    }
    func movePointer(_ key: ObjectIdentifier, to point: CGPoint, timestamp: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        if editing {
            guard editPointer == key, let id = selectedControlID else { return }
            let safe = PSVirtualGamepadGeometry.safeBounds(size: bounds.size, insets: controlInsets)
            var placement = currentLayout.controls[id] ?? .init()
            placement.x = min(1, max(0, (editCenter.x + point.x - editOrigin.x - safe.minX) / safe.width))
            placement.y = min(1, max(0, (editCenter.y + point.y - editOrigin.y - safe.minY) / safe.height))
            onEditControl?(id, placement); return
        }
        guard var pointer = pointers[key] else { return }
        let control = controls[pointer.control]
        if control.isAimRegion {
            // 限制采样间隔，停顿后重新滑动也能立即产生可控的右轴输出。
            let elapsed = min(0.025, max(1.0 / 240, timestamp - (pointer.sampledAt ?? pointer.beganAt)))
            pointer.aim = PSVirtualGamepadGeometry.stick(from: pointer.location, to: point, radius: elapsed * 1_100)
            pointer.sampledAt = timestamp
            if pointer.aim == .zero { cancelAimStop() }
            else { scheduleAimStop(for: key) }
        }
        pointer.location = point
        if !pointer.moved, hypot(point.x - pointer.origin.x, point.y - pointer.origin.y) > 8 {
            pointer.moved = true
            if control.kind == .touchpadPoint {
                // 拖动确认时在虚拟触控板中央落指，后续移动保留同一触点。
                pointer.swipeOrigin = point
                touchpadPointTapAt = nil
            }
        }
        pointers[key] = pointer
        publish()
    }
    func endPointer(_ key: ObjectIdentifier, timestamp: TimeInterval, cancelled: Bool = false) {
        if editing { if editPointer == key { editPointer = nil; onEditingChanged?(false) }; return }
        guard let pointer = pointers.removeValue(forKey: key) else { return }
        let control = controls[pointer.control]
        if control.isAimRegion { cancelAimStop() }
        let isTap = !cancelled && !pointer.moved && timestamp - pointer.beganAt < Self.touchpadTapWindow
        switch control.kind {
        case .touchpad where tapToClick && isTap:
            pulseTouchpadClick()
        case .touchpadPoint:
            if !isTap {
                touchpadPointTapAt = nil
            } else if let firstTap = touchpadPointTapAt, pointer.beganAt - firstTap < Self.touchpadTapWindow {
                touchpadPointTapAt = nil
                if hapticsEnabled { feedback.impactOccurred() }
                pulseTouchpadClick()
            } else {
                touchpadPointTapAt = timestamp
            }
        default: break
        }
        publish()
    }
    func cancelAll() {
        pointers.removeAll(); clickTask?.cancel(); clickTask = nil; clickActive = false
        touchpadPointTapAt = nil
        accessibleTask?.cancel(); accessibleTask = nil; accessibleButton = nil
        cancelAimStop()
        publish()
    }

    private func cancelAimStop() {
        aimStopTask?.cancel()
        aimStopTask = nil
    }

    private func scheduleAimStop(for key: ObjectIdentifier) {
        aimDeadline = .now + .milliseconds(32)
        guard aimStopTask == nil else { return }
        // 连续移动只续期，由同一个任务在停手时将右轴归零。
        aimStopTask = Task { @MainActor [weak self] in
            while let deadline = self?.aimDeadline {
                do { try await Task.sleep(until: deadline, clock: .continuous) }
                catch { return }
                guard let self, !Task.isCancelled else { return }
                if self.aimDeadline != deadline { continue }
                self.aimStopTask = nil
                self.pointers[key]?.aim = .zero
                self.publish()
                return
            }
        }
    }
    private func pulseTouchpadClick() {
        clickTask?.cancel(); clickActive = true
        clickTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(90))
            guard !Task.isCancelled, let self else { return }
            self.clickActive = false; self.publish(); self.clickTask = nil
        }
    }
    private func publish() {
        var next = PSControllerInputSnapshot()
        for pointer in pointers.values.sorted(by: { $0.id < $1.id }) {
            let control = controls[pointer.control]
            switch control.kind {
            case .button(let button):
                // 融合布局固定落指归属；标准布局沿用原按钮的滑出释放。
                if style == .fusion || control.frame.insetBy(dx: -8, dy: -8).contains(pointer.location) {
                    next.pressedButtons.insert(button)
                }
            case .dpad: next.pressedButtons.formUnion(PSVirtualGamepadGeometry.directions(location: pointer.location, frame: control.frame))
            case .stick(let left):
                let value: CGPoint
                if control.inputRegion == nil {
                    value = PSVirtualGamepadGeometry.stick(location: pointer.location, frame: control.frame)
                } else if left {
                    value = PSVirtualGamepadGeometry.stick(from: pointer.origin, to: pointer.location, radius: 42)
                } else {
                    value = pointer.aim
                }
                if left { next.leftStickX = value.x; next.leftStickY = value.y }
                else { next.rightStickX = value.x; next.rightStickY = value.y }
            case .touchpad:
                next.touches.append(.init(id: pointer.id,
                    x: min(1, max(0, (pointer.location.x - control.frame.minX) / control.frame.width)),
                    y: min(1, max(0, (pointer.location.y - control.frame.minY) / control.frame.height))))
            case .touchpadPoint:
                guard let origin = pointer.swipeOrigin else { continue }
                next.touches.append(.init(id: pointer.id,
                    x: min(1, max(0, 0.5 + (pointer.location.x - origin.x) / 156)),
                    y: min(1, max(0, 0.5 + (pointer.location.y - origin.y) / 88))))
            }
        }
        if clickActive { next.pressedButtons.insert(.touchpadClick) }
        if let accessibleButton { next.pressedButtons.insert(accessibleButton) }
        next.touchpadActive = !next.touches.isEmpty
        if let first = next.touches.first { next.touchpadX = first.x; next.touchpadY = first.y }
        snapshot = next; onInput?(next); setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard let context = UIGraphicsGetCurrentContext() else { return }
        if editing {
            context.setStrokeColor(UIColor(PSThemePalette.darkTextSecondary).withAlphaComponent(0.09).cgColor)
            context.setLineWidth(0.5)
            for x in stride(from: CGFloat(0), to: bounds.width, by: 24) {
                context.move(to: CGPoint(x: x, y: 0)); context.addLine(to: CGPoint(x: x, y: bounds.height))
            }
            for y in stride(from: CGFloat(0), to: bounds.height, by: 24) {
                context.move(to: CGPoint(x: 0, y: y)); context.addLine(to: CGPoint(x: bounds.width, y: y))
            }
            context.strokePath()
        }
        for control in controls where control.inputRegion == nil {
            PSVirtualGamepadPainter.draw(control, snapshot: snapshot, opacity: controlOpacity, outlined: style == .fusion, context: context)
            if editing && control.id == selectedControlID {
                let outline = UIBezierPath(roundedRect: control.frame, cornerRadius: 12)
                UIColor(PSThemePalette.darkBrandAccent).setStroke()
                outline.lineWidth = 1.5; outline.setLineDash([5, 3], count: 2, phase: 0); outline.stroke()
            }
        }
        for pointer in pointers.values {
            let control = controls[pointer.control]
            if control.inputRegion != nil, case .stick(let left) = control.kind {
                PSVirtualGamepadPainter.drawFusionContact(at: pointer.location, left: left, opacity: controlOpacity, context: context)
            }
        }
    }
    private func rebuildAccessibility() {
        let accessibleControls = editing ? controls.filter { $0.inputRegion == nil } : controls
        accessibilityElements = accessibleControls.map { control in
            let element = PSVirtualControlAccessibilityElement(accessibilityContainer: self)
            element.accessibilityFrameInContainerSpace = control.frame
            if editing {
                element.accessibilityLabel = control.label
                element.accessibilityTraits = .button
                element.activate = { [weak self] in
                    self?.selectedControlID = control.id; self?.onSelectControl?(control.id)
                    self?.setNeedsDisplay(); return true
                }
                return element
            }
            switch control.kind {
            case .button(let button):
                element.accessibilityLabel = button.symbolLabel; element.accessibilityTraits = .button
                element.activate = { [weak self] in
                    guard let self else { return false }
                    self.accessibleTask?.cancel(); self.accessibleButton = button; self.publish()
                    self.accessibleTask = Task { @MainActor [weak self] in
                        try? await Task.sleep(for: .milliseconds(120))
                        guard !Task.isCancelled, let self else { return }
                        self.accessibleButton = nil; self.publish(); self.accessibleTask = nil
                    }
                    return true
                }
            case .touchpad: element.accessibilityLabel = psLocalizedString("stream.touchpad.label")
            case .touchpadPoint:
                element.accessibilityLabel = control.label
                element.accessibilityHint = psLocalizedString("controller.layout.fusion.touchpad_hint")
                element.accessibilityTraits = .button
                element.activate = { [weak self] in
                    guard let self else { return false }
                    self.pulseTouchpadClick()
                    self.publish()
                    return true
                }
            case .dpad: element.accessibilityLabel = psLocalizedString("controller.virtual.dpad")
            case .stick(let left):
                element.accessibilityLabel = control.label
                if control.inputRegion != nil {
                    element.accessibilityHint = psLocalizedString(left ? "controller.layout.fusion.move_hint" : "controller.layout.fusion.aim_hint")
                }
            }
            return element
        }
    }
}

@MainActor
private final class PSVirtualControlAccessibilityElement: UIAccessibilityElement {
    var activate: (() -> Bool)?
    override func accessibilityActivate() -> Bool { activate?() ?? false }
}
