import SwiftUI

/// 对标 xbxrc StreamingControlsOverlay：左右 52pt 极窄纯图标悬浮蓝宝石玻璃轨道 + 固定置底危险断连/休眠 + 独立画质/诊断浮窗。
struct PSStreamingControlsOverlay: View {
    @Bindable var streamStore: PSRCStreamStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore

    @State private var toastMessage: String?
    @State private var toastTask: Task<Void, Never>?
    @State private var showsLayoutEditor = false

    var body: some View {
        ZStack {
            // 顶部极简操作反馈胶囊
            if let toastMessage {
                VStack {
                    Text(toastMessage)
                        .psFont(.caption, weight: .semibold)
                        .foregroundStyle(PSThemePalette.darkTextPrimary)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .background(
                            PSThemePalette.color(hex: PSThemePaletteHex.streamSurfaceTop, alpha: 0.86),
                            in: Capsule(style: .continuous)
                        )
                        .overlay {
                            Capsule(style: .continuous)
                                .strokeBorder(PSThemePalette.border, lineWidth: 1)
                        }
                    Spacer()
                }
                .padding(.top, 58)
                .allowsHitTesting(false)
                .transition(.opacity)
            }

            // 左右极窄 52pt 纯图标玻璃轨道（横屏窄高下常规按钮可滚，危险断连/休眠永驻底端）
            if streamStore.showsControlsOverlay {
                GeometryReader { proxy in
                    let maxRailHeight = max(200, proxy.size.height - 80)
                    let opHeight = min(maxRailHeight, 396)
                    let diagHeight = min(maxRailHeight, 212)

                    HStack(alignment: .center) {
                        operationRail(height: opHeight)
                            .accessibilityIdentifier("stream-operations-rail")

                        Spacer(minLength: 0)

                        diagnosticsIconRail(height: diagHeight)
                            .accessibilityIdentifier("stream-diagnostics-rail")
                    }
                    .padding(.horizontal, 14)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                .transition(.opacity)
            }

            // 浮窗展开时允许点击任意空白区域关闭当前浮窗，避免误隐藏整条轨道
            if streamStore.showsPicturePanel || streamStore.showsDiagnosticsRail {
                Color.black.opacity(0.28)
                    .ignoresSafeArea()
                    .onTapGesture {
                        withAnimation(.easeInOut(duration: 0.18)) {
                            streamStore.showsPicturePanel = false
                            streamStore.showsDiagnosticsRail = false
                        }
                    }
            }

            // 独立画面与渲染浮窗面板
            if streamStore.showsPicturePanel {
                GeometryReader { proxy in
                    pictureSettingsFloatingPanel(maxHeight: max(120, proxy.size.height - 24))
                        .padding(.horizontal, 12)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                .transition(.opacity.combined(with: .scale(scale: 0.96)))
            }

            // 独立详细诊断浮窗面板
            if streamStore.showsDiagnosticsRail {
                diagnosticsFloatingPanel
                    .transition(.opacity.combined(with: .scale(scale: 0.96)))
            }
        }
        .onDisappear {
            toastTask?.cancel()
        }
        .fullScreenCover(isPresented: $showsLayoutEditor) {
            PSVirtualGamepadEditor(controllerStore: controllerStore)
        }
    }

    // MARK: - 左侧 52pt 极窄操作轨道

    private func operationRail(height: CGFloat) -> some View {
        VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(spacing: 2) {
                    if streamStore.allowsControllerOverlay {
                    dockButton(
                        systemName: touchModeIcon(streamStore.touchOverlayMode),
                        label: touchModeShortLabel(streamStore.touchOverlayMode),
                        active: streamStore.touchOverlayMode != .hidden
                    ) {
                        streamStore.cycleTouchOverlayMode()
                        showToast(touchModeShortLabel(streamStore.touchOverlayMode))
                    }
                    touchLayoutMenu
                    dockButton(systemName: "hand.draw", label: psLocalizedString("controller.layout.title")) {
                        controllerStore.resetVirtualInput()
                        showsLayoutEditor = true
                    }
                    }

                    dockButton(
                        systemName: "slider.horizontal.3",
                        label: psLocalizedString("stream.rail.render"),
                        active: streamStore.showsPicturePanel
                    ) {
                        withAnimation(.easeInOut(duration: 0.18)) {
                            streamStore.showsDiagnosticsRail = false
                            streamStore.showsPicturePanel.toggle()
                        }
                    }

                    dockButton(
                        systemName: streamStore.isMicMuted ? "mic.slash" : "mic.fill",
                        label: psLocalizedString(streamStore.isMicMuted ? "stream.rail.mic_muted" : "stream.rail.mic_live"),
                        active: !streamStore.isMicMuted
                    ) {
                        Task {
                            await streamStore.toggleMicrophone()
                            showToast(psLocalizedString(streamStore.microphoneErrorKey ?? (streamStore.isMicMuted ? "stream.rail.mic_muted" : "stream.rail.mic_live")))
                        }
                    }

                    dockButton(
                        systemName: streamStore.aspectMode == .fit
                            ? "arrow.up.left.and.arrow.down.right"
                            : "arrow.down.right.and.arrow.up.left",
                        label: psLocalizedString("stream.rail.aspect")
                    ) {
                        let all = PSVideoAspectMode.allCases
                        if let idx = all.firstIndex(of: streamStore.aspectMode) {
                            streamStore.aspectMode = all[(idx + 1) % all.count]
                            showToast(aspectLabel(streamStore.aspectMode))
                        }
                    }

                    if streamStore.allowsControllerOverlay { dockButton(
                        systemName: "playstation.logo",
                        label: "PS"
                    ) {
                        triggerQuickSystemButton(.ps, title: "PS")
                    }

                    dockButton(
                        systemName: "rectangle.and.hand.point.up.left.filled",
                        label: "Touchpad"
                    ) {
                        triggerQuickSystemButton(.touchpadClick, title: "Touchpad")
                    }
                    }
                }
            }
            .scrollIndicators(.hidden)

            // 细分隔线 + 固定置底红色危险断连与休眠图标按钮
            Rectangle()
                .fill(PSThemePalette.darkTextPrimary.opacity(0.18))
                .frame(width: 28, height: 1)
                .padding(.vertical, 4)
                .accessibilityHidden(true)

            dockButton(
                systemName: "rectangle.portrait.and.arrow.right",
                label: psLocalizedString("stream.rail.disconnect"),
                destructive: true
            ) {
                Task {
                    await streamStore.requestDisconnect(policy: settingsStore.general.disconnectAction)
                }
            }

            dockButton(
                systemName: "moon.zzz.fill",
                label: psLocalizedString("stream.rail.sleep_disconnect"),
                destructive: true
            ) {
                // 休眠主机属于不可逆电源动作，统一走二次确认，避免游戏途中误触休眠。
                streamStore.showsDisconnectConfirmation = true
            }
        }
        .padding(4)
        .frame(width: 52, height: height)
        .psSurface(radius: PSLayoutPolicy.cardRadius, prominent: true, forceDark: true)
    }

