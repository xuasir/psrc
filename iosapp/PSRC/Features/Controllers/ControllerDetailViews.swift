import SwiftUI
private struct PSControllerChoice: Hashable, Identifiable {let id: String; let name: String}


// MARK: - 1. 连接状态与交互式 DualSense 可视化测试

struct ControllerConnectionDetailView: View {
    @Bindable var controllerStore: PSRCControllerStore
    @State private var buttonHistory: [PSDualSenseButton] = []
    @State private var previousPressed: Set<PSDualSenseButton> = []

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.settingsMaximumWidth) {
            hardwareStatusSection
            interactiveDualSenseTester
            stickAndTriggerDisclosureSection
        }
        .onAppear {
            controllerStore.refreshConnectedControllers()
            controllerStore.startInputPolling()
        }
        .onChange(of: controllerStore.inputSnapshot.pressedButtons) { _, pressed in
            let newlyPressed = pressed.subtracting(previousPressed)
            previousPressed = pressed
            for button in PSDualSenseButton.protocolOrder where newlyPressed.contains(button) {
                appendHistory(button)
            }
        }
        .onDisappear {
            controllerStore.stopInputPolling()
        }
    }

    private var controllerPicker: some View {
        let disabled = PSControllerChoice(id: "", name: psLocalizedString("controller.connection.disabled"))
        let options = [disabled] + controllerStore.connectedControllers.map {PSControllerChoice(id: $0.id, name: $0.productName)}
        let selection = Binding<PSControllerChoice>(get: {options.first(where: {$0.id == controllerStore.selectedControllerID}) ?? disabled}, set: {controllerStore.selectController($0.id.isEmpty ? nil : $0.id)})
        return PSSettingsPicker(title: psLocalizedString("controller.connection.selected"), systemImage: "gamecontroller", options: options, selection: selection) { $0.name }
    }

    private var hardwareStatusSection: some View {
        PSSettingsForm(title: psLocalizedString("controller.connection.hardware_title")) {
            controllerPicker

            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .firstTextBaseline) {
                    Text(
                        controllerStore.selectedController?.productName
                            ?? psLocalizedString("controller.connection.empty_title")
                    )
                    .psFont(.body, weight: .semibold)
                    .foregroundStyle(PSThemePalette.textPrimary)

                    Spacer(minLength: 8)

                    if let battery = controllerStore.selectedController?.batteryLevel {
                        Text("\(Int(battery * 100))%")
                            .psFont(.caption, monospacedDigits: true)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    } else {
                        Button {
                            controllerStore.refreshConnectedControllers()
                            controllerStore.startInputPolling()
                        } label: {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 13, weight: .semibold))
                                .foregroundStyle(PSThemePalette.brandAccent)
                                .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(psLocalizedString("common.refresh"))
                    }
                }

                if let primary = controllerStore.selectedController {
                    HStack(spacing: 6) {
                        Circle()
                            .fill(PSThemePalette.brandAccent)
                            .frame(width: 6, height: 6)
                        Text(psLocalizedString("controller.status.connected"))
                            .psFont(.caption, weight: .medium)
                            .foregroundStyle(PSThemePalette.brandAccent)
                    }

                    DisclosureGroup(psLocalizedString("controller.connection.device_details")) {
                        VStack(spacing: 8) {
                            PSSettingsFact(label: psLocalizedString("controller.connection.category"), value: primary.vendorCategory)
                            PSSettingsFact(label: psLocalizedString("controller.connection.capabilities"), value: capabilitySummary(primary))
                        }
                        .padding(.top, 8)
                    }
                    .psFont(.body)
                    .tint(PSThemePalette.brandAccent)
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("controller-device-details")
                } else {
                    Text(psLocalizedString("controller.connection.empty_detail"))
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .psSurface(radius: PSLayoutPolicy.cardRadius)
            .accessibilityIdentifier("controller-connection-summary")
        }
    }

    /// 对齐 xbxrc ControllerTestView：交互式手柄图示 + 横向按键历史带 + 扳机进度条。
    private var interactiveDualSenseTester: some View {
        PSSettingsForm(title: psLocalizedString("controller.tester.eyebrow")) {
            VStack(alignment: .leading, spacing: 14) {
                PSDualSenseArtworkView(snapshot: controllerStore.inputSnapshot) { rawButton in
                    let resolved = controllerStore.effectiveButton(for: rawButton)
                    let isPressed = controllerStore.inputSnapshot.pressedButtons.contains(resolved)
                    controllerStore.setSimulatedButton(rawButton, pressed: !isPressed)
                }

                inputHistoryStrip

                HStack(spacing: 12) {
                    triggerMeter(label: "L2", value: controllerStore.inputSnapshot.l2Pressure)
                    triggerMeter(label: "R2", value: controllerStore.inputSnapshot.r2Pressure)
                }

                PSInlineHint(text: psLocalizedString("controller.tester.hint"))
            }
            .padding(16)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
        }
    }

    private var inputHistoryStrip: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal) {
                HStack(spacing: 14) {
                    if buttonHistory.isEmpty {
                        Text(psLocalizedString("controller.tester.history_placeholder"))
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
                    } else {
                        ForEach(Array(buttonHistory.enumerated()), id: \.offset) { index, button in
                            Text(button.symbolLabel)
                                .psFont(.body, weight: .semibold)
                                .foregroundStyle(
                                    index == buttonHistory.count - 1
                                        ? PSThemePalette.brandAccent
                                        : PSThemePalette.textSecondary
                                )
                                .frame(minWidth: 24, minHeight: 36)
                                .id(index)
                        }
                    }
                }
            }
            .scrollIndicators(.hidden)
            .frame(minHeight: 38)
            .overlay(alignment: .bottom) {
                Rectangle()
                    .fill(PSThemePalette.border)
                    .frame(height: 1)
            }
            .onChange(of: buttonHistory.count) { _, count in
                if count > 0 {
                    withAnimation(.easeOut(duration: 0.16)) {
                        proxy.scrollTo(count - 1, anchor: .trailing)
                    }
                }
            }
        }
        .accessibilityIdentifier("controller-input-history")
    }

    private var stickAndTriggerDisclosureSection: some View {
        DisclosureGroup(psLocalizedString("controller.tester.sticks_triggers")) {
            VStack(spacing: 8) {
                PSSettingsFact(
                    label: psLocalizedString("controller.tester.left_stick"),
                    value: String(format: "%.2f, %.2f", controllerStore.inputSnapshot.leftStickX, controllerStore.inputSnapshot.leftStickY),
                    monospacedDigits: true
                )
                PSSettingsFact(
                    label: psLocalizedString("controller.tester.right_stick"),
                    value: String(format: "%.2f, %.2f", controllerStore.inputSnapshot.rightStickX, controllerStore.inputSnapshot.rightStickY),
                    monospacedDigits: true
                )
                PSSettingsFact(
                    label: "L2 / R2",
                    value: "\(Int(controllerStore.inputSnapshot.l2Pressure * 100))% / \(Int(controllerStore.inputSnapshot.r2Pressure * 100))%",
                    monospacedDigits: true
                )
            }
            .padding(.top, 8)
        }
        .psFont(.body)
        .tint(PSThemePalette.brandAccent)
        .padding(16)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
    }

    private func triggerMeter(label: String, value: Double) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(label)
                    .psFont(.caption, weight: .semibold)
                    .foregroundStyle(PSThemePalette.textSecondary)
                Spacer()
                Text("\(Int(value * 100))%")
                    .psFont(.caption, weight: .semibold, monospacedDigits: true)
                    .foregroundStyle(PSThemePalette.textPrimary)
            }
            GeometryReader { proxy in
                ZStack(alignment: .leading) {
                    Capsule(style: .continuous)
                        .fill(PSThemePalette.filterTrack)
                    Capsule(style: .continuous)
                        .fill(PSThemePalette.brandAccent)
                        .frame(width: max(4, proxy.size.width * value))
                }
            }
            .frame(height: 5)
        }
        .padding(10)
        .psSurface(radius: PSLayoutPolicy.rowRadius)
    }

    private func appendHistory(_ button: PSDualSenseButton) {
        buttonHistory.append(button)
        if buttonHistory.count > 12 {
            buttonHistory.removeFirst(buttonHistory.count - 12)
        }
    }

    private func capabilitySummary(_ info: PSConnectedControllerInfo) -> String {
        var caps: [String] = []
        if info.supportsHaptics { caps.append(psLocalizedString("controller.capability.haptics")) }
        if info.supportsAdaptiveTriggers { caps.append(psLocalizedString("controller.capability.adaptive_triggers")) }
        if info.supportsMotion { caps.append(psLocalizedString("controller.capability.gyro")) }
        if info.supportsTouchpad { caps.append(psLocalizedString("controller.capability.touchpad")) }
        return caps.isEmpty ? psLocalizedString("controller.capability.standard_mfi") : caps.joined(separator: " · ")
    }
}

