import SwiftUI
import UIKit

struct PSVirtualGamepadEditor: View {
    @Bindable var controllerStore: PSRCControllerStore
    @Environment(\.dismiss) private var dismiss
    @State private var history: PSVirtualLayoutEditHistory
    @State private var style: PSVirtualGamepadStyle
    @State private var orientation: PSVirtualLayoutOrientation = .landscape
    @State private var selectedID = "cross"
    @State private var testing = false
    @State private var showsInspector = false
    @State private var hasChosenOrientation = false

    init(controllerStore: PSRCControllerStore) {
        self.controllerStore = controllerStore
        let preferences = controllerStore.preferences
        _style = State(initialValue: preferences.gamepadStyle)
        _history = State(initialValue: .init(preferences.layouts(for: preferences.gamepadStyle),
                                            scale: preferences.touchScale, opacity: preferences.touchOpacity))
    }

    private var referenceSize: CGSize {
        orientation == .portrait ? CGSize(width: 393, height: 852) : CGSize(width: 852, height: 393)
    }
    private var controls: [PSVirtualGamepadGeometry.Control] {
        PSVirtualGamepadGeometry.controls(size: referenceSize, insets: .zero, mode: .fullGamepad,
            scale: history.scale, style: style, layout: history.draft[orientation], includesHidden: true)
    }

