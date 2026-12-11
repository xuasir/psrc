import Foundation
import Observation
import OSLog

@MainActor
@Observable
final class PSRCStreamStore {
    private static let logger = Logger(subsystem: "com.xuasir.psrcc", category: "Streaming")
    private let bridge: any PSRCRustBridge
    var isPresentingSession = false
    var activeHost: PSConsoleHost?
    var state: PSStreamLifecycleState = .idle {
        didSet {
            switch state {
            case .waking, .connecting:
                if connectionWaitStartedAt == nil { connectionWaitStartedAt = now() }
            default: connectionWaitStartedAt = nil
            }
            updateControllerGate()
        }
    }
    var telemetry = PSStreamTelemetry()
    @ObservationIgnored private var metricSampler = PSStreamMetricSampler()
    private var metricMilestones = PSStreamMetricMilestones()
    var isMicMuted = true
    private(set) var isAudioMuted = false
    private var connectionWaitStartedAt: ContinuousClock.Instant?
    private(set) var startupDetailKey = "stream.startup.connecting"
    var connectionWaitSeconds: Int {
        guard let start = connectionWaitStartedAt else { return 0 }
        return max(0, Int((now() - start).components.seconds))
    }
    var aspectMode: PSVideoAspectMode = .fit { didSet { updateRenderer() } }
    var renderPreset: PSMetalRenderPreset = .balanced { didSet { updateRenderer() } }
    var deband: PSVideoDebandMode = .off { didSet { updateRenderer() } }
    var frameGenerationEnabled = false { didSet { updateRenderer() } }
    var frameGenerationPacing: PSFrameGenerationPacing = .balanced { didSet { updateRenderer() } }
    var frameGenerationResolution: PSFrameGenerationResolution = .p720 { didSet { updateRenderer() } }
    var touchOverlayMode: PSTouchOverlayMode = .hidden { didSet { virtualController?.resetVirtualInput(); updateControllerGate() } }
    var controlsSurface: PSStreamingControlsSurface = .controlCenter { didSet { updateControllerGate() } }
    var showsControlsOverlay: Bool {
        get { controlsSurface == .controlCenter }
        set { setControlsSurface(.controlCenter, presented: newValue) }
    }
    var showsDiagnosticsRail: Bool {
        get { controlsSurface == .diagnostics }
        set { setControlsSurface(.diagnostics, presented: newValue) }
    }
    var showsPicturePanel: Bool {
        get { controlsSurface == .picture }
        set { setControlsSurface(.picture, presented: newValue) }
    }
    private func setControlsSurface(_ surface: PSStreamingControlsSurface, presented: Bool) {
        if presented { controlsSurface = surface }
        else if controlsSurface == surface { controlsSurface = .hidden }
    }
    var showsDisconnectConfirmation = false { didSet { updateControllerGate() } }
    var loginPinErrorKey: String?
    var logs: [PSSessionLogEntry] = []
    var runtime: PSNativeStreamRuntime?
    var displayProhibited = false
    var keyboardText: String? { didSet { updateControllerGate() } }
    var microphoneRequestPending = false
    private var microphoneToggleRevision: UInt64 = 0
    var microphoneErrorKey: String?
    @ObservationIgnored private var startingTask: Task<Void, Never>?
    @ObservationIgnored private var cleanupTask: Task<Void, Never>?
    @ObservationIgnored private var sessionEpoch = UUID()
    @ObservationIgnored private var trace = PSStreamTrace()
    private(set) var traceAttemptID: String?
    @ObservationIgnored private var nativeGeneration: UInt64 = 1
    @ObservationIgnored private var presentedGeneration: UInt64?
    @ObservationIgnored private var audioPlayedFrames: UInt64 = 0
    @ObservationIgnored private var selectedVideo = PSVideoTargetConfig.defaults(for: .ps5)
    private(set) var activeVideoTarget: PSStreamTargetProfile = .ps5
    @ObservationIgnored private var audioSettings = PSAudioNetworkSettings()
    @ObservationIgnored private var headroom: Float = 1
    @ObservationIgnored private var accountStore: PSNAccountStore?
    @ObservationIgnored private var lastPINRequest: Bool?
    @ObservationIgnored private var sentSavedPIN = false
    @ObservationIgnored private var mediaMayStart = false
    @ObservationIgnored private var sceneIsActive = true
    @ObservationIgnored private var suspendedInBackground = false
    @ObservationIgnored private var terminalNativeFailure = false
    @ObservationIgnored private var mediaStartupAt: ContinuousClock.Instant?
    @ObservationIgnored private var lastNativePhase: String?
    @ObservationIgnored private var mediaDiagnosticTimes: [String: ContinuousClock.Instant] = [:]
    @ObservationIgnored private var lastVideoProgress: ContinuousClock.Instant?
    @ObservationIgnored private var lastPresentedFrames: UInt64 = 0
    @ObservationIgnored private var selectedConnectionRoute: PSStreamConnectionRoute = .automatic
    @ObservationIgnored private let now: @MainActor () -> ContinuousClock.Instant
    @ObservationIgnored private var controllerInputSuspended = false
    @ObservationIgnored private var controllerGameplayActive = false
    @ObservationIgnored private var controllerDiagnosticAt = Date.distantPast
    @ObservationIgnored private var controllerAccepted = 0
    @ObservationIgnored private var touchAccepted = 0
    @ObservationIgnored private var touchRejected = 0
    @ObservationIgnored private var controllerRejected = 0
    @ObservationIgnored private var controllerFeedbackPackets = 0
    @ObservationIgnored private var controllerHapticPackets = 0
    @ObservationIgnored private var controllerGyroPeak: Float = 0
    @ObservationIgnored private weak var virtualController: PSRCControllerStore?