// MARK: - 2. 触屏与触控板设置 + 实时触控板试玩区

struct ControllerTouchDetailView: View {
    @Bindable var controllerStore: PSRCControllerStore
    @State private var showsLayoutEditor = false

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            // 首屏直接调节模式、透明度、缩放与触觉；完整 420pt 虚拟手柄预览收口为独立子页，不再挤占参数区
            PSSettingsForm(
                title: psLocalizedString("controller.touch.mode_section"),
                eyebrow: psLocalizedString("controller.touch.eyebrow")
            ) {
                PSSegmentedFilter(
                    options: PSTouchOverlayMode.allCases,
                    selection: $controllerStore.preferences.touchOverlayMode
                ) { mode in
                    switch mode {
                    case .fullGamepad: return psLocalizedString("controller.touch.mode.full_short")
                    case .touchpadOnly: return psLocalizedString("controller.touch.mode.touchpad_short")
                    case .hidden: return psLocalizedString("controller.touch.mode.hidden")
                    }
                }

                PSSettingsGroup {
                    PSSettingsPicker(
                        title: psLocalizedString("controller.layout.style"),
                        systemImage: "square.grid.2x2",
                        options: PSVirtualGamepadStyle.allCases,
                        selection: $controllerStore.preferences.gamepadStyle
                    ) { psLocalizedString($0.titleKey) }
                    .accessibilityIdentifier("controller-touch-layout")

                    Button { showsLayoutEditor = true } label: {
                        PSNavigationRow(
                            title: psLocalizedString("controller.layout.title"),
                            subtitle: psLocalizedString("controller.layout.entry_hint"),
                            systemImage: "hand.draw", compact: true, showsSurface: false
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("controller-layout-editor")
                    NavigationLink {
                        VirtualGamepadPreviewSubpage(controllerStore: controllerStore)
                    } label: {
                        PSNavigationRow(
                            title: psLocalizedString("controller.virtual.preview"),
                            subtitle: psLocalizedString("controller.virtual.preview_subtitle"),
                            systemImage: "gamecontroller",
                            compact: true,
                            showsSurface: false
                        )
                    }
                    .buttonStyle(.plain)

                    PSSliderRow(
                        title: psLocalizedString("controller.touch.opacity"),
                        value: $controllerStore.preferences.touchOpacity,
                        range: 0.25...1.0,
                        valueLabel: "\(Int(controllerStore.preferences.touchOpacity * 100))%"
                    )

                    PSSliderRow(
                        title: psLocalizedString("controller.touch.scale"),
                        value: $controllerStore.preferences.touchScale,
                        range: 0.75...1.30,
                        valueLabel: "\(Int(controllerStore.preferences.touchScale * 100))%"
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("controller.touch.haptics"),
                        subtitle: psLocalizedString("controller.touch.haptics_subtitle"),
                        systemImage: "iphone.radiowaves.left.and.right",
                        isOn: $controllerStore.preferences.touchButtonHaptics
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("controller.touch.tap_to_click"),
                        subtitle: psLocalizedString("controller.touch.tap_to_click_subtitle"),
                        systemImage: "hand.point.up.left",
                        isOn: $controllerStore.preferences.touchpadTapToClick
                    )
                }
            }
            // 交互式 DualSense 触控板画布
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    PSEyebrow(text: psLocalizedString("controller.touch.canvas_eyebrow"))
                    Spacer()
                    Text(
                        String(
                            format: "X %.2f · Y %.2f",
                            controllerStore.inputSnapshot.touchpadX,
                            controllerStore.inputSnapshot.touchpadY
                        )
                    )
                    .psFont(.caption, weight: .semibold, monospacedDigits: true)
                    .foregroundStyle(PSThemePalette.brandAccent)
                }

                GeometryReader { proxy in
                    ZStack {
                        RoundedRectangle(cornerRadius: PSLayoutPolicy.cardRadius, style: .continuous)
                            .fill(PSThemePalette.filterTrack)
                            .overlay {
                                RoundedRectangle(cornerRadius: PSLayoutPolicy.cardRadius, style: .continuous)
                                    .strokeBorder(
                                        controllerStore.inputSnapshot.touchpadActive
                                            ? PSThemePalette.brandAccent
                                            : PSThemePalette.border,
                                        lineWidth: controllerStore.inputSnapshot.touchpadActive ? 1.5 : 1
                                    )
                            }

                        if controllerStore.inputSnapshot.touchpadActive {
                            Circle()
                                .fill(PSThemePalette.brandAccent.opacity(0.35))
                                .overlay {
                                    Circle().strokeBorder(PSThemePalette.brandAccent, lineWidth: 2)
                                }
                                .frame(width: 34, height: 34)
                                .position(
                                    x: proxy.size.width * controllerStore.inputSnapshot.touchpadX,
                                    y: proxy.size.height * controllerStore.inputSnapshot.touchpadY
                                )
                        } else {
                            VStack(spacing: 6) {
                                PSPlayStationSymbolRow(symbolSize: 10, spacing: 8, tint: PSThemePalette.icon)
                                Text(psLocalizedString("controller.touch.canvas_prompt"))
                                    .psFont(.caption)
                                    .foregroundStyle(PSThemePalette.textSecondary)
                            }
                        }
                    }
                    .gesture(
                        DragGesture(minimumDistance: 0)
                            .onChanged { value in
                                let nx = value.location.x / max(proxy.size.width, 1)
                                let ny = value.location.y / max(proxy.size.height, 1)
                                controllerStore.updateTouchpad(active: true, x: nx, y: ny)
                            }
                            .onEnded { _ in
                                controllerStore.updateTouchpad(
                                    active: false,
                                    x: controllerStore.inputSnapshot.touchpadX,
                                    y: controllerStore.inputSnapshot.touchpadY
                                )
                            }
                    )
                }
                .frame(height: 150)
            }
            .padding(16)
            .psSurface(radius: PSLayoutPolicy.cardRadius)
        }
        .fullScreenCover(isPresented: $showsLayoutEditor) {
            PSVirtualGamepadEditor(controllerStore: controllerStore)
        }
    }
}