    var body: some View {
        VStack(spacing: 12) {
            HStack(spacing: 12) {
                tool("xmark", label: "common.cancel") { dismiss() }
                Text(psLocalizedString("controller.layout.title")).psFont(.headline, weight: .semibold)
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
                Spacer(minLength: 0)
                Button(psLocalizedString("common.save")) {
                    history.endChange(); controllerStore.resetVirtualInput()
                    controllerStore.preferences = history.applying(to: controllerStore.preferences, style: style)
                    dismiss()
                }
                .psFont(.body, weight: .semibold)
                .foregroundStyle(PSThemePalette.onBrand)
                .padding(.horizontal, 16).frame(minHeight: 44)
                .background(PSThemePalette.brand, in: Capsule())
                .accessibilityIdentifier("virtual-layout-save")
            }
            HStack(spacing: 12) {
                Picker(psLocalizedString("controller.layout.orientation"), selection: $orientation) {
                    ForEach(PSVirtualLayoutOrientation.allCases) { value in
                        Text(orientationLabel(value)).tag(value)
                    }
                }.pickerStyle(.segmented).frame(maxWidth: 240)
                Spacer(minLength: 0)
                if style == .dualSense {
                    Menu {
                        ForEach(PSVirtualLayoutPreset.allCases) { preset in
                            Button(presetLabel(preset)) {
                                change { $0 = .init(preset: preset) }
                            }
                        }
                    } label: {
                        Label(psLocalizedString("controller.layout.presets"), systemImage: "square.grid.2x2")
                            .psFont(.subheadline).frame(minHeight: 44)
                    }.foregroundStyle(PSThemePalette.darkBrandAccent)
                }
            }
            PSVirtualGamepadEditorSurface(
                    referenceSize: referenceSize,
                    style: style, layouts: history.draft, scale: history.scale,
                    opacity: history.opacity, selectedID: selectedID, testing: testing,
                    haptics: controllerStore.preferences.touchButtonHaptics,
                    tapToClick: controllerStore.preferences.touchpadTapToClick,
                    onSelect: { selectedID = $0 },
                    onEdit: { id, placement in
                        var layout = history.draft[orientation]; layout.controls[id] = placement
                        history.update(layout, orientation: orientation)
                    },
                    onEditingChanged: { active in if active { history.beginChange() } else { history.endChange() } },
                    onInput: controllerStore.applyVirtualInput
                )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(PSThemePalette.darkCanvas, in: RoundedRectangle(cornerRadius: PSLayoutPolicy.cardRadius))
            .accessibilityIdentifier("virtual-layout-canvas")
            Text(psLocalizedString(testing ? "controller.layout.test_hint" : "controller.layout.edit_hint"))
                .psFont(.caption).foregroundStyle(PSThemePalette.darkTextSecondary)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12) {
                tool("arrow.uturn.backward", label: "controller.layout.undo", disabled: !history.canUndo) { history.undo() }
                tool("arrow.uturn.forward", label: "controller.layout.redo", disabled: !history.canRedo) { history.redo() }
                Spacer(minLength: 0)
                tool(testing ? "hand.draw" : "play", label: testing ? "controller.layout.edit" : "controller.layout.test") {
                    history.endChange(); controllerStore.resetVirtualInput(); testing.toggle()
                }
                Button {
                    history.endChange(); controllerStore.resetVirtualInput(); testing = false; showsInspector = true
                } label: {
                    Label(psLocalizedString("controller.layout.properties"), systemImage: "slider.horizontal.3")
                        .psFont(.subheadline, weight: .semibold).padding(.horizontal, 14).frame(minHeight: 44)
                        .background(PSThemePalette.darkBrandAccent.opacity(0.12), in: Capsule())
                }.foregroundStyle(PSThemePalette.darkBrandAccent)
                .accessibilityIdentifier("virtual-layout-properties")
            }
        }
        .padding(16)
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            guard !hasChosenOrientation else { return }
            hasChosenOrientation = true
            orientation = size.height > size.width ? .portrait : .landscape
        }
        .background { PSThemeBackground(forceDark: true) }
        .preferredColorScheme(.dark)
        .interactiveDismissDisabled()
        .sheet(isPresented: $showsInspector) { inspector.presentationDetents([.medium, .large]) }
        .onChange(of: orientation) { _, _ in history.endChange(); controllerStore.resetVirtualInput() }
        .onDisappear { controllerStore.resetVirtualInput() }
    }

    private var inspector: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    if style == .fusion {
                        PSSettingsGroup { fusionGuide }
                    }
                    Text(psLocalizedString("controller.layout.global_settings"))
                        .psFont(.headline, weight: .semibold).frame(maxWidth: .infinity, alignment: .leading)
                    PSSettingsGroup {
                        editorSlider("controller.touch.scale", value: Binding(
                            get: { history.scale }, set: { history.updateScale($0) }), range: 0.75...1.3)
                        editorSlider("controller.touch.opacity", value: Binding(
                            get: { history.opacity }, set: { history.updateOpacity($0) }), range: 0.25...1)
                    }
                    Picker(psLocalizedString("controller.layout.control"), selection: $selectedID) {
                        ForEach(controls, id: \.id) { control in Text(control.label).tag(control.id) }
                    }.pickerStyle(.menu).frame(minHeight: 44)
                    if let control = controls.first(where: { $0.id == selectedID }) {
                        let placement = history.draft[orientation].controls[selectedID] ?? .init()
                        let isRegion = control.inputRegion != nil
                        PSSettingsGroup {
                            if !isRegion {
                                let safe = PSVirtualGamepadGeometry.safeBounds(size: referenceSize, insets: .zero)
                                optionalSlider("controller.layout.position_x", field: \.x,
                                               fallback: (control.frame.midX - safe.minX) / safe.width, range: 0...1)
                                optionalSlider("controller.layout.position_y", field: \.y,
                                               fallback: (control.frame.midY - safe.minY) / safe.height, range: 0...1)
                            }
                            Toggle(psLocalizedString(isRegion ? "controller.layout.fusion.region_enabled" : "controller.layout.visible"), isOn: Binding(
                                get: { !placement.hidden },
                                set: { visible in change { var value = $0.controls[selectedID] ?? .init(); value.hidden = !visible; $0.controls[selectedID] = value } }
                            )).padding(16).tint(PSThemePalette.brandAccent)
                        }
                    }
                    if hasOverlap {
                        Label(psLocalizedString("controller.layout.overlap_hint"), systemImage: "square.on.square")
                            .psFont(.caption).foregroundStyle(PSThemePalette.warning)
                    }
                    Button(psLocalizedString("controller.layout.reset_control")) { change { $0.controls.removeValue(forKey: selectedID) } }
                        .frame(minHeight: 44)
                    Button(psLocalizedString("controller.layout.reset_orientation")) { change { $0 = .init() } }
                        .frame(minHeight: 44)
                }.padding(20)
            }
            .psThemeCanvas()
            .navigationTitle(psLocalizedString("controller.layout.properties"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { history.endChange(); showsInspector = false } label: { Image(systemName: "xmark").frame(minWidth: 44, minHeight: 44) }
                        .accessibilityLabel(psLocalizedString("common.close"))
                }
            }
        }.preferredColorScheme(.dark)
    }

    private var fusionGuide: some View {
        DisclosureGroup {
            VStack(alignment: .leading, spacing: PSLayoutPolicy.itemSpacing) {
                Text(psLocalizedString("controller.layout.fusion.move_hint"))
                Text(psLocalizedString("controller.layout.fusion.aim_hint"))
                Text(psLocalizedString("controller.layout.fusion.touchpad_hint"))
            }
            .psFont(.subheadline)
            .foregroundStyle(PSThemePalette.textSecondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.bottom, PSLayoutPolicy.rowInset)
        } label: {
            Label(psLocalizedString("controller.layout.fusion.guide"), systemImage: "questionmark.circle")
                .psFont(.body)
                .foregroundStyle(PSThemePalette.textPrimary)
                .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
                .contentShape(Rectangle())
        }
        .tint(PSThemePalette.brandAccent)
        .padding(.horizontal, PSLayoutPolicy.rowInset)
    }

    private var hasOverlap: Bool {
        let visible = controls.filter { !$0.hidden && $0.inputRegion == nil }
        guard let selected = visible.first(where: { $0.id == selectedID }) else { return false }
        return visible.contains { $0.id != selectedID && selected.frame.intersects($0.frame.insetBy(dx: 1, dy: 1)) }
    }
    private func change(_ update: (inout PSVirtualGamepadLayout) -> Void) {
        history.beginChange()
        var layout = history.draft[orientation]; update(&layout)
        history.update(layout, orientation: orientation); history.endChange()
    }
    private func orientationLabel(_ value: PSVirtualLayoutOrientation) -> String {
        switch value {
        case .portrait: psLocalizedString("controller.layout.orientation.portrait")
        case .landscape: psLocalizedString("controller.layout.orientation.landscape")
        }
    }
    private func presetLabel(_ value: PSVirtualLayoutPreset) -> String {
        switch value {
        case .dualSense: psLocalizedString("controller.layout.preset.dualSense")
        case .compact: psLocalizedString("controller.layout.preset.compact")
        case .sticksFirst: psLocalizedString("controller.layout.preset.sticksFirst")
        }
    }
    private func optionalSlider(_ title: String, field: WritableKeyPath<PSVirtualControlPlacement, Double?>, fallback: Double, range: ClosedRange<Double>) -> some View {
        editorSlider(title, value: Binding(get: { history.draft[orientation].controls[selectedID]?[keyPath: field] ?? fallback },
            set: { newValue in var layout = history.draft[orientation]; var value = layout.controls[selectedID] ?? .init(); value[keyPath: field] = newValue; layout.controls[selectedID] = value; history.update(layout, orientation: orientation) }), range: range)
    }
    private func editorSlider(_ title: String, value: Binding<Double>, range: ClosedRange<Double>) -> some View {
        VStack(spacing: 6) {
            HStack {
                Text(psLocalizedString(title)).psFont(.subheadline)
                Spacer()
                Text("\(Int(value.wrappedValue * 100))%").psFont(.caption).monospacedDigit().foregroundStyle(PSThemePalette.textSecondary)
            }
            Slider(value: value, in: range) { active in if active { history.beginChange() } else { history.endChange() } }
                .tint(PSThemePalette.brandAccent).frame(minHeight: 44)
                .accessibilityLabel(psLocalizedString(title))
        }.padding(16)
    }
    private func tool(_ icon: String, label: String, disabled: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: icon).frame(width: 44, height: 44) }
            .foregroundStyle(PSThemePalette.darkTextPrimary).disabled(disabled)
            .accessibilityLabel(psLocalizedString(label))
    }
}

