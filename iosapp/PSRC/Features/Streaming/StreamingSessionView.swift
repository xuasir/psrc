import SwiftUI

struct StreamingSessionView: View {
    @Bindable var streamStore: PSRCStreamStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore

    @State private var loginPinInput = ""
    @State private var consoleKeyboardInput = ""
    @FocusState private var consoleKeyboardFocused: Bool
    @Environment(\.scenePhase) private var scenePhase

    var body: some View {
        stageWithLifecycle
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

    private var stageWithLifecycle: some View {
        stageRoot
            .statusBarHidden(true)
            .preferredColorScheme(.dark)
            .onAppear(perform: handleAppear)
            .onDisappear(perform: handleDisappear)
            .task {
                while !Task.isCancelled {
                    streamStore.refreshVirtualInput()
                    try? await Task.sleep(for: .milliseconds(100))
                }
            }
            .onChange(of: settingsStore.general.keepScreenAwake) { _, awake in
                UIApplication.shared.isIdleTimerDisabled = awake
            }
            .onChange(of: settingsStore.activeProfile.audioNetwork) { _, settings in
                Task { await streamStore.updateAudioSettings(settings) }
            }
            .onChange(of: scenePhase) { _, phase in
                syncScenePhase(phase)
            }
    }

    private func handleAppear() {
        streamStore.bindVirtualController(controllerStore)
        UIApplication.shared.isIdleTimerDisabled = settingsStore.general.keepScreenAwake
        syncScenePhase(scenePhase)
    }

    private func handleDisappear() {
        UIApplication.shared.isIdleTimerDisabled = false
        streamStore.unbindVirtualController()
    }

    private func syncScenePhase(_ phase: ScenePhase) {
        let active = phase == .active
        let inBackground = phase == .background
        let policy = settingsStore.general.suspendAction
        Task {
            await streamStore.sceneChanged(active: active, inBackground: inBackground, policy: policy)
        }
    }
    private var stageRoot: some View {
        ZStack {
            PSThemeBackground(forceDark: true)

            streamStageViewport

            if streamStore.isStreaming {
                if scenePhase == .active && streamStore.allowsControllerOverlay && streamStore.virtualControlsEnabled {
                    PSVirtualGamepadOverlay(
                        mode: streamStore.touchOverlayMode,
                        opacity: controllerStore.preferences.touchOpacity,
                        scale: controllerStore.preferences.touchScale,
                        hapticsEnabled: controllerStore.preferences.touchButtonHaptics,
                        controllerStore: controllerStore
                    )
                }

                PSStreamingControlsOverlay(
                    streamStore: streamStore,
                    settingsStore: settingsStore,
                    controllerStore: controllerStore
                )
                .opacity(streamStore.keyboardText == nil ? 1 : 0)
                .allowsHitTesting(streamStore.keyboardText == nil)
                .accessibilityHidden(streamStore.keyboardText != nil)
                .zIndex(1)
            }

            if streamStore.isStreaming, settingsStore.activeProfile.audioNetwork.showStatsOverlayByDefault || streamStore.metricContent().lossWarning {
                TimelineView(.periodic(from: .now, by: 1)) { _ in
                    topStatusHUD(streamStore.metricContent())
                }.allowsHitTesting(false)
            }

            stageOverlayIfNeeded

            if streamStore.keyboardText != nil {
                consoleKeyboardOverlay.zIndex(2)
            }
        }
    }


    // MARK: - 原生串流画面

    private var streamStageViewport: some View {
        ZStack {
            if let runtime = streamStore.runtime {
                PSMetalViewport(renderer: runtime.renderer, headroomChanged: streamStore.updateDisplayHeadroom)
                    .ignoresSafeArea()
            } else if streamStore.isStreaming && streamStore.virtualControlsEnabled && streamStore.allowsControllerOverlay {
                VStack(spacing: 14) {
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
                }
            }
            if streamStore.displayProhibited {
                PSThemePalette.darkCanvas.ignoresSafeArea()
                Text(psLocalizedString("stream.display_prohibited")).foregroundStyle(PSThemePalette.darkTextSecondary)
            } else if streamStore.isStreaming && streamStore.activeAVMode == .audioOnly {
                Label(psLocalizedString("stream.audio_only"), systemImage: "speaker.wave.2")
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: - 顶部精简状态 HUD

    private func topStatusHUD(_ metrics: PSStreamMetricContent) -> some View {
        VStack {
            HStack(spacing: 10) {
                Spacer()

                if metrics.lossWarning {
                    Label(psLocalizedString("stream.network_warning"), systemImage: "wifi.exclamationmark")
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.darkWarning)
                }
                if settingsStore.activeProfile.audioNetwork.showStatsOverlayByDefault, streamStore.activeHost != nil {
                    HStack(spacing: 8) {
                        Circle()
                            .fill(streamStore.isStreaming ? PSThemePalette.darkSuccess : PSThemePalette.darkWarning)
                            .frame(width: 6, height: 6)
                        ViewThatFits(in: .horizontal) {
                            Text(verbatim: metrics.hudFull).fixedSize()
                            Text(verbatim: metrics.hudStandard).fixedSize()
                            Text(verbatim: metrics.hudCompact).multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true)
                        }
                        .psFont(.caption, weight: .medium, monospacedDigits: true)
                        .foregroundStyle(PSThemePalette.darkTextPrimary)
                        Text(verbatim: metrics.hudLoss)
                            .psFont(.caption, weight: .semibold, monospacedDigits: true)
                            .foregroundStyle(PSThemePalette.darkBrandAccent)
                            .fixedSize(horizontal: true, vertical: false)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 7)
                    .shadow(color: PSThemePalette.darkCanvas.opacity(0.95), radius: 2, y: 1)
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
            stageProgress(
                title: psLocalizedFormat("stream.phase.waking_format", displayHostName(hostName))
            )
        case .connecting(let hostName):
            stageProgress(
                title: psLocalizedFormat("stream.phase.connecting_format", displayHostName(hostName))
            )
        case .loginPinRequired(let hostName):
            loginPinModal(hostName: displayHostName(hostName))
        case .interrupted(let reason):
            stageContent {
                Image(systemName: "exclamationmark.triangle")
                    .font(.system(size: 32, weight: .light))
                    .foregroundStyle(PSThemePalette.darkDanger)
                Text(reason).psFont(.headline, weight: .semibold)
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
                    .multilineTextAlignment(.center)
                if streamStore.activeHost != nil {
                    Button(psLocalizedString("common.retry")) { Task { await streamStore.retrySession() } }
                        .buttonStyle(PSStreamingTextButtonStyle(prominent: true))
                }
                PSTraceControls(surface: .failure, attempt: streamStore.traceAttemptID)
                Button(psLocalizedString("common.close")) {
                    Task { await streamStore.disconnect(putToSleep: false) }
                }.buttonStyle(PSStreamingTextButtonStyle())
            }
        case .idle, .streaming, .disconnected:
            EmptyView()
        }
    }
    private func displayHostName(_ raw: String) -> String {
        let model = streamStore.activeHost?.model ?? .ps5
        return PSRCHostStore.maskedName(raw, model: model, enabled: settingsStore.general.streamerMode)
    }
    private var startupDetailKey: String {
        if case .waking = streamStore.state { return "stream.startup.waking" }
        return streamStore.startupDetailKey
    }
    private func stageProgress(title: String) -> some View {
        stageContent {
            ProgressView().controlSize(.large).tint(PSThemePalette.darkTextPrimary)
                .padding(.bottom, 8)
            Text(title).psFont(.headline, weight: .semibold)
                .foregroundStyle(PSThemePalette.darkTextPrimary)
                .multilineTextAlignment(.center)
            Text(psLocalizedString(startupDetailKey)).psFont(.subheadline)
                .foregroundStyle(PSThemePalette.darkTextSecondary)
                .multilineTextAlignment(.center)
            TimelineView(.periodic(from: .now, by: 1)) { _ in
                Text(psLocalizedFormat("stream.startup.waiting_format", streamStore.connectionWaitSeconds))
                    .psFont(.caption, monospacedDigits: true)
                    .foregroundStyle(PSThemePalette.darkTextSecondary)
                    .accessibilityIdentifier("streaming.waiting-elapsed")
            }
            Button(psLocalizedString("common.cancel")) {
                Task { await streamStore.disconnect(putToSleep: false) }
            }.buttonStyle(PSStreamingTextButtonStyle())
                .padding(.top, 8)
                .accessibilityIdentifier("streaming.cancel-connection")
        }.accessibilityIdentifier("stream-startup-progress")
    }

    // 单一加载/恢复内容直接居中叠在画面上，辅助字号通过滚动保留操作。
    private func stageContent<Content: View>(@ViewBuilder content: @escaping () -> Content) -> some View {
        GeometryReader { geometry in
            ScrollView {
                VStack(spacing: 16, content: content)
                    .frame(maxWidth: 360)
                    .padding(.horizontal, 28).padding(.vertical, 24)
                    .frame(maxWidth: .infinity, minHeight: geometry.size.height)
            }.scrollBounceBehavior(.basedOnSize)
        }
    }

    private func loginPinModal(hostName: String) -> some View {
        ZStack {
            PSStreamingOverlayBackdrop(emphasized: true)
            PSStreamingOverlayPage(title: psLocalizedString("stream.pin.eyebrow"), maximumWidth: 360, maximumHeight: 340,
                                   onClose: { Task { await streamStore.disconnect(putToSleep: false) } }) {
                VStack(alignment: .leading, spacing: 18) {
                    Text(psLocalizedFormat("stream.pin.title_format", hostName))
                        .psFont(.headline, weight: .semibold).foregroundStyle(PSThemePalette.darkTextPrimary)
                    SecureField("0000", text: $loginPinInput)
                        .keyboardType(.numberPad)
                        .psFont(.sectionTitle, weight: .semibold, monospacedDigits: true)
                        .foregroundStyle(PSThemePalette.darkTextPrimary)
                        .padding(.vertical, 12)
                        .overlay(alignment: .bottom) { Rectangle().fill(PSThemePalette.darkBrandAccent.opacity(0.5)).frame(height: 1) }
                        .accessibilityLabel(psLocalizedString("stream.pin.eyebrow"))
                    if let errorKey = streamStore.loginPinErrorKey {
                        Text(psLocalizedString(errorKey)).psFont(.caption, weight: .semibold)
                            .foregroundStyle(PSThemePalette.darkDanger)
                    }
                    HStack {
                        Button(psLocalizedString("common.cancel")) {
                            Task { await streamStore.disconnect(putToSleep: false) }
                        }.buttonStyle(PSStreamingTextButtonStyle())
                        Spacer()
                        Button(psLocalizedString("common.confirm")) {
                            Task {
                                let ok = await streamStore.submitLoginPin(loginPinInput)
                                if ok { loginPinInput = "" }
                            }
                        }.buttonStyle(PSStreamingTextButtonStyle(prominent: true))
                    }
                }
            }.accessibilityIdentifier("stream-login-pin")
        }
    }

    private var consoleKeyboardOverlay: some View {
        ZStack {
            PSStreamingOverlayBackdrop(emphasized: true)
            PSStreamingOverlayPage(title: psLocalizedString("stream.keyboard.title"), maximumHeight: 360,
                                   onClose: { Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: false) } }) {
                VStack(alignment: .leading, spacing: 18) {
                    TextField(psLocalizedString("stream.keyboard.text"), text: $consoleKeyboardInput, axis: .vertical)
                        .lineLimit(1...5).focused($consoleKeyboardFocused)
                        .psFont(.body).foregroundStyle(PSThemePalette.darkTextPrimary)
                        .padding(.vertical, 12)
                        .overlay(alignment: .bottom) { Rectangle().fill(PSThemePalette.darkBrandAccent.opacity(0.5)).frame(height: 1) }
                        .accessibilityIdentifier("stream-keyboard-input")
                    HStack {
                        Button(psLocalizedString("common.cancel")) {
                            Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: false) }
                        }.buttonStyle(PSStreamingTextButtonStyle())
                        Spacer()
                        Button(psLocalizedString("common.confirm")) {
                            Task { await streamStore.submitKeyboard(consoleKeyboardInput, accept: true) }
                        }.buttonStyle(PSStreamingTextButtonStyle(prominent: true))
                    }
                }
            }.accessibilityIdentifier("stream-keyboard-panel")
        }
        .onAppear { consoleKeyboardInput = streamStore.keyboardText ?? ""; consoleKeyboardFocused = true }
        .onDisappear { consoleKeyboardFocused = false }
    }
}