// MARK: - 3. 按键与自定义映射

struct ControllerMappingDetailView: View {
    @Bindable var controllerStore: PSRCControllerStore
    @State private var confirmsReset = false

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(title: psLocalizedString("controller.mapping.quick_section")) {
                PSSettingsGroup {
                    PSSliderRow(
                        title: psLocalizedString("controller.mapping.deadzone"),
                        value: $controllerStore.preferences.stickDeadzone,
                        range: 0...0.5,
                        valueLabel: "\(Int(controllerStore.preferences.stickDeadzone * 100))%"
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("controller.mapping.swap_cross_circle"),
                        subtitle: psLocalizedString("controller.mapping.swap_cross_circle_subtitle"),
                        systemImage: "arrow.left.arrow.right",
                        isOn: $controllerStore.preferences.swapCrossAndCircle
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("controller.mapping.by_position"),
                        subtitle: psLocalizedString("controller.mapping.by_position_subtitle"),
                        systemImage: "square.grid.2x2",
                        isOn: $controllerStore.preferences.mapButtonsByPosition
                    )
                }
            }

            PSSettingsForm(title: psLocalizedString("controller.mapping.table_section")) {
                // 所有带 > 箭头的按键映射行收进分组轻容器并走原生 Push 子页捕获
                PSSettingsGroup {
                    ForEach(PSDualSenseButton.allCases) { source in
                        let mapped = controllerStore.effectiveButton(for: source)
                        NavigationLink {
                            ButtonRemapCaptureSubpage(sourceButton: source, controllerStore: controllerStore)
                        } label: {
                            HStack(spacing: 12) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(source.symbolLabel)
                                        .psFont(.body, weight: .medium)
                                        .foregroundStyle(PSThemePalette.textPrimary)
                                    Text(
                                        mapped == source
                                            ? psLocalizedString("controller.mapping.default_label")
                                            : psLocalizedFormat("controller.mapping.remapped_format", mapped.symbolLabel)
                                    )
                                    .psFont(.caption)
                                    .foregroundStyle(PSThemePalette.textSecondary)
                                }
                                Spacer(minLength: 8)
                                Text(mapped.symbolLabel)
                                    .psFont(.caption, weight: .semibold)
                                    .foregroundStyle(mapped == source ? PSThemePalette.textSecondary : PSThemePalette.brandAccent)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
                            }
                            .padding(.horizontal, PSLayoutPolicy.rowInset)
                            .padding(.vertical, 10)
                            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }

                PSSettingsGroup {
                    PSSettingsActionButton(
                        title: psLocalizedString("controller.mapping.reset_all"),
                        systemImage: "arrow.counterclockwise",
                        role: .destructive
                    ) {
                        confirmsReset = true
                    }
                }
            }
        }
        .confirmationDialog(
            psLocalizedString("controller.mapping.reset_all"),
            isPresented: $confirmsReset,
            titleVisibility: .visible
        ) {
            Button(psLocalizedString("controller.mapping.reset_all"), role: .destructive) {
                controllerStore.resetMappings()
            }
            Button(psLocalizedString("common.cancel"), role: .cancel) {}
        }
    }
}

