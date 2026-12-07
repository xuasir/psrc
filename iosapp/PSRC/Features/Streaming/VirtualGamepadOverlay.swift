import SwiftUI
import UIKit

struct PSVirtualGamepadOverlay: View {
    let mode: PSTouchOverlayMode
    let opacity: Double
    let scale: Double
    let hapticsEnabled: Bool
    @Bindable var controllerStore: PSRCControllerStore

    var body: some View {
        PSVirtualGamepadSurface(
            mode: mode, opacity: opacity, scale: scale,
            hapticsEnabled: hapticsEnabled,
            tapToClick: controllerStore.preferences.touchpadTapToClick,
            layouts: controllerStore.preferences.touchLayouts ?? .init(),
            onInput: controllerStore.applyVirtualInput
        )
        .ignoresSafeArea()
        .accessibilityIdentifier("stream-virtual-gamepad")
    }
}

/// 参考 xbxrc：竖屏使用下半区，横屏左右分区；触摸空白透传给画面菜单。
enum PSVirtualGamepadGeometry {
    enum Kind: Equatable {
        case button(PSDualSenseButton), dpad, stick(left: Bool), touchpad
        var id: String {
            switch self {
            case .button(let button): button.rawValue
            case .dpad: "dpad"
            case .stick(let left): left ? "leftStick" : "rightStick"
            case .touchpad: "touchpad"
            }
        }
        var label: String {
            switch self {
            case .button(let button): button.symbolLabel
            case .dpad: psLocalizedString("controller.virtual.dpad")
            case .stick(let left): psLocalizedString(left ? "controller.virtual.left_stick" : "controller.virtual.right_stick")
            case .touchpad: psLocalizedString("stream.touchpad.label")
            }
        }
    }
    struct Control: Equatable {
        let kind: Kind
        let frame: CGRect
        var opacity: Double? = nil
        var hidden: Bool = false
        var id: String { kind.id }
    }
    static func safeBounds(size: CGSize, insets: UIEdgeInsets) -> CGRect {
        CGRect(x: max(14, insets.left + 10), y: max(12, insets.top),
               width: max(44, size.width - max(14, insets.left + 10) - max(14, insets.right + 10)),
               height: max(44, size.height - max(12, insets.top) - max(12, insets.bottom)))
    }
    static func controls(size: CGSize, insets: UIEdgeInsets, mode: PSTouchOverlayMode, scale: Double,
                         layout: PSVirtualGamepadLayout = .init(), includesHidden: Bool = false) -> [Control] {
        let safe = safeBounds(size: size, insets: insets)
        var base = standardControls(size: size, insets: insets, mode: mode,
                                    scale: layout.preset == .compact ? scale * 0.85 : scale)
        if layout.preset == .sticksFirst, let pad = base.firstIndex(where: { $0.kind == .dpad }),
           let stick = base.firstIndex(where: { $0.kind == .stick(left: true) }) {
            let padFrame = base[pad].frame, stickFrame = base[stick].frame
            base[pad] = .init(kind: .dpad, frame: CGRect(x: stickFrame.midX - padFrame.width / 2, y: stickFrame.midY - padFrame.height / 2, width: padFrame.width, height: padFrame.height))
            base[stick] = .init(kind: .stick(left: true), frame: CGRect(x: padFrame.midX - stickFrame.width / 2, y: padFrame.midY - stickFrame.height / 2, width: stickFrame.width, height: stickFrame.height))
        }
        return base.compactMap { control in
            let placement = layout.controls[control.id] ?? .init()
            guard includesHidden || !placement.hidden else { return nil }
            func finite(_ value: Double?, fallback: Double) -> Double { value.flatMap { $0.isFinite ? $0 : nil } ?? fallback }
            let factor = min(1.8, max(0.65, finite(placement.scale, fallback: 1)))
            let width = min(safe.width, max(44, control.frame.width * factor))
            let height = min(safe.height, max(44, control.frame.height * factor))
            let x = safe.minX + finite(placement.x, fallback: (control.frame.midX - safe.minX) / safe.width) * safe.width
            let y = safe.minY + finite(placement.y, fallback: (control.frame.midY - safe.minY) / safe.height) * safe.height
            let frame = CGRect(x: min(safe.maxX - width, max(safe.minX, x - width / 2)),
                               y: min(safe.maxY - height, max(safe.minY, y - height / 2)), width: width, height: height)
            return .init(kind: control.kind, frame: frame,
                         opacity: placement.opacity.map { min(1, max(0.1, finite($0, fallback: 0.78))) }, hidden: placement.hidden)
        }
    }
    private static func standardControls(size: CGSize, insets: UIEdgeInsets, mode: PSTouchOverlayMode, scale: Double) -> [Control] {
        guard mode != .hidden, size.width > 0, size.height > 0 else { return [] }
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

    static func stick(location: CGPoint, frame: CGRect) -> CGPoint {
        let radius = frame.width * 0.34
        var x = (location.x - frame.midX) / radius
        var y = (frame.midY - location.y) / radius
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
        if view.mode != mode || view.controlScale != scale || view.layouts != layouts { view.cancelAll() }
        view.mode = mode; view.controlScale = scale
        view.layouts = layouts
        view.setNeedsLayout(); view.setNeedsDisplay()
    }
    static func dismantleUIView(_ view: PSVirtualGamepadSurfaceView, coordinator: ()) { view.cancelAll(); view.onInput = nil }
}

@MainActor
final class PSVirtualGamepadSurfaceView: UIView {
    var mode: PSTouchOverlayMode = .hidden
    var controlScale: Double = 1
    var controlOpacity: Double = 0.78
    var hapticsEnabled = true
    var tapToClick = true
    var layouts = PSVirtualGamepadLayouts()
    var editing = false
    var usesViewportSafeArea = true
    var selectedControlID: String?
    var onSelectControl: ((String) -> Void)?
    var onEditControl: ((String, PSVirtualControlPlacement) -> Void)?
    var onEditingChanged: ((Bool) -> Void)?
    private var editPointer: ObjectIdentifier?
    private var editOrigin = CGPoint.zero
    private var editCenter = CGPoint.zero
    private var pinchStartScale: Double = 1
    private var previousLayoutSize = CGSize.zero
    private var pinch: UIPinchGestureRecognizer!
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
    }
    private var pointers: [ObjectIdentifier: Pointer] = [:]
    private var nextTouchID: UInt8 = 0
    private var snapshot = PSControllerInputSnapshot()
    private var clickTask: Task<Void, Never>?
    private var clickActive = false
    private var accessibleButton: PSDualSenseButton?
    private var accessibleTask: Task<Void, Never>?
    private let feedback = UIImpactFeedbackGenerator(style: .light)