    init(bridge: any PSRCRustBridge = PSRCNativeRustBridge(), now: @escaping @MainActor () -> ContinuousClock.Instant = { ContinuousClock().now }) {
        self.bridge = bridge; self.now = now
    }
    var isStreaming: Bool { if case .streaming = state { return true }; return false }
    var activeAVMode: PSAudioVideoMode { audioSettings.avMode }
    func metricContent(at ns: UInt64 = psrc_mobile_clock_ns()) -> PSStreamMetricContent {
        return PSStreamMetricContent(sample: telemetry, milestones: metricMilestones, now: ns,
                                     host: activeHost?.model.badgeText, target: currentVideo, audioSettings: audioSettings,
                                     displayProhibited: displayProhibited)
    }
    var allowsControllerOverlay: Bool { bridge.supportsStreaming }
    var virtualControlsEnabled: Bool {
        isStreaming && sceneIsActive && controlsSurface == .hidden && !showsDisconnectConfirmation && keyboardText == nil
    }
    func bindVirtualController(_ controller: PSRCControllerStore) {
        controllerInputSuspended = false; virtualController = controller; controller.stopInputPolling(); controller.resetVirtualInput()
        controllerGameplayActive = false
        controller.onRawInput = { [weak self] snapshot, source, deviceGeneration in self?.sendControllerInput(snapshot, source: source, deviceGeneration: deviceGeneration) }
        controller.onConfigurationChanged = { [weak self] in self?.configureController() }
        controller.onDiagnostic = { [weak self] message in self?.appendLog(.warning, subsystem: "app-input", message: message) }
        controller.onMotionReset = { [weak self] in
            guard let self, let runtime = self.runtime else {return}
            let result = psrc_mobile_controller_motion_reset(runtime.handle.session, self.nativeGeneration)
            self.appendLog(result == 1 ? .info : .warning, subsystem: "app-input", message: "controller_motion_reset result=\(result)")
        }
        controller.onMicrophoneToggle = { [weak self] in
            guard let self, self.isStreaming, self.sceneIsActive, !self.controllerInputSuspended else {return}
            Task { @MainActor [weak self] in await self?.toggleMicrophone() }
        }
        configureController(); updateControllerGate(); controller.refreshRawInput()
    }
    func unbindVirtualController() {
        virtualController?.resetVirtualInput(); virtualController?.stopFeedback()
        controllerInputSuspended = true; virtualController?.refreshRawInput()
        controllerGameplayActive = false; virtualController?.setGameplayActive(false)
        virtualController?.onRawInput = nil; virtualController?.onVirtualInput = nil; virtualController?.onConfigurationChanged = nil
        virtualController?.onDiagnostic = nil; virtualController?.onMotionReset = nil; virtualController?.onMicrophoneToggle = nil; virtualController = nil
    }
    private func configureController() {
        guard let runtime, let config = virtualController?.nativeConfiguration,
              let data = try? JSONSerialization.data(withJSONObject: config), let text = String(data: data, encoding: .utf8) else {return}
        let result = text.withCString {psrc_mobile_controller_config(runtime.handle.session, nativeGeneration, $0)}
        appendLog(result == 1 ? .info : .warning, subsystem: "app-input", message: "\(virtualController?.capabilitySummary ?? "controller_capabilities selected=none") configResult=\(result)")
    }
    func refreshVirtualInput() { virtualController?.refreshRawInput() }
    private func updateControllerGate() {
        let enabled = virtualControlsEnabled && !controllerInputSuspended
        // 状态快照会重复发布；只在归属变化时释放反馈与输入。
        guard enabled != controllerGameplayActive else { return }
        controllerGameplayActive = enabled
        virtualController?.setGameplayActive(enabled)
        if !enabled {virtualController?.stopFeedback(); virtualController?.resetVirtualInput()}
        virtualController?.refreshRawInput()
    }
    private func sendControllerInput(_ snapshot: PSControllerInputSnapshot, source: UInt8, deviceGeneration: UInt64) {
        guard let runtime else {return}
        var input = snapshot.nativeRawInput(source: source, deviceGeneration: deviceGeneration, enabled: virtualControlsEnabled && !controllerInputSuspended)
        let result = psrc_mobile_controller_input(runtime.handle.session, nativeGeneration, &input)
        if source == 1 {
            if result > 0 {controllerAccepted += 1} else if result < 0 {controllerRejected += 1}
            controllerGyroPeak = max(controllerGyroPeak, snapshot.gyro.map {abs($0)}.max() ?? 0)
        } else {
            if result > 0 { touchAccepted += 1 } else if result < 0 { touchRejected += 1 }
        }
        if Date().timeIntervalSince(controllerDiagnosticAt) >= 5 {
            controllerDiagnosticAt = Date()
            trace.event("inputQueueSnapshot", .input, [
                "physicalAccepted": .count(controllerAccepted), "physicalRejected": .count(controllerRejected),
                "touchAccepted": .count(touchAccepted), "touchRejected": .count(touchRejected), "enabled": .bool(controllerGameplayActive),
                "gyroPeak": .measurement(Double(controllerGyroPeak)), "feedback": .count(controllerFeedbackPackets),
                "haptics": .count(controllerHapticPackets)
            ], category: .snapshot)
            if controllerAccepted > 0 || controllerRejected > 0 {
                appendLog(.info, subsystem: "app-input", message: "controller_runtime generation=\(nativeGeneration) enabled=\(controllerGameplayActive) accepted=\(controllerAccepted) rejected=\(controllerRejected) gyroPeak=\(controllerGyroPeak) feedback=\(controllerFeedbackPackets) haptics=\(controllerHapticPackets)")
            }
            controllerGyroPeak = 0
        }
        if result == 2, controlsSurface == .hidden { controlsSurface = .controlCenter }
    }