private struct VirtualGamepadPreviewSubpage: View {
    @Bindable var controllerStore: PSRCControllerStore

    var body: some View {
        PSPageScroll(spacing: 16, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSVirtualGamepadOverlay(
                mode: controllerStore.preferences.touchOverlayMode == .hidden ? .fullGamepad : controllerStore.preferences.touchOverlayMode,
                opacity: controllerStore.preferences.touchOpacity,
                scale: controllerStore.preferences.touchScale,
                hapticsEnabled: controllerStore.preferences.touchButtonHaptics,
                controllerStore: controllerStore
            )
            .frame(height: 420)
            .background(PSThemePalette.darkCanvas)
            .clipShape(RoundedRectangle(cornerRadius: PSLayoutPolicy.cardRadius, style: .continuous))

            PSSettingsGroup {
                PSSliderRow(
                    title: psLocalizedString("controller.touch.opacity"),
                    value: $controllerStore.preferences.touchOpacity,
                    range: 0.25...1.0,
                    valueLabel: "\(Int(controllerStore.preferences.touchOpacity * 100))%"
                )
                PSSliderRow(
                    title: psLocalizedString("controller.touch.scale"),
                    value: $controllerStore.preferences.touchScale,
                    range: 0.75...1.30,
                    valueLabel: "\(Int(controllerStore.preferences.touchScale * 100))%"
                )
            }
        }
        .psPageToolbar(title: psLocalizedString("controller.virtual.preview"), showsBack: true)
        .psThemeCanvas()
    }
}

