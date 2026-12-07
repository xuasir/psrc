import SwiftUI

struct StreamingSessionView: View {
    @Bindable var streamStore: PSRCStreamStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore

    @State private var loginPinInput = ""
    @State private var consoleKeyboardInput = ""
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        ZStack {
            PSThemeBackground(forceDark: true)

            streamStageViewport

            if streamStore.isStreaming {
                if scenePhase == .active && streamStore.allowsControllerOverlay && streamStore.virtualControlsEnabled { PSVirtualGamepadOverlay(
                    mode: streamStore.touchOverlayMode,
                    opacity: controllerStore.preferences.touchOpacity,
                    scale: controllerStore.preferences.touchScale,
                    hapticsEnabled: controllerStore.preferences.touchButtonHaptics,
                    controllerStore: controllerStore
                ) }

                PSStreamingControlsOverlay(
                    streamStore: streamStore,
                    settingsStore: settingsStore,
                    controllerStore: controllerStore
                )
            }

            topStatusHUD

            stageOverlayIfNeeded
        }
        .statusBarHidden(true)
        .onAppear {
            streamStore.bindVirtualController(controllerStore)
            UIApplication.shared.isIdleTimerDisabled = settingsStore.general.keepScreenAwake
            Task { await streamStore.sceneChanged(active: scenePhase == .active, policy: settingsStore.general.suspendAction) }
        }
        .onDisappear { UIApplication.shared.isIdleTimerDisabled = false; streamStore.unbindVirtualController() }
        .task {
            while !Task.isCancelled {
                streamStore.refreshVirtualInput()
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
        .onChange(of: settingsStore.activeProfile.audioNetwork) { _, settings in
            Task { await streamStore.updateAudioSettings(settings) }
        }
        .onChange(of: scenePhase) { _, phase in
            Task { await streamStore.sceneChanged(active: phase == .active, policy: settingsStore.general.suspendAction) }
        }
        .sheet(isPresented: Binding(get: { streamStore.keyboardText != nil }, set: { shown in
            if !shown { Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: false) } }
        })) {
            NavigationStack {
                PSPageScroll(spacing: 16, includesBottomClearance: false) {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(psLocalizedString("stream.keyboard.text"))
                            .psFont(.caption, weight: .semibold)
                            .foregroundStyle(PSThemePalette.darkTextSecondary)
                        TextField(psLocalizedString("stream.keyboard.text"), text: $consoleKeyboardInput)
                            .psFont(.body)
                            .foregroundStyle(PSThemePalette.darkTextPrimary)
                            .padding(12)
                            .background {
                                RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                    .fill(PSThemePalette.color(hex: PSThemePaletteHex.filterTrackDark))
                                    .overlay {
                                        RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                            .strokeBorder(PSThemePalette.darkBrandAccent.opacity(0.45), lineWidth: 1)
                                    }
                            }
                    }
                    .padding(16)
                    .psSurface(radius: PSLayoutPolicy.cardRadius, prominent: true, forceDark: true)

                    HStack(spacing: 10) {
                        Button(psLocalizedString("common.cancel")) {
                            Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: false) }
                        }
                        .buttonStyle(PSSecondaryButtonStyle(fullWidth: true, forceDark: true))

                        Button(psLocalizedString("common.confirm")) {
                            Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: true) }
                        }
                        .buttonStyle(PSPrimaryButtonStyle(compact: true))
                    }
                }
                .psPageToolbar(
                    title: psLocalizedString("stream.keyboard.title"),
                    showsBack: true,
                    presentation: .modal,
                    onDismiss: { Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: false) } }
                )
                .psThemeCanvas(forceDark: true)
                .onAppear { consoleKeyboardInput = streamStore.keyboardText ?? "" }
            }
            .preferredColorScheme(.dark)
        }
        .confirmationDialog(
            psLocalizedString("stream.disconnect.confirm_title"),
            isPresented: $streamStore.showsDisconnectConfirmation,
            titleVisibility: .visible
        ) {
            Button(psLocalizedString("stream.disconnect.only"), role: .destructive) {
                Task { await streamStore.disconnect(putToSleep: false) }
            }
            Button(psLocalizedString("stream.disconnect.and_sleep")) {
                Task { await streamStore.disconnect(putToSleep: true) }
            }
            Button(psLocalizedString("common.cancel"), role: .cancel) {}
        } message: {
            Text(psLocalizedString("stream.disconnect.confirm_message"))
        }
    }

    // MARK: - 原生串流画面

    private var streamStageViewport: some View {
        ZStack {
            if let runtime = streamStore.runtime {
                PSMetalViewport(renderer: runtime.renderer, headroomChanged: streamStore.updateDisplayHeadroom)
                    .ignoresSafeArea()
            } else if streamStore.allowsControllerOverlay { VStack(spacing: 14) {
            PSBrandEmblem(size: 56)
            Text(displayHostName(streamStore.activeHost?.nickname ?? "PlayStation"))
                .psFont(.pageTitle, weight: .bold)
                .foregroundStyle(PSThemePalette.darkTextPrimary)
            PSPlayStationSymbolRow(symbolSize: 13, spacing: 12, tint: PSThemePalette.darkBrandAccent)
            Text(psLocalizedString("stream.stage.preview_hint"))
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.darkTextSecondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 40)
            } }
            if streamStore.displayProhibited {
                PSThemePalette.darkCanvas.ignoresSafeArea()
                Text(psLocalizedString("stream.display_prohibited")).foregroundStyle(PSThemePalette.darkTextSecondary)
            } else if streamStore.isStreaming && settingsStore.activeProfile.audioNetwork.avMode == .audioOnly {
                Label(psLocalizedString("stream.audio_only"), systemImage: "speaker.wave.2")
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .contentShape(Rectangle())
        .onTapGesture {
            guard streamStore.isStreaming else { return }
            withAnimation(.easeInOut(duration: 0.18)) {
                streamStore.showsControlsOverlay.toggle()
            }
        }
    }

    // MARK: - 顶部精简状态 HUD

    private var topStatusHUD: some View {
        VStack {
            HStack(spacing: 10) {
                // 左上角轻量化串流菜单呼出按钮（仅串流中显示，避免非播态死按钮）
                if streamStore.isStreaming && !streamStore.showsControlsOverlay {
                    Button {
                        withAnimation(.easeInOut(duration: 0.18)) {
                            streamStore.showsControlsOverlay = true
                        }
                    } label: {
                        Image(systemName: "line.3.horizontal")
                            .font(.system(size: 16, weight: .semibold))
                            .foregroundStyle(PSThemePalette.darkTextPrimary)
                            .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                            .psSurface(radius: PSLayoutPolicy.rowRadius, prominent: true, forceDark: true)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(psLocalizedString("stream.rail.operations"))
                }
                Spacer()

                if streamStore.networkWarning {
                    Label(psLocalizedString("stream.network_warning"), systemImage: "wifi.exclamationmark")
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.darkWarning)
                }
                if settingsStore.activeProfile.audioNetwork.showStatsOverlayByDefault,
                   let host = streamStore.activeHost {
                    let t = streamStore.telemetry
                    HStack(spacing: 8) {
                        Circle()
                            .fill(streamStore.isStreaming ? PSThemePalette.darkSuccess : PSThemePalette.darkWarning)
                            .frame(width: 6, height: 6)
                        Text("\(host.model.badgeText) · \(t.resolutionLabel) \(Int(t.fps.rounded()))fps · \(t.codecLabel)")
                            .psFont(.caption, weight: .medium, monospacedDigits: true)
                            .foregroundStyle(PSThemePalette.darkTextPrimary)
                            .lineLimit(1)
                        Text(String(format: "%.0fms", t.rttMs))
                            .psFont(.caption, weight: .semibold, monospacedDigits: true)
                            .foregroundStyle(PSThemePalette.darkBrandAccent)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .psSurface(radius: PSLayoutPolicy.cardRadius, prominent: true, forceDark: true)
                }

                Spacer()
            }
            .padding(.horizontal, 16)
            .padding(.top, 10)

            Spacer()
        }
    }

    // MARK: - 唤醒 / 连接中 / 主机 4 位登录 PIN / 中断覆盖层

    @ViewBuilder
    private var stageOverlayIfNeeded: some View {
        switch streamStore.state {
        case .waking(let hostName):
            stageProgressCard(
                eyebrow: psLocalizedString("stream.phase.waking_eyebrow"),
                title: psLocalizedFormat("stream.phase.waking_format", displayHostName(hostName))
            )
        case .connecting(let hostName):
            stageProgressCard(
                eyebrow: psLocalizedString("stream.phase.connecting_eyebrow"),
                title: psLocalizedFormat("stream.phase.connecting_format", displayHostName(hostName))
            )
        case .loginPinRequired(let hostName):
            loginPinModal(hostName: displayHostName(hostName))
        case .interrupted(let reason):
            VStack(spacing: 14) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: 28))
                    .foregroundStyle(PSThemePalette.darkDanger)
                Text(reason)
                    .psFont(.headline, weight: .bold)
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
                    .multilineTextAlignment(.center)
                if streamStore.activeHost != nil {
                    Button(psLocalizedString("common.retry")) { Task { await streamStore.retrySession() } }
                        .buttonStyle(PSPrimaryButtonStyle(fullWidth: false, compact: true))
                }
                Button {
                    Task { await streamStore.disconnect(putToSleep: false) }
                } label: {
                    Text(psLocalizedString("common.close"))
                }
                .buttonStyle(PSSecondaryButtonStyle(forceDark: true))
            }
            .padding(22)
            .frame(maxWidth: 340)
            .psSurface(radius: PSLayoutPolicy.heroRadius, prominent: true, forceDark: true)
        case .idle, .streaming, .disconnected:
            EmptyView()
        }
    }
    private func displayHostName(_ raw: String) -> String {
        let model = streamStore.activeHost?.model ?? .ps5
        return PSRCHostStore.maskedName(raw, model: model, enabled: settingsStore.general.streamerMode)
    }
    private func stageProgressCard(eyebrow: String, title: String) -> some View {
        VStack(spacing: 14) {
            PSEyebrow(text: eyebrow, tint: PSThemePalette.darkBrandAccent)
            ProgressView()
                .tint(PSThemePalette.darkBrandAccent)
                .scaleEffect(1.15)
            Text(title)
                .psFont(.headline, weight: .semibold)
                .foregroundStyle(PSThemePalette.darkTextPrimary)
                .multilineTextAlignment(.center)

            Button {
                Task { await streamStore.disconnect(putToSleep: false) }
            } label: {
                Text(psLocalizedString("common.cancel"))
            }
            .buttonStyle(PSSecondaryButtonStyle(forceDark: true))
        }
        .padding(22)
        .frame(maxWidth: 340)
        .psSurface(radius: PSLayoutPolicy.heroRadius, prominent: true, forceDark: true)
    }

    private func loginPinModal(hostName: String) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            PSEyebrow(text: psLocalizedString("stream.pin.eyebrow"), tint: PSThemePalette.darkBrandAccent)
            Text(psLocalizedFormat("stream.pin.title_format", hostName))
                .psFont(.sectionTitle, weight: .bold)
                .foregroundStyle(PSThemePalette.darkTextPrimary)

            SecureField("0000", text: $loginPinInput)
                .keyboardType(.numberPad)
                .psFont(.headline, weight: .bold, monospacedDigits: true)
                .foregroundStyle(PSThemePalette.darkTextPrimary)
                .padding(12)
                .background {
                    RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                        .fill(PSThemePalette.color(hex: PSThemePaletteHex.filterTrackDark))
                        .overlay {
                            RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                .strokeBorder(PSThemePalette.darkBrandAccent.opacity(0.45), lineWidth: 1)
                        }
                }

            if let errorKey = streamStore.loginPinErrorKey {
                Text(psLocalizedString(errorKey))
                    .psFont(.caption, weight: .semibold)
                    .foregroundStyle(PSThemePalette.darkDanger)
            }

            HStack(spacing: 10) {
                Button {
                    Task { await streamStore.disconnect(putToSleep: false) }
                } label: {
                    Text(psLocalizedString("common.cancel"))
                }
                .buttonStyle(PSSecondaryButtonStyle(fullWidth: true, forceDark: true))

                Button {
                    Task {
                        let ok = await streamStore.submitLoginPin(loginPinInput)
                        if ok { loginPinInput = "" }
                    }
                } label: {
                    Text(psLocalizedString("common.confirm"))
                }
                .buttonStyle(PSPrimaryButtonStyle(compact: true))
            }
        }
        .padding(20)
        .frame(maxWidth: 360)
        .psSurface(radius: PSLayoutPolicy.heroRadius, prominent: true, forceDark: true)
    }
}