    func startSession(for savedHost: PSConsoleHost, videoConfig: PSVideoTargetConfig, audioConfig: PSAudioNetworkSettings, preferredTouchMode: PSTouchOverlayMode, accountStore: PSNAccountStore? = nil, connectionRoute: PSStreamConnectionRoute = .automatic, videoTarget: PSStreamTargetProfile? = nil) async {
        var host = savedHost
        let psnAvailable = accountStore?.hasIdentity ?? false
        let useRemote = connectionRoute.usesPSN(for: host, psnAvailable: psnAvailable)
        if !useRemote {
            if connectionRoute == .automatic, let address = host.resolvedDirectAddress(preferLAN: host.hasFreshLAN) {
                host.ipAddress = address
            } else if connectionRoute == .direct, host.ipAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                      let address = host.preferredDirectAddress {
                host.ipAddress = address
            }
        }
        let epoch = UUID()
        let resolvedTarget = videoTarget ?? host.videoTarget(
            for: connectionRoute,
            directAddress: useRemote ? nil : host.ipAddress,
            psnAvailable: psnAvailable
        )
        let effectiveVideo = bridge.usesNativeStreaming ? PSNativeSessionConfiguration.effectiveVideo(videoConfig, host: host) : videoConfig
        guard bridge.supportsStreaming, !bridge.usesNativeStreaming || host.isRegistered && host.credentialReference != nil else {
            if runtime == nil && startingTask == nil && cleanupTask == nil {
                trace.begin(epoch, route: useRemote ? "psn" : "direct", host: host, video: effectiveVideo, audio: audioConfig)
                traceAttemptID = epoch.uuidString
                trace.end(failed: true, reason: "credentials")
            } else {
                PSTrace.record("ios-streaming", "connectionRequestFailed", .lifecycle, ["reason": "credentials"], operation: epoch.uuidString)
            }
            state = .interrupted(reason: psLocalizedString("stream.error.credentials")); return
        }
        if runtime != nil || startingTask != nil || cleanupTask != nil { await disconnect(putToSleep: false) }
        sessionEpoch = epoch
        trace.begin(epoch, route: useRemote ? "psn" : "direct", host: host, video: effectiveVideo, audio: audioConfig)
        traceAttemptID = epoch.uuidString
        touchAccepted = 0; touchRejected = 0
        controllerAccepted = 0; controllerRejected = 0; controllerFeedbackPackets = 0; controllerHapticPackets = 0
        controllerGyroPeak = 0; controllerDiagnosticAt = .distantPast
        self.accountStore = accountStore; activeHost = host
        connectionWaitStartedAt = nil; startupDetailKey = "stream.startup.connecting"; isAudioMuted = false
        selectedConnectionRoute = connectionRoute; terminalNativeFailure = false; mediaStartupAt = nil; lastNativePhase = nil
        suspendedInBackground = false
        activeVideoTarget = resolvedTarget
        selectedVideo = effectiveVideo
        frameGenerationEnabled = effectiveVideo.frameGenerationEnabled
        frameGenerationPacing = effectiveVideo.frameGenerationPacing
        frameGenerationResolution = effectiveVideo.frameGenerationResolution
        audioSettings = audioConfig; aspectMode = selectedVideo.aspectMode; renderPreset = selectedVideo.renderPreset; deband = selectedVideo.deband
        touchOverlayMode = preferredTouchMode
        isMicMuted = true; microphoneErrorKey = nil; controlsSurface = .hidden
        showsDisconnectConfirmation = false; loginPinErrorKey = nil; displayProhibited = false
        keyboardText = nil; presentedGeneration = nil; audioPlayedFrames = 0; sentSavedPIN = false; lastPINRequest = nil; mediaMayStart = false
        metricMilestones = .init(startedAtNs: psrc_mobile_clock_ns())
        metricSampler = .init(); telemetry = .init()
        isPresentingSession = true; state = .connecting(hostName: host.nickname)
        appendLog(.info, subsystem: "app-session", message: "开始连接 \(host.model.isPS5Family ? "PS5" : "PS4")")
        appendLog(.info, subsystem: "app-session", message: "selectedRoute=\(connectionRoute) route=\(useRemote ? "psn" : "direct")")
        let task = Task { [weak self] in
            guard let self else { return }
            var opened: PSNativeSessionHandle?
            do {
                if host.powerState == .standby && !useRemote && !self.bridge.usesNativeStreaming {
                    self.state = .waking(hostName: host.nickname)
                    _ = try await self.bridge.sendWakePacket(host: host)
                    let deadline = Date().addingTimeInterval(20)
                    var ready = !self.bridge.usesNativeStreaming
                    while !ready && Date() < deadline {
                        try Task.checkCancellation()
                        ready = try await self.bridge.probeHostReady(host: host)
                        if !ready { try await Task.sleep(for: .milliseconds(400)) }
                    }
                    guard ready else { throw PSRCBridgeError.networkTimeout }
                }
                try Task.checkCancellation()
                guard self.sessionEpoch == epoch else { return }
                self.state = .connecting(hostName: host.nickname)
                if self.bridge.usesNativeStreaming {
                    let authorization: PSRemotePairingAuthorization?
                    if useRemote {
                        guard let accountStore else { throw PSRCBridgeError.psnAuthenticationRequired }
                        authorization = try await PSTrace.$attemptID.withValue(epoch.uuidString) { try await accountStore.remotePairingAuthorization() }
                    } else { authorization = nil }
                    let handle = try await PSTrace.$attemptID.withValue(epoch.uuidString) {
                        try await self.bridge.prepareNativeSession(host: host, video: self.selectedVideo, audio: audioConfig, remote: authorization)
                    }
                    self.trace.setGeneration(handle.generation)
                    opened = handle
                    try Task.checkCancellation()
                    guard self.sessionEpoch == epoch else { throw CancellationError() }
                    let runtime = try PSNativeStreamRuntime(handle: handle, video: self.currentVideo, audioSettings: audioConfig) { [weak self] event in
                        guard let self, self.sessionEpoch == epoch else { return }
                        await self.consume(event)
                    }
                    self.runtime = runtime; self.nativeGeneration = handle.generation; self.configureController(); self.virtualController?.refreshRawInput()
                    runtime.start(); opened = nil
                    if self.suspendedInBackground { await runtime.sceneChanged(active: false) }
                } else {
                    self.telemetry = try await self.bridge.openSession(host: host, video: videoConfig)
                    try Task.checkCancellation()
                    self.isMicMuted = !audioConfig.startMicUnmuted
                    self.state = host.loginPin?.isEmpty == false ? .loginPinRequired(hostName: host.nickname) : .streaming(hostName: host.nickname)
                }
            } catch {
                if let opened { await Task.detached { try? await opened.close(putToSleep: false) }.value }
                guard self.sessionEpoch == epoch, !Task.isCancelled else { return }
                self.state = .interrupted(reason: psLocalizedString((error as? PSRCBridgeError) == .psnAuthenticationRequired ? "stream.error.authorization" : "stream.error.connect_failed"))
                self.trace.end(failed: true, reason: PSTrace.failureCode(error))
                self.appendLog(.error, subsystem: "app-session", message: "连接失败：\(error)")
            }
        }
        startingTask = task; await task.value
        if sessionEpoch == epoch { startingTask = nil }
    }