private struct ButtonRemapCaptureSubpage: View {
    @Environment(\.dismiss) private var dismiss
    let sourceButton: PSDualSenseButton
    @Bindable var controllerStore: PSRCControllerStore

    var body: some View {
        PSPageScroll(spacing: PSLayoutPolicy.groupSpacing, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            VStack(alignment: .leading, spacing: 8) {
                PSEyebrow(text: psLocalizedString("controller.mapping.capture_eyebrow"))
                Text(psLocalizedFormat("controller.mapping.capture_title_format", sourceButton.symbolLabel))
                    .psFont(.sectionTitle, weight: .bold)
                    .foregroundStyle(PSThemePalette.textPrimary)
                Text(psLocalizedString("controller.mapping.capture_hint"))
                    .psFont(.subheadline)
                    .foregroundStyle(PSThemePalette.textSecondary)
            }
            .padding(16)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)

            LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: 8)], spacing: 8) {
                ForEach(PSDualSenseButton.allCases) { target in
                    let isCurrent = controllerStore.effectiveButton(for: sourceButton) == target
                    Button {
                        controllerStore.remap(source: sourceButton, to: target)
                        dismiss()
                    } label: {
                        Text(target.symbolLabel)
                            .psFont(.body, weight: .semibold)
                            .foregroundStyle(isCurrent ? PSThemePalette.onBrand : PSThemePalette.textPrimary)
                            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget)
                            .background {
                                RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                    .fill(isCurrent ? PSThemePalette.brand : PSThemePalette.filterTrack)
                                    .overlay {
                                        RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                            .strokeBorder(PSThemePalette.border, lineWidth: 1)
                                    }
                            }
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .psPageToolbar(
            title: psLocalizedString("controller.mapping.capture_nav_title"),
            showsBack: true,
            presentation: .navigation
        )
        .psThemeCanvas()
        .onAppear {
            controllerStore.refreshConnectedControllers()
            controllerStore.startInputPolling()
            controllerStore.onPhysicalButton = { target in
                controllerStore.remap(source: sourceButton, to: target)
                dismiss()
            }
        }
        .onDisappear {
            controllerStore.onPhysicalButton = nil
            controllerStore.stopInputPolling()
        }
    }
}