private struct PSVirtualGamepadEditorSurface: UIViewRepresentable {
    let referenceSize: CGSize
    let style: PSVirtualGamepadStyle
    let layouts: PSVirtualGamepadLayouts
    let scale: Double
    let opacity: Double
    let selectedID: String
    let testing: Bool
    let haptics: Bool
    let tapToClick: Bool
    let onSelect: (String) -> Void
    let onEdit: (String, PSVirtualControlPlacement) -> Void
    let onEditingChanged: (Bool) -> Void
    let onInput: (PSControllerInputSnapshot) -> Void

    func makeUIView(context: Context) -> PSVirtualGamepadEditorViewportView { PSVirtualGamepadEditorViewportView() }
    func updateUIView(_ viewport: PSVirtualGamepadEditorViewportView, context: Context) {
        viewport.referenceSize = referenceSize
        let view = viewport.surface
        if view.editing == testing { view.cancelAll() }
        view.editing = !testing; view.mode = .fullGamepad; view.layouts = layouts
        view.style = style
        view.controlScale = scale; view.controlOpacity = opacity; view.selectedControlID = selectedID
        view.hapticsEnabled = testing && haptics; view.tapToClick = tapToClick
        view.onSelectControl = onSelect; view.onEditControl = onEdit; view.onEditingChanged = onEditingChanged
        // 草稿试玩只向当前输入通道发送；编辑手势保持零输入。
        view.onInput = testing ? onInput : nil
        viewport.setNeedsLayout(); view.setNeedsLayout(); view.setNeedsDisplay()
    }
    static func dismantleUIView(_ viewport: PSVirtualGamepadEditorViewportView, coordinator: ()) {
        let view = viewport.surface
        view.cancelAll(); view.onInput = nil; view.onEditingChanged?(false)
        view.onEditControl = nil; view.onSelectControl = nil; view.onEditingChanged = nil
    }
}

/// UIKit 在固定设计坐标内计算命中区域，再整体缩放到预览区域，触摸坐标随变换自动换算。
@MainActor
private final class PSVirtualGamepadEditorViewportView: UIView {
    let surface = PSVirtualGamepadSurfaceView()
    var referenceSize = CGSize(width: 852, height: 393)

    init() {
        super.init(frame: .zero)
        accessibilityIdentifier = "virtual-layout-viewport"
        clipsToBounds = true
        surface.usesViewportSafeArea = false
        addSubview(surface)
    }
    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }
    override func layoutSubviews() {
        super.layoutSubviews()
        let factor = min(bounds.width / referenceSize.width, bounds.height / referenceSize.height)
        surface.transform = .identity
        surface.bounds = CGRect(origin: .zero, size: referenceSize)
        surface.center = CGPoint(x: bounds.midX, y: bounds.midY)
        surface.transform = CGAffineTransform(scaleX: factor, y: factor)
        surface.setNeedsLayout(); surface.layoutIfNeeded()
    }
}