    func consume(_ event: PSNativeStreamEvent) async {
        guard let host = activeHost, !terminalNativeFailure else { return }
        switch event {
        case .generation(let generation):
            trace.setGeneration(generation)
            metricMilestones = .init(startedAtNs: psrc_mobile_clock_ns(), generation: generation,
                                     recoveryReason: metricMilestones.recoveryReason)
            metricSampler = .init(); telemetry = .init()
            connectionWaitStartedAt = nil; startupDetailKey = "stream.startup.connecting"; controlsSurface = .hidden
            nativeGeneration = generation; presentedGeneration = nil; mediaMayStart = false; virtualController?.stopFeedback(); configureController(); virtualController?.refreshRawInput()
            mediaStartupAt = nil; lastNativePhase = nil; mediaDiagnosticTimes.removeAll()
            lastVideoProgress = nil; lastPresentedFrames = 0
            appendLog(.info, subsystem: "app-session", message: "generation=\(generation)")
            state = .connecting(hostName: host.nickname); loginPinErrorKey = nil; lastPINRequest = nil
        case .firstVideo(let generation):
            guard generation == nativeGeneration else { return }
            if presentedGeneration != generation {
                if metricMilestones.firstPlaybackMs == nil {
                    metricMilestones.firstPlaybackMs = metricMilestones.elapsedMs(at: psrc_mobile_clock_ns())
                }
                trace.event("displayFirstPresent", .presentation, importance: .essential)
                appendLog(.info, subsystem: "psrc-media", message: "first_video_presented generation=\(generation)")
            }
            presentedGeneration = generation
            mediaStartupAt = nil
            if mediaMayStart { state = .streaming(hostName: host.nickname) }
        case .status(let status, let media, let audio):
            trace.setGeneration(nativeGeneration)
            trace.sample(status, media, audio)
            let sampleNs = status.clockNs ?? psrc_mobile_clock_ns()
            if status.snapshot.controlReady, metricMilestones.controlReadyMs == nil {
                metricMilestones.controlReadyMs = metricMilestones.elapsedMs(at: sampleNs)
            }
            if sceneIsActive, let sample = metricSampler.observe(status, media: media, audio: audio, at: sampleNs) {
                telemetry = sample
            }
            switch status.snapshot.phase {
            case "authenticating": startupDetailKey = "stream.startup.authenticating"
            case "streaming": startupDetailKey = audioSettings.avMode == .audioOnly ? "stream.startup.audio" : "stream.startup.video"
            default: startupDetailKey = "stream.startup.connecting"
            }
            runtime?.controlReadyChanged(status.snapshot.controlReady)
            if lastNativePhase != status.snapshot.phase {
                lastNativePhase = status.snapshot.phase
                let recovery = status.snapshot.recovery
                if let reason = recovery.interruptionReason {
                    metricMilestones.recoveryReason = PSTrace.reason(reason)
                }
                let detail = recovery.interruptionReason ?? status.snapshot.message ?? ""
                var fields: PSTraceFields = [
                    "phase": .string(status.snapshot.phase), "route": .string(status.route), "controlReady": .bool(status.snapshot.controlReady),
                    "resumeAttempt": .count(recovery.resumeAttempt), "resumeLimit": .count(recovery.resumeAttemptLimit),
                    "reason": .string(PSTrace.reason(detail))
                ]
                fields.merge(PSTrace.serviceFields(detail)) { _, value in value }
                trace.event(status.snapshot.phase == "error" ? "streamInterrupted" : "phaseChanged", .lifecycle, fields, importance: .essential)
                appendLog(status.snapshot.phase == "error" ? .error : .info, subsystem: "app-session",
                          message: "phase=\(status.snapshot.phase) route=\(status.route) generation=\(nativeGeneration) recovery=\(recovery.resumeAttempt)/\(recovery.resumeAttemptLimit) \(detail)")
            }
            displayProhibited = status.displayProhibited
            mediaMayStart = status.snapshot.phase == "streaming" && !status.paused && status.loginPinRequested == nil
            if status.loginPinRequested == nil { lastPINRequest = nil }
            if let requested = status.loginPinRequested {
                if requested && lastPINRequest != true { loginPinErrorKey = "stream.pin.invalid" }
                lastPINRequest = requested; state = .loginPinRequired(hostName: host.nickname)
                if !requested && !sentSavedPIN, let pin = host.loginPin, !pin.isEmpty { sentSavedPIN = true; _ = await submitLoginPin(pin) }
            } else if status.paused { state = .interrupted(reason: psLocalizedString("stream.phase.paused")) }
            else if status.snapshot.phase == "error" {
                presentedGeneration = nil
                let recovery = status.snapshot.recovery
                let key = switch PSTrace.reason(recovery.interruptionReason ?? "") {
                case "console_start_unconfirmed": "stream.error.console_start_unconfirmed"
                case "console_member_missing": "stream.error.console_member_missing"
                case "registration_data_missing": "stream.error.registration_data_missing"
                default: recovery.interrupted ? "stream.error.recovering" : "stream.error.interrupted"
                }
                state = .interrupted(reason: psLocalizedString(key))
            }
            else if status.snapshot.phase == "streaming" {
                if audioSettings.avMode == .audioOnly && audio.playedFrames > audioPlayedFrames {
                    if metricMilestones.firstPlaybackMs == nil {
                        metricMilestones.firstPlaybackMs = metricMilestones.elapsedMs(at: psrc_mobile_clock_ns())
                    }
                    presentedGeneration = nativeGeneration
                    state = .streaming(hostName: host.nickname)
                }
                else if presentedGeneration == nativeGeneration || displayProhibited { state = .streaming(hostName: host.nickname) }
                else { state = .connecting(hostName: host.nickname) }
            }
            audioPlayedFrames = audio.playedFrames
            if mediaMayStart && sceneIsActive && !displayProhibited && audioSettings.avMode != .audioOnly && presentedGeneration == nativeGeneration {
                let instant = now()
                if media.presented > lastPresentedFrames || lastVideoProgress == nil {
                    lastVideoProgress = instant
                } else if let progress = lastVideoProgress, instant - progress >= .seconds(10) {
                    lastVideoProgress = instant
                    metricMilestones.recoveryReason = "stalled"
                    trace.event("videoStalled", .recovery, ["presented": .count(media.presented)], importance: .essential)
                    appendLog(.warning, subsystem: "app-session", message: "video_stalled generation=\(nativeGeneration)，沿共享恢复入口重建")
                    do { try await runtime?.reportVideoStall(generation: nativeGeneration) }
                    catch { finishNativeSession(reasonKey: "stream.error.media_failed", subsystem: "app-session", message: "video_stall_recovery：\(error)") }
                }
            } else { lastVideoProgress = nil }
            lastPresentedFrames = media.presented
            if mediaMayStart && !displayProhibited && presentedGeneration != nativeGeneration {
                let started = mediaStartupAt ?? now()
                mediaStartupAt = started
                if now() - started >= .seconds(10) {
                    finishNativeSession(reasonKey: "stream.error.media_timeout", subsystem: "platform-media", message: "正式媒体就绪后 10 秒内未出现有效播放")
                }
            } else { mediaStartupAt = nil }
        case .microphoneMuted(let muted):
            trace.event("microphoneStateChanged", .mediaSupply, ["muted": .bool(muted)])
            isMicMuted = muted
        case .warning(let message):
            trace.event("runtimeWarning", .mediaSupply, ["reason": .string(PSTrace.reason(message))])
            if message.hasPrefix("microphone_permission") {microphoneErrorKey = "stream.microphone.permission"}
            else if message.hasPrefix("microphone") {microphoneErrorKey = "stream.microphone.unavailable"}
            appendLog(.warning, subsystem: "platform-media", message: message)
            if message.hasPrefix("microphone_route") {
                // 采集设备拔出后同步主机静音，用户重新开麦时再解析自动输入。
                _ = await runtime?.setMicrophoneMuted(true)
            }
        case .mediaFailed(let generation, let message):
            guard generation == nativeGeneration else { return }
            finishNativeSession(reasonKey: "stream.error.media_failed", subsystem: "platform-media", message: message)
        case .packet(let packet): await consumeControl(packet, host: host)
        case .ended:
            finishNativeSession(reasonKey: "stream.error.ended", subsystem: "app-session", message: "正式会话已结束")
        }
    }