// MARK: - 4. 震动、DualSense 真触觉、自适应扳机与陀螺仪

struct ControllerHapticsDetailView: View {
    @Bindable var controllerStore: PSRCControllerStore

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(
                title: psLocalizedString("controller.haptics.section"),
                eyebrow: psLocalizedString("controller.haptics.eyebrow")
            ) {
                PSSettingsGroup {
                    PSSettingsActionButton(title: psLocalizedString("controller.haptics.test"), systemImage: "waveform") { controllerStore.testRumble() }

                    PSSettingsPicker(
                        title: psLocalizedString("controller.haptics.rumble_intensity"),
                        systemImage: "waveform",
                        options: PSRumbleIntensity.allCases,
                        selection: $controllerStore.preferences.rumbleIntensity
                    ) { rumbleLabel($0) }

                    PSSettingsToggle(
                        title: psLocalizedString("controller.haptics.enhanced_haptics"),
                        subtitle: psLocalizedString("controller.haptics.enhanced_haptics_hint"),
                        systemImage: "waveform.path.ecg",
                        isOn: $controllerStore.preferences.enhancedControllerHaptics
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("controller.haptics.adaptive_follow"),
                        subtitle: psLocalizedString("controller.haptics.adaptive_follow_subtitle"),
                        systemImage: "dial.medium",
                        isOn: $controllerStore.preferences.adaptiveTriggerFollowConsole
                    )

                    if !controllerStore.preferences.adaptiveTriggerFollowConsole {
                        PSSliderRow(
                            title: psLocalizedString("controller.haptics.adaptive_strength"),
                            value: $controllerStore.preferences.adaptiveTriggerStrength,
                            range: 0.0...1.0,
                            valueLabel: "\(Int(controllerStore.preferences.adaptiveTriggerStrength * 100))%"
                        )
                    }

                    PSSettingsToggle(
                        title: psLocalizedString("controller.haptics.gyroscope"),
                        subtitle: psLocalizedString("controller.haptics.gyroscope_subtitle"),
                        systemImage: "gyroscope",
                        isOn: $controllerStore.preferences.gyroscopeEnabled
                    )
                }

                if let error = controllerStore.feedbackError {
                    Text(error)
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.danger)
                        .padding(.horizontal, 4)
                }
            }

            PSSettingsForm(title: psLocalizedString("controller.audio.section")) {
                PSInlineHint(text: psLocalizedString(controllerStore.supportsMicrophoneButton ? "controller.audio.mute_button" : "controller.audio.toolbar_mute"))
                PSInlineHint(text: psLocalizedString("controller.audio.system_route"))
            }
        }
    }

    private func rumbleLabel(_ level: PSRumbleIntensity) -> String {
        switch level {
        case .off: return psLocalizedString("controller.rumble.off")
        case .veryWeak: return psLocalizedString("controller.rumble.very_weak")
        case .weak: return psLocalizedString("controller.rumble.weak")
        case .standard: return psLocalizedString("controller.rumble.standard")
        case .strong: return psLocalizedString("controller.rumble.strong")
        case .veryStrong: return psLocalizedString("controller.rumble.very_strong")
        }
    }
}