    init() {
        super.init(frame: .zero)
        backgroundColor = .clear; isOpaque = false
        isMultipleTouchEnabled = true
        accessibilityIdentifier = "virtual-gamepad-surface"
        pinch = UIPinchGestureRecognizer(target: self, action: #selector(resizeControl(_:)))
        pinch.cancelsTouchesInView = false; pinch.isEnabled = false
        addGestureRecognizer(pinch)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    override func layoutSubviews() {
        super.layoutSubviews()
        if previousLayoutSize != bounds.size {
            editPointer = nil; onEditingChanged?(false); previousLayoutSize = bounds.size
        }
        pinch.isEnabled = editing
        let next = PSVirtualGamepadGeometry.controls(size: bounds.size, insets: controlInsets, mode: mode, scale: controlScale,
                                                   layout: currentLayout, includesHidden: editing)
        if next != controls { cancelAll(); controls = next; rebuildAccessibility() }
    }
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard isUserInteractionEnabled, !isHidden, alpha > 0.01,
              (editing || controls.contains(where: { $0.frame.contains(point) })) else { return nil }
        return self
    }
    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { beginPointer(ObjectIdentifier(touch), at: touch.location(in: self), timestamp: touch.timestamp) }
    }
    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { movePointer(ObjectIdentifier(touch), to: touch.location(in: self)) }
    }
    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { endPointer(ObjectIdentifier(touch), timestamp: touch.timestamp) }
    }
    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        for touch in touches { endPointer(ObjectIdentifier(touch), timestamp: touch.timestamp, cancelled: true) }
    }
    func beginPointer(_ key: ObjectIdentifier, at point: CGPoint, timestamp: TimeInterval) {
        if editing {
            guard editPointer == nil, let control = controls.last(where: { $0.frame.contains(point) }) else { return }
            selectedControlID = control.id; onSelectControl?(control.id)
            editPointer = key; editOrigin = point; editCenter = CGPoint(x: control.frame.midX, y: control.frame.midY)
            onEditingChanged?(true)
            setNeedsDisplay(); return
        }
        guard let index = controls.lastIndex(where: { $0.frame.contains(point) }) else { return }
        let kind = controls[index].kind
        let owners = pointers.values.filter { $0.control == index }.count
        guard owners < (kind == .touchpad ? 2 : 1) else { return }
        repeat { nextTouchID = (nextTouchID &+ 1) & 127 }
        while pointers.values.contains(where: { $0.id == nextTouchID })
        pointers[key] = Pointer(control: index, id: nextTouchID, beganAt: timestamp, origin: point, location: point)
        if hapticsEnabled { feedback.impactOccurred() }
        publish()
    }
    func movePointer(_ key: ObjectIdentifier, to point: CGPoint) {
        if editing {
            guard editPointer == key, pinch.numberOfTouches < 2, let id = selectedControlID else { return }
            let safe = PSVirtualGamepadGeometry.safeBounds(size: bounds.size, insets: controlInsets)
            var placement = currentLayout.controls[id] ?? .init()
            placement.x = min(1, max(0, (editCenter.x + point.x - editOrigin.x - safe.minX) / safe.width))
            placement.y = min(1, max(0, (editCenter.y + point.y - editOrigin.y - safe.minY) / safe.height))
            onEditControl?(id, placement); return
        }
        guard var pointer = pointers[key] else { return }
        pointer.location = point
        pointer.moved = pointer.moved || hypot(point.x - pointer.origin.x, point.y - pointer.origin.y) > 8
        pointers[key] = pointer
        publish()
    }
    func endPointer(_ key: ObjectIdentifier, timestamp: TimeInterval, cancelled: Bool = false) {
        if editing { if editPointer == key { editPointer = nil; onEditingChanged?(false) }; return }
        if let pointer = pointers.removeValue(forKey: key), !cancelled, tapToClick,
           controls[pointer.control].kind == .touchpad, !pointer.moved,
           timestamp - pointer.beganAt < 0.3 { pulseTouchpadClick() }
        publish()
    }
    func cancelAll() {
        pointers.removeAll(); clickTask?.cancel(); clickTask = nil; clickActive = false
        accessibleTask?.cancel(); accessibleTask = nil; accessibleButton = nil
        publish()
    }
    @objc private func resizeControl(_ gesture: UIPinchGestureRecognizer) {
        guard editing, let id = selectedControlID else { return }
        var placement = currentLayout.controls[id] ?? .init()
        if gesture.state == .began { pinchStartScale = placement.scale; editPointer = nil; onEditingChanged?(true) }
        placement.scale = min(1.8, max(0.65, pinchStartScale * gesture.scale))
        onEditControl?(id, placement)
        if [.ended, .cancelled, .failed].contains(gesture.state) { onEditingChanged?(false) }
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
                // 手指离开命中区释放，回到原控件继续按住。
                if control.frame.insetBy(dx: -8, dy: -8).contains(pointer.location) { next.pressedButtons.insert(button) }
            case .dpad: next.pressedButtons.formUnion(PSVirtualGamepadGeometry.directions(location: pointer.location, frame: control.frame))
            case .stick(let left):
                let value = PSVirtualGamepadGeometry.stick(location: pointer.location, frame: control.frame)
                if left { next.leftStickX = value.x; next.leftStickY = value.y }
                else { next.rightStickX = value.x; next.rightStickY = value.y }
            case .touchpad:
                next.touches.append(.init(id: pointer.id,
                    x: min(1, max(0, (pointer.location.x - control.frame.minX) / control.frame.width)),
                    y: min(1, max(0, (pointer.location.y - control.frame.minY) / control.frame.height))))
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
        for control in controls {
            PSVirtualGamepadPainter.draw(control, snapshot: snapshot, opacity: controlOpacity, context: context)
            if editing && control.id == selectedControlID {
                let outline = UIBezierPath(roundedRect: control.frame, cornerRadius: 12)
                UIColor(PSThemePalette.darkBrandAccent).setStroke()
                outline.lineWidth = 1.5; outline.setLineDash([5, 3], count: 2, phase: 0); outline.stroke()
            }
        }
    }
    private func rebuildAccessibility() {
        accessibilityElements = controls.map { control in
            let element = PSVirtualControlAccessibilityElement(accessibilityContainer: self)
            element.accessibilityFrameInContainerSpace = control.frame
            if editing {
                element.accessibilityLabel = control.kind.label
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
            case .dpad: element.accessibilityLabel = psLocalizedString("controller.virtual.dpad")
            case .stick(let left): element.accessibilityLabel = psLocalizedString(left ? "controller.virtual.left_stick" : "controller.virtual.right_stick")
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