    private func finishNativeSession(reasonKey: String, subsystem: String, message: String) {
        terminalNativeFailure = true; mediaMayStart = false; presentedGeneration = nil; mediaStartupAt = nil
        keyboardText = nil; isMicMuted = true
        state = .interrupted(reason: psLocalizedString(reasonKey))
        appendLog(.error, subsystem: subsystem, message: message)
        let runtime = runtime; self.runtime = nil
        // 消费回调返回后再等待轮询结束，保证清理与重试使用同一回收路径。
        trace.event("terminalFailure", .recovery, PSTrace.serviceFields(message).merging(["reason": .string(reasonKey)]) { _, value in value }, importance: .essential)
        var closingTrace = trace
        trace = PSStreamTrace(writer: closingTrace.writer)
        cleanupTask = Task {
            do { try await runtime?.stop(putToSleep: false) }
            catch { closingTrace.event("cleanupFailed", .lifecycle, ["reason": .string(PSTrace.failureCode(error))]) }
            closingTrace.end(failed: true, reason: reasonKey)
        }
    }

    private func consumeControl(_ packet: PSNativeMediaPacket, host: PSConsoleHost) async {
        guard let handle = runtime?.handle else { return }
        if packet.kind == 9 || packet.kind == 10 {
            guard packet.generation == nativeGeneration, virtualControlsEnabled else {return}
            if packet.kind == 9 {controllerFeedbackPackets += 1} else {controllerHapticPackets += 1}
            virtualController?.consumeFeedback(packet)
        } else if packet.kind == 6 {
            do {
                try await bridge.commitSessionCredential(packet, host: host)
                try await handle.command("sessionCredentialAck", fields: ["generation": String(packet.generation), "committed": "true"])
            } catch {
                try? await handle.command("sessionCredentialAck", fields: ["generation": String(packet.generation), "committed": "false"])
                if (error as? PSRCBridgeError) == .operationFailed("remote_console_mismatch") {
                    finishNativeSession(reasonKey: "stream.error.remote_console_mismatch", subsystem: "credentials", message: "远程注册主机 MAC 与已有配对主机冲突")
                } else { appendLog(.error, subsystem: "credentials", message: "凭据保存失败：\(error)") }
            }
        } else if packet.kind == 8 {
            do {
                guard let accountStore else { throw PSRCBridgeError.psnAuthenticationRequired }
                let authorization = try await accountStore.remotePairingAuthorization(forceRefresh: true)
                try await handle.command("sessionAuthorization", fields: ["account": authorization.accountID, "accessToken": authorization.accessToken])
            } catch { appendLog(.error, subsystem: "app-psn", message: "授权刷新失败：\(error)") }
        } else {
            let metadata = packet.metadata
            if let event = metadata.event {
                switch event {
                case "videoRecovery", "mediaWarning":
                    trace.event(event, .recovery, ["reason": .string(PSTrace.reason(metadata.message ?? ""))], importance: .debug)
                case "keyboardChanged": break
                default: trace.event(event, .lifecycle, ["prohibited": metadata.prohibited.map(PSTraceValue.bool) ?? .null])
                }
            }
            switch metadata.event {
            case "hostStandby", "wakeSubmitted":
                state = .waking(hostName: host.nickname)
                if let message = metadata.message { appendLog(.info, subsystem: "psengine-discovery", message: message) }
            case "hostReady", "hostUnknown", "directConnecting":
                state = .connecting(hostName: host.nickname)
                if let message = metadata.message { appendLog(.info, subsystem: "psengine-discovery", message: message) }
            case "keyboardOpened", "keyboardChanged": keyboardText = metadata.text ?? ""
            case "keyboardClosed": keyboardText = nil
            case "microphoneMuted": await runtime?.consoleMicrophoneChanged(muted: metadata.muted ?? true)
            case "displayProhibited": displayProhibited = metadata.prohibited ?? false
            case "fatal": finishNativeSession(reasonKey: "stream.error.connect_failed", subsystem: "app-session", message: metadata.message ?? "session_fatal")
            case "videoRecovery", "mediaWarning":
                if let message = metadata.message {
                    let knownReasons = ["assembly", "gap", "bitstream", "reference", "decoder", "idr"]
                    let reason = knownReasons.first { metadata.reason == $0 || message.contains("reason=\($0)") } ?? "mediaWarning"
                    if metadata.event == "videoRecovery", reason != "idr" { metricMilestones.recoveryReason = reason }
                    let instant = now()
                    if mediaDiagnosticTimes[reason].map({ instant - $0 >= .seconds(1) }) ?? true {
                        mediaDiagnosticTimes[reason] = instant
                        trace.event("mediaRecoveryObserved", .recovery, ["reason": .string(reason)])
                        appendLog(.warning, subsystem: "psengine-stream", message: message)
                    }
                }
            default: if let message = metadata.message { appendLog(.warning, subsystem: "app-session", message: "event=\(metadata.event ?? "session") \(message)") }
            }
        }
    }
    func submitLoginPin(_ pin: String) async -> Bool {
        guard let host = activeHost, pin.utf8.count == 4, pin.utf8.allSatisfy({ (48...57).contains($0) }) else { loginPinErrorKey = "stream.pin.invalid"; return false }
        loginPinErrorKey = nil
        do {
            if let runtime { try await runtime.handle.command("sessionPin", fields: ["pin": pin]); return true }
            let accepted = try await bridge.verifyConsoleLoginPin(pin, host: host)
            if accepted { state = .streaming(hostName: host.nickname) } else { loginPinErrorKey = "stream.pin.invalid" }
            return accepted
        } catch { loginPinErrorKey = "stream.pin.invalid"; return false }
    }
    func updateAudioSettings(_ settings: PSAudioNetworkSettings) async {
        let lockedMode = audioSettings.avMode
        var synced = settings
        synced.avMode = lockedMode
        audioSettings = synced
        do { try await runtime?.updateAudio(synced) }
        catch { appendLog(.warning, subsystem: "platform-media", message: "audio_configuration: \(error)") }
    }
    func toggleMicrophone() async {
        let desired = microphoneRequestPending ? true : !isMicMuted
        microphoneToggleRevision &+= 1
        let revision = microphoneToggleRevision
        microphoneRequestPending = true
        defer { if revision == microphoneToggleRevision { microphoneRequestPending = false } }
        microphoneErrorKey = nil
        let epoch = sessionEpoch
        appendLog(.info, subsystem: "platform-media", message: "microphone_toggle muted=\(desired)")
        if let runtime {
            let accepted = await runtime.setMicrophoneMuted(desired)
            guard sessionEpoch == epoch, revision == microphoneToggleRevision else {return}
            if accepted {isMicMuted = desired; microphoneErrorKey = nil}
            else if microphoneErrorKey == nil {microphoneErrorKey = "stream.microphone.unavailable"}
        }
        else if !bridge.usesNativeStreaming { isMicMuted = desired }
    }
    func toggleAudio() {
        guard isStreaming, let runtime else { return }
        let muted = !isAudioMuted
        do { try runtime.setAudioMuted(muted); isAudioMuted = muted }
        catch { appendLog(.warning, subsystem: "psrc-media", message: "audio_mute: \(error)") }
    }
    func retrySession() async {
        guard let host = activeHost else { return }
        if let runtime {
            guard runtime.canRetry else { return }
            let epoch = sessionEpoch
            trace.event("retryRequested", .recovery, category: .decision)
            state = .connecting(hostName: host.nickname)
            do { try await runtime.retry() }
            catch {
                if sessionEpoch == epoch {
                    state = .interrupted(reason: psLocalizedString("stream.error.connect_failed"))
                    appendLog(.error, subsystem: "app-session", message: "重试失败：\(error)")
                }
            }
        } else {
            await startSession(for: host, videoConfig: currentVideo, audioConfig: audioSettings, preferredTouchMode: touchOverlayMode, accountStore: accountStore, connectionRoute: selectedConnectionRoute, videoTarget: activeVideoTarget)
        }
    }
    func updateDisplayHeadroom(_ value: Float) { headroom = max(1, value); updateRenderer() }
    private var currentVideo: PSVideoTargetConfig {
        var video = selectedVideo
        video.aspectMode = aspectMode; video.renderPreset = renderPreset; video.deband = deband
        video.frameGenerationEnabled = frameGenerationEnabled
        video.frameGenerationPacing = frameGenerationPacing
        video.frameGenerationResolution = frameGenerationResolution
        return video
    }
    private func updateRenderer() {
        runtime?.updateVideo(currentVideo, headroom: headroom)
    }
    /// 仅在真正切到后台时执行暂停/断开/休眠策略；系统弹窗或控制中心引起的 `.inactive` 只暂停输入门控。
    func sceneChanged(active: Bool, inBackground: Bool = false, policy: PSSuspendAction) async {
        let enteringBackground = !active && inBackground
        if sceneIsActive != active, enteringBackground || (active && suspendedInBackground), bridge.usesNativeStreaming {
            metricSampler = .init(); telemetry = .init()
        }
        sceneIsActive = active; updateControllerGate()
        guard isPresentingSession else { return }
        if active {
            if suspendedInBackground {
                suspendedInBackground = false
                await runtime?.sceneChanged(active: true)
            }
        } else if enteringBackground {
            suspendedInBackground = true
            switch policy {
            case .pauseOnly: await runtime?.sceneChanged(active: false)
            case .disconnect: await disconnect(putToSleep: false)
            case .disconnectAndSleep: await disconnect(putToSleep: true)
            }
        }
    }
    func submitKeyboard(_ text: String, accept: Bool) async {
        guard let runtime else { return }
        do {
            try await runtime.handle.command("sessionKeyboardText", fields: ["text": text])
            try await runtime.handle.command("sessionKeyboardClose", fields: ["accept": String(accept)])
        } catch { appendLog(.warning, subsystem: "psengine-ctrl", message: "键盘提交失败：\(error)") }
    }
    func cycleTouchOverlayMode() {
        let all = PSTouchOverlayMode.allCases
        guard let index = all.firstIndex(of: touchOverlayMode) else { return }
        touchOverlayMode = all[(index + 1) % all.count]
    }
    func requestDisconnect(policy: PSDisconnectAction) async {
        switch policy {
        case .none: await disconnect(putToSleep: false)
        case .sleepConsole: await disconnect(putToSleep: true)
        case .askEveryTime: showsDisconnectConfirmation = true
        }
    }
    func disconnect(putToSleep: Bool) async {
        virtualController?.stopFeedback(); virtualController?.resetVirtualInput()
        sessionEpoch = UUID()
        startingTask?.cancel(); await startingTask?.value; startingTask = nil
        await cleanupTask?.value; cleanupTask = nil
        showsDisconnectConfirmation = false
        var cleanupFailed = false
        let runtime = runtime; self.runtime = nil
        if let runtime { do { try await runtime.stop(putToSleep: putToSleep) } catch { cleanupFailed = true; appendLog(.warning, subsystem: "app-session", message: "退出清理：\(error)") } }
        else if let activeHost, !bridge.usesNativeStreaming { await bridge.disconnectSession(host: activeHost, putToSleep: putToSleep) }
        trace.end(failed: cleanupFailed, reason: cleanupFailed ? "cleanup" : putToSleep ? "standby" : "userDisconnect")
        state = .disconnected(summary: psLocalizedString(putToSleep ? "stream.disconnected.sleep" : "stream.disconnected.normal"))
        controlsSurface = .hidden
        isPresentingSession = false; activeHost = nil; keyboardText = nil; accountStore = nil
    }
    func appendLog(_ level: PSSessionLogLevel, subsystem: String, message: String) {
        logs.insert(PSSessionLogEntry(level: level, subsystem: subsystem, message: PSTraceRedactor.text(message, hideAddresses: false)), at: 0)
        if logs.count > 200 { logs.removeLast(logs.count - 200) }
        // 系统日志保留有界脱敏诊断，便于直接读取 My Mac / iOS 失败现场。
        let diagnostic = String(PSTraceRedactor.text(message).prefix(512))
        switch level {
        case .info: Self.logger.notice("[\(subsystem, privacy: .public)] \(diagnostic, privacy: .public)")
        case .warning: Self.logger.warning("[\(subsystem, privacy: .public)] \(diagnostic, privacy: .public)")
        case .error: Self.logger.error("[\(subsystem, privacy: .public)] \(diagnostic, privacy: .public)")
        }
    }
    func clearLogs() { logs.removeAll() }
    func exportLogs(sanitized: Bool, streamerMode: Bool, additional: [PSSessionLogEntry] = []) -> String {
        let formatter = ISO8601DateFormatter()
        return (logs + additional).sorted { $0.timestamp < $1.timestamp }.map { entry in
            let message = PSTraceRedactor.text(entry.message, hideAddresses: sanitized || streamerMode)
            return "\(formatter.string(from: entry.timestamp)) [\(entry.level.rawValue)] [\(entry.subsystem)] \(message)"
        }.joined(separator: "\n")
    }
}