// MARK: - 5. 串流菜单与方向键触控板模拟快捷组合

struct ControllerShortcutsDetailView: View {
    @Bindable var controllerStore: PSRCControllerStore

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(
                title: psLocalizedString("controller.shortcuts.menu_section"),
                eyebrow: psLocalizedString("controller.shortcuts.eyebrow")
            ) {
                PSSettingsGroup {
                    PSSettingsToggle(
                        title: psLocalizedString("controller.shortcuts.menu_toggle"),
                        subtitle: psLocalizedString("controller.shortcuts.menu_subtitle"),
                        systemImage: "sidebar.left",
                        isOn: $controllerStore.preferences.streamMenuShortcutEnabled
                    )

                    PSSettingsActionButton(
                        title: psLocalizedString("controller.shortcuts.preset_default_menu"),
                        systemImage: "sparkles"
                    ) {
                        controllerStore.preferences.streamMenuCombo = [.l1, .r1, .l3, .r3]
                    }

                    PSSettingsActionButton(
                        title: psLocalizedString("controller.shortcuts.preset_ps_options"),
                        systemImage: "command"
                    ) {
                        controllerStore.preferences.streamMenuCombo = [.ps, .options]
                    }
                }

                PSFactGroup {
                    PSSettingsFact(
                        label: psLocalizedString("controller.shortcuts.current_combo"),
                        value: controllerStore.preferences.streamMenuCombo.map(\.symbolLabel).joined(separator: " + ")
                    )
                }
            }

            PSSettingsForm(title: psLocalizedString("controller.shortcuts.dpad_section")) {
                PSSettingsGroup {
                    PSSettingsToggle(
                        title: psLocalizedString("controller.shortcuts.dpad_toggle"),
                        subtitle: psLocalizedString("controller.shortcuts.dpad_subtitle"),
                        systemImage: "dpad",
                        isOn: $controllerStore.preferences.dpadTouchpadEmulationEnabled
                    )
                }

                PSFactGroup {
                    PSSettingsFact(
                        label: psLocalizedString("controller.shortcuts.dpad_combo"),
                        value: controllerStore.preferences.dpadTouchpadToggleCombo.map(\.symbolLabel).joined(separator: " + ")
                    )
                }
            }
        }
    }
}

// MARK: - 通用滑块设置行

struct PSSliderRow: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let title: String
    @Binding var value: Double
    let range: ClosedRange<Double>
    var step: Double? = nil
    let valueLabel: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(title)
                    .psFont(.body, weight: .regular)
                    .foregroundStyle(PSThemePalette.textPrimary)
                Spacer()
                Text(valueLabel)
                    .psFont(.subheadline, weight: .semibold, monospacedDigits: true)
                    .foregroundStyle(PSThemePalette.brandAccent)
            }

            if let step {
                Slider(value: $value, in: range, step: step)
                    .tint(PSThemePalette.brandAccent)
            } else {
                Slider(value: $value, in: range)
                    .tint(PSThemePalette.brandAccent)
            }
        }
        .padding(.horizontal, PSLayoutPolicy.rowInset)
        .padding(.vertical, 10)
        .frame(minHeight: PSControlMetrics.minimumHitTarget)
        .background {
            if !inGroupedSurface {
                Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
            }
        }
    }
}