    private var touchLayoutMenu: some View {
        let selected = controllerStore.preferences.gamepadStyle
        return Menu {
            ForEach(PSVirtualGamepadStyle.allCases) { style in
                let title = psLocalizedString(style.titleKey)
                Button {
                    if selected != style { controllerStore.preferences.gamepadStyle = style }
                    if streamStore.touchOverlayMode != .fullGamepad { streamStore.touchOverlayMode = .fullGamepad }
                    showToast(title)
                } label: {
                    if style == selected { Label(title, systemImage: "checkmark") }
                    else { Text(title) }
                }
            }
        } label: {
            Image(systemName: "square.grid.2x2")
                .font(.system(size: 18, weight: .medium))
                .foregroundStyle(PSThemePalette.darkTextPrimary)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(psLocalizedString("controller.layout.style"))
        .accessibilityValue(psLocalizedString(selected.titleKey))
        .accessibilityIdentifier("stream-touch-layout")
    }

    // MARK: - 右侧 52pt 极窄诊断与收起轨道

    private func diagnosticsIconRail(height: CGFloat) -> some View {
        ScrollView(.vertical) {
            VStack(spacing: 2) {
                dockButton(
                    systemName: "waveform.path.ecg",
                    label: psLocalizedString("stream.rail.diagnostics"),
                    active: streamStore.showsDiagnosticsRail
                ) {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        streamStore.showsPicturePanel = false
                        streamStore.showsDiagnosticsRail.toggle()
                    }
                }
                dockButton(
                    systemName: "chart.bar.xaxis",
                    label: psLocalizedString("settings.audio.perf_overlay"),
                    active: settingsStore.activeProfile.audioNetwork.showStatsOverlayByDefault
                ) {
                    var next = settingsStore.activeProfile.audioNetwork
                    next.showStatsOverlayByDefault.toggle()
                    settingsStore.updateAudioNetwork(next)
                }
                dockButton(
                    systemName: "xmark",
                    label: psLocalizedString("common.close")
                ) {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        streamStore.showsPicturePanel = false
                        streamStore.showsDiagnosticsRail = false
                        streamStore.showsControlsOverlay = false
                    }
                }
            }
            .padding(4)
        }
        .scrollIndicators(.hidden)
        .frame(width: 52, height: height)
        .psSurface(radius: PSLayoutPolicy.cardRadius, prominent: true, forceDark: true)
    }

    // MARK: - 独立画面与渲染浮窗

    private func pictureSettingsFloatingPanel(maxHeight: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(psLocalizedString("stream.rail.render"))
                    .psFont(.headline, weight: .semibold)
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
                Spacer()
                Button {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        streamStore.showsPicturePanel = false
                    }
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(PSThemePalette.darkTextSecondary)
                        .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(psLocalizedString("common.close"))
            }

            // 横屏与辅助字号下滚动内容，关闭按钮保持可触达。
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(psLocalizedString("stream.rail.aspect"))
                            .psFont(.caption, weight: .semibold)
                            .foregroundStyle(PSThemePalette.darkTextSecondary)
                        HStack(spacing: 8) {
                            ForEach(PSVideoAspectMode.allCases) { mode in
                                let selected = streamStore.aspectMode == mode
                                Button {
                                    streamStore.aspectMode = mode
                                } label: {
                                    Text(aspectLabel(mode))
                                        .psFont(.caption, weight: .semibold)
                                        .foregroundStyle(selected ? PSThemePalette.onBrand : PSThemePalette.darkTextPrimary)
                                        .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget)
                                        .background(
                                            selected ? PSThemePalette.brand : PSThemePalette.color(hex: PSThemePaletteHex.filterTrackDark),
                                            in: RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                        )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        Text(psLocalizedString("settings.video.render_preset"))
                            .psFont(.caption, weight: .semibold)
                            .foregroundStyle(PSThemePalette.darkTextSecondary)
                        VStack(spacing: 6) {
                            ForEach(PSMetalRenderPreset.allCases) { preset in
                                let selected = streamStore.renderPreset == preset
                                Button {
                                    streamStore.renderPreset = preset
                                } label: {
                                    HStack {
                                        Text(renderPresetLabel(preset))
                                            .psFont(.subheadline, weight: selected ? .semibold : .regular)
                                            .foregroundStyle(PSThemePalette.darkTextPrimary)
                                        Spacer()
                                        if selected {
                                            Image(systemName: "checkmark")
                                                .font(.system(size: 12, weight: .bold))
                                                .foregroundStyle(PSThemePalette.darkBrandAccent)
                                        }
                                    }
                                    .padding(.horizontal, 12)
                                    .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget)
                                    .background(
                                        selected
                                            ? PSThemePalette.brand.opacity(0.32)
                                            : PSThemePalette.color(hex: PSThemePaletteHex.filterTrackDark),
                                        in: RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                    )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        Text(psLocalizedString("settings.video.deband"))
                            .psFont(.caption, weight: .semibold)
                            .foregroundStyle(PSThemePalette.darkTextSecondary)
                        HStack(spacing: 8) {
                            ForEach(PSVideoDebandMode.allCases) { mode in
                                let selected = streamStore.deband == mode
                                Button { streamStore.deband = mode } label: {
                                    Text(psLocalizedString(mode.localizationKey))
                                        .psFont(.caption, weight: .semibold)
                                        .foregroundStyle(selected ? PSThemePalette.onBrand : PSThemePalette.darkTextPrimary)
                                        .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget)
                                        .background(selected ? PSThemePalette.brand : PSThemePalette.color(hex: PSThemePaletteHex.filterTrackDark), in: RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous))
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("stream-deband-\(mode.rawValue)")
                                .accessibilityAddTraits(selected ? .isSelected : [])
                            }
                        }
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .padding(18)
        .frame(maxWidth: 320)
        .frame(maxHeight: min(maxHeight, 480))
        .psSurface(radius: PSLayoutPolicy.heroRadius, prominent: true, forceDark: true)
    }

    // MARK: - 独立实时诊断浮窗

    private var diagnosticsFloatingPanel: some View {
        let stats = streamStore.telemetry
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(psLocalizedString("stream.rail.diagnostics"))
                    .psFont(.headline, weight: .semibold)
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
                Spacer()
                Button {
                    withAnimation(.easeInOut(duration: 0.18)) {
                        streamStore.showsDiagnosticsRail = false
                    }
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(PSThemePalette.darkTextSecondary)
                        .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(psLocalizedString("common.close"))
            }
            VStack(spacing: 8) {
                diagnosticFact(label: "FPS", value: String(format: "%.1f", stats.fps), tone: .success)
                diagnosticFact(label: psLocalizedString("stream.stats.bitrate"), value: String(format: "%.1f Mbps", stats.bitrateMbps))
                diagnosticFact(label: "RTT", value: String(format: "%.1f ms", stats.rttMs), tone: stats.rttMs < 20 ? .success : .warning)
                diagnosticFact(label: psLocalizedString("stream.stats.loss"), value: String(format: "%.2f%%", stats.packetLossPercent), tone: stats.packetLossPercent < 1.0 ? .success : .danger)
                diagnosticFact(label: psLocalizedString("stream.stats.dropped_lost"), value: "\(stats.droppedFrames) / \(stats.lostFrames)")
                diagnosticFact(label: psLocalizedString("stream.stats.queue_depth"), value: "\(stats.decodeQueueDepth)")
                diagnosticFact(label: psLocalizedString("stream.stats.frame_age"), value: String(format: "%.1f ms", stats.pendingFrameAgeMs))
            }
        }
        .padding(18)
        .frame(maxWidth: 300)
        .psSurface(radius: PSLayoutPolicy.heroRadius, prominent: true, forceDark: true)
    }

    // MARK: - 统一 44×44 纯图标轨道按钮

    private func dockButton(
        systemName: String,
        label: String,
        active: Bool = false,
        destructive: Bool = false,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 18, weight: .medium))
                .foregroundStyle(destructive ? PSThemePalette.darkDanger : PSThemePalette.darkTextPrimary)
                .frame(width: 44, height: 44)
                .background(
                    active ? PSThemePalette.brand : Color.clear,
                    in: Circle()
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(active ? psLocalizedString("common.ready") : "")
    }

    private func diagnosticFact(label: String, value: String, tone: PSStatusTone = .neutral) -> some View {
        HStack {
            Text(label)
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.darkTextSecondary)
            Spacer(minLength: 8)
            Text(value)
                .psFont(.subheadline, weight: .semibold, monospacedDigits: true)
                .foregroundStyle(tone == .neutral ? PSThemePalette.darkTextPrimary : tone.foreground(forceDark: true))
        }
    }

    private func triggerQuickSystemButton(_ button: PSDualSenseButton, title: String) {
        controllerStore.pulseVirtualButton(button)
        showToast(title)
    }

    private func showToast(_ text: String) {
        toastTask?.cancel()
        withAnimation(.easeOut(duration: 0.16)) {
            toastMessage = text
        }
        toastTask = Task { @MainActor in
            try? await Task.sleep(for: .seconds(1.8))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.2)) {
                toastMessage = nil
            }
        }
    }

    private func touchModeIcon(_ mode: PSTouchOverlayMode) -> String {
        switch mode {
        case .fullGamepad: return "gamecontroller.fill"
        case .touchpadOnly: return "rectangle.and.hand.point.up.left"
        case .hidden: return "hand.raised.slash"
        }
    }
    private func touchModeShortLabel(_ mode: PSTouchOverlayMode) -> String {
        switch mode {
        case .fullGamepad: return psLocalizedString("controller.touch.mode.full_short")
        case .touchpadOnly: return psLocalizedString("controller.touch.mode.touchpad_short")
        case .hidden: return psLocalizedString("controller.touch.mode.hidden")
        }
    }
    private func aspectLabel(_ mode: PSVideoAspectMode) -> String {
        switch mode {
        case .fit: return psLocalizedString("video.aspect.fit")
        case .fill: return psLocalizedString("video.aspect.fill")
        case .stretch: return psLocalizedString("video.aspect.stretch")
        case .zoom: return psLocalizedString("video.aspect.zoom")
        }
    }

    private func renderPresetLabel(_ preset: PSMetalRenderPreset) -> String {
        switch preset {
        case .fast: return psLocalizedString("video.render.fast")
        case .balanced: return psLocalizedString("video.render.balanced")
        case .highQuality: return psLocalizedString("video.render.high_quality")
        case .metalFX: return psLocalizedString("video.render.metalfx")
        }
    }
}
