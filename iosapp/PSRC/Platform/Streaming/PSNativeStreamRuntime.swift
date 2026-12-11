import Foundation
import Network

enum PSNativeStreamEvent: Sendable {
    case generation(UInt64)
    case status(PSNativeSessionStatus, PSMediaStatistics.Snapshot, PSAudioRing.Snapshot)
    case firstVideo(UInt64)
    case microphoneMuted(Bool)
    case packet(PSNativeMediaPacket)
    case warning(String)
    case mediaFailed(generation: UInt64, message: String)
    case ended
}

struct PSNativeStatusSample: Sendable {
    let status: PSNativeSessionStatus
    let media: PSMediaStatistics.Sample
    let audio: PSAudioRing.Snapshot

    var event: PSNativeStreamEvent { .status(status, media.snapshot(), audio) }
}

/// 周期快照取最新，手柄反馈保序。可靠控制和切代在已排入的界面事件处理完后交付。
final class PSStreamUIDelivery: @unchecked Sendable {
    private enum Update: Sendable {
        case status(PSNativeStatusSample)
        case feedback(PSNativeMediaPacket)

        var event: PSNativeStreamEvent {
            switch self {
            case .status(let sample): sample.event
            case .feedback(let packet): .packet(packet)
            }
        }
    }
    private let lock = NSLock()
    private var pending: [Update] = []
    private var worker: Task<Void, Never>?
    private let deliver: @MainActor @Sendable (PSNativeStreamEvent) async -> Void

    init(deliver: @escaping @MainActor @Sendable (PSNativeStreamEvent) async -> Void) {
        self.deliver = deliver
    }

    func publish(_ sample: PSNativeStatusSample) {
        lock.withLock {
            if case .status? = pending.last { pending.removeLast() }
            append(.status(sample))
        }
    }

    func publishFeedback(_ packet: PSNativeMediaPacket) async {
        let queued = lock.withLock {
            guard pending.count < 8 else { return false }
            append(.feedback(packet))
            return true
        }
        if !queued {
            // 单一取包者在持续拥塞时施加背压，保留反馈边沿与租约顺序。
            await flush()
            await deliver(.packet(packet))
        }
    }

    private func append(_ update: Update) {
        pending.append(update)
        guard worker == nil else { return }
        worker = Task.detached(priority: .userInitiated) { [self] in
            while let update = take() {
                let event = update.event
                await deliver(event)
            }
        }
    }

    private func take() -> Update? {
        lock.withLock {
            guard !pending.isEmpty else { worker = nil; return nil }
            return pending.removeFirst()
        }
    }

    func flush() async {
        let current = lock.withLock { worker }
        await current?.value
    }
}

/// 平台只消费共享会话产物；协议及重建继续由 Rust 会话执行。
@MainActor
final class PSNativeStreamRuntime {
    let handle: PSNativeSessionHandle
    let renderer: PSMetalRenderer
    let statistics: PSMediaStatistics
    private let decoder: PSVideoDecoder
    private let audio: PSNativeAudio
    private let gate: PSMediaGate
    private let transitions = PSStreamTransitionQueue()
    private var lifecycleRevision: UInt64 = 0
    private var pollTask: Task<Void, Never>?
    private var networkMonitor: NWPathMonitor?
    private var networkPath: String?
    private var sceneActive = true
    private var networkAvailable = true
    private var paused = false
    private var stopping = false
    private var videoStallRecoveries = 0
    private var microphoneMuted = true
    private var generation: UInt64
    private var desiredMicrophoneMuted = true
    private var controlReady = false
    private var microphoneRevision: UInt64 = 0
    private var microphoneTask: Task<Bool, Never>?
    private var microphoneFailedRevision: UInt64?
    private var audioConfigurationRevision: UInt64 = 0
    private var audioConfiguring = false
    private let onEvent: @MainActor @Sendable (PSNativeStreamEvent) async -> Void
    private var audioSettings: PSAudioNetworkSettings

    init(handle: PSNativeSessionHandle, video: PSVideoTargetConfig, audioSettings: PSAudioNetworkSettings, onEvent: @escaping @MainActor @Sendable (PSNativeStreamEvent) async -> Void) throws {
        self.handle = handle; self.onEvent = onEvent; self.audioSettings = audioSettings
        generation = handle.generation
        desiredMicrophoneMuted = !audioSettings.startMicUnmuted
        gate = PSMediaGate(generation: handle.generation)
        let statistics = PSMediaStatistics { stage, generation, sequence, count, atNs, duration in
            // 先按档位采样，再构造逐帧字段；主动录制采集每次回调。
            guard let attempt = handle.traceAttempt, PSTrace.writer.shouldRecordFrame(count) else { return }
            var fields: PSTraceFields = ["generation": .count(generation), "frameId": .count(sequence), "count": .count(count),
                                         "firstFrame": .bool(count == 1), "sourceClockNs": .count(atNs)]
            if let duration {
                fields[stage == "displaySubmit" ? "drawableWaitMs" : "gpuExecutionMs"] = .measurement(duration)
            }
            PSTrace.record("ios-streaming", stage, stage == "videoDecoded" ? .nativeVideo : .presentation,
                           fields, category: .state, attempt: attempt)
        }
        self.statistics = statistics
        statistics.beginGeneration(handle.generation)
        let renderer = try PSMetalRenderer(statistics: statistics, failure: { generation, error in
            Task { await onEvent(.mediaFailed(generation: generation, message: "render: \(error)")) }
        }, presented: { generation in Task { await onEvent(.firstVideo(generation)) } })
        self.renderer = renderer
        decoder = PSVideoDecoder(statistics: statistics, output: { renderer.enqueue($0) }, rejected: { frame, generation in
            Task { try? await handle.command("sessionDecoderRejected", fields: ["frame": String(frame), "generation": String(generation)]) }
        }, failure: { error in Task { await onEvent(.warning("decode: \(error)")) } }, terminalFailure: { generation, error in
            Task { await onEvent(.mediaFailed(generation: generation, message: "decode: \(error)")) }
        })
        audio = PSNativeAudio(session: handle.session, generation: handle.generation, settings: audioSettings, traceAttempt: handle.traceAttempt, warning: { message in
            Task { await onEvent(.warning(message)) }
        }, microphoneState: { muted in Task { await onEvent(.microphoneMuted(muted)) } })
        updateVideo(video, headroom: 1)
    }
    func start() {
        guard pollTask == nil, !stopping else { return }
        let handle = handle, decoder = decoder, audio = audio, statistics = statistics, onEvent = onEvent, gate = gate
        let mode = audioSettings.avMode
        pollTask = Task.detached(priority: .userInitiated) { [weak self] in
            var generation = handle.generation
            var previousStatus: PSNativeSessionStatus?
            let updates = PSStreamUIDelivery(deliver: onEvent)
            while !Task.isCancelled {
                var raw = PSRCMediaPacket()
                let result = psrc_mobile_session_poll(handle.session, 50, &raw)
                if result < 0 {
                    await updates.flush()
                    if !Task.isCancelled { await onEvent(.ended) }
                    break
                }
                if result == 0 { continue }
                do {
                    let packet = try PSNativeMediaPacket(raw)
                    if Task.isCancelled { break }
                    if packet.generation < generation { continue }
                    if packet.generation != generation {
                        await updates.flush()
                        generation = packet.generation
                        previousStatus = nil
                        await self?.beginGeneration(generation)
                    }
                    switch packet.kind {
                    case 1:
                        let status = try packet.decodeMetadata(PSNativeSessionStatus.self)
                        let sample = PSNativeStatusSample(status: status, media: statistics.sample(), audio: audio.ring.snapshot())
                        if status.hasSameControlState(as: previousStatus) {
                            updates.publish(sample)
                        } else {
                            await updates.flush()
                            await onEvent(sample.event)
                        }
                        previousStatus = status
                    case 2, 3:
                        if mode != .audioOnly && gate.canConsume { decoder.consume(packet) }
                    case 4, 5:
                        if mode != .videoOnly && gate.canConsume { audio.consume(packet) }
                    case 9, 10:
                        await updates.publishFeedback(packet)
                    case 6, 7, 8:
                        await updates.flush()
                        await onEvent(.packet(packet))
                    default: await onEvent(.warning("media_packet_kind"))
                    }
                } catch { await onEvent(.warning("media_packet: \(error)")) }
            }
            await updates.flush()
        }
        let monitor = NWPathMonitor()
        networkMonitor = monitor
        monitor.pathUpdateHandler = { [weak self] path in
            let signature = path.availableInterfaces.filter { path.usesInterfaceType($0.type) }.map { "\($0.type):\($0.name)" }.sorted().joined(separator: ",")
            let available = path.status == .satisfied
            Task { @MainActor [weak self] in await self?.networkChanged(available: available, signature: signature) }
        }
        monitor.start(queue: DispatchQueue(label: "com.xuasir.psrc.network"))
    }
    func updateVideo(_ video: PSVideoTargetConfig, headroom: Float) {
        renderer.configure(.init(aspect: video.aspectMode, preset: video.renderPreset, displayP3: video.displayP3Enabled, sharpening: video.sharpening, toneMapping: video.hdrToneMapping, headroom: headroom, deband: video.deband,
            frameGeneration: .init(enabled: video.frameGenerationEnabled, pacing: video.frameGenerationPacing,
                                   resolution: video.frameGenerationResolution, requestedFPS: video.fps.rawValue)))
    }
    private func beginGeneration(_ generation: UInt64) async {
        self.generation = generation
        controlReady = false; microphoneRevision &+= 1; microphoneFailedRevision = nil
        microphoneMuted = true
        decoder.stop(); statistics.beginGeneration(generation); renderer.reset(generation: generation)
        audio.reset(generation: generation, muteMicrophone: true)
        gate.beginGeneration(generation); renderer.setAcceptsFrames(gate.canConsume)
        await onEvent(.generation(generation))
    }
    func updateAudio(_ settings: PSAudioNetworkSettings) async throws {
        guard !stopping, settings != audioSettings else { return }
        // 仅在真正影响音频管线的参数变化时才重置麦克风与重建引擎；切换统计 HUD/告警阈值不中断声音。
        let audioPipelineChanged = settings.audioBufferMs != audioSettings.audioBufferMs
            || settings.voiceProcessingEnabled != audioSettings.voiceProcessingEnabled
            || settings.microphoneGain != audioSettings.microphoneGain
        if !audioPipelineChanged {
            var updated = settings
            updated.avMode = audioSettings.avMode
            audioSettings = updated
            return
        }
        audioConfigurationRevision &+= 1
        let revision = audioConfigurationRevision
        try await transitions.submit { [weak self] in
            guard let self, !self.stopping, revision == self.audioConfigurationRevision else { return }
            // 连续设置更新串行应用；AV 模式随新连接生效。
            var current = settings; current.avMode = self.audioSettings.avMode
            let needsRebuild = current.audioBufferMs != self.audioSettings.audioBufferMs
                || current.voiceProcessingEnabled != self.audioSettings.voiceProcessingEnabled
                || current.microphoneGain != self.audioSettings.microphoneGain
            guard needsRebuild else { self.audioSettings = current; return }
            self.audioConfiguring = true
            defer { self.audioConfiguring = false }
            self.microphoneRevision &+= 1; self.microphoneFailedRevision = nil
            _ = await self.audio.setMicrophoneMuted(true)
            self.microphoneMuted = true
            try await self.handle.command("sessionMicMuted", fields: ["generation": String(self.generation), "muted": "true"])
            let config = PSNativeSessionConfiguration.Audio(voiceProcessing: current.voiceProcessingEnabled, microphoneGain: current.microphoneGain, audioBufferMs: current.audioBufferMs)
            try await self.handle.command("sessionAudioSettings", fields: ["config": String(decoding: try JSONEncoder().encode(config), as: UTF8.self)])
            try self.audio.configure(.init(audioBufferMs: current.audioBufferMs, voiceProcessingEnabled: false))
            self.audioSettings = current
        }
        if !stopping, revision == audioConfigurationRevision { _ = await scheduleMicrophoneIntent().value }
    }
    func setAudioMuted(_ muted: Bool) throws {
        try audio.setOutputMuted(muted)
    }
    func setMicrophoneMuted(_ muted: Bool) async -> Bool {
        guard !stopping else { return false }
        desiredMicrophoneMuted = muted; microphoneRevision &+= 1; microphoneFailedRevision = nil
        // 静音立即撤销尚在等待权限的录音请求。
        if muted {
            _ = await audio.setMicrophoneMuted(true)
            do {
                try await handle.command("sessionMicMuted", fields: ["generation": String(generation), "muted": "true"])
                microphoneMuted = true; await onEvent(.microphoneMuted(true)); return true
            } catch {
                await onEvent(.warning("microphone_control: \(error)")); return false
            }
        }
        return await scheduleMicrophoneIntent().value
    }
    func controlReadyChanged(_ ready: Bool) {
        if controlReady != ready {controlReady = ready; microphoneRevision &+= 1; microphoneFailedRevision = nil}
        if ready, microphoneFailedRevision != microphoneRevision,
           desiredMicrophoneMuted != microphoneMuted || desiredMicrophoneMuted != audio.lifecycleSnapshot.microphoneMuted {
            _ = scheduleMicrophoneIntent()
        }
    }
    private func scheduleMicrophoneIntent() -> Task<Bool, Never> {
        if let microphoneTask { return microphoneTask }
        let task = Task { @MainActor [weak self] in
            guard let self else {return false}
            defer { self.microphoneTask = nil }
            var accepted = false
            repeat {
                let revision = self.microphoneRevision
                accepted = await self.applyMicrophoneIntent()
                if revision == self.microphoneRevision || self.stopping {break}
            } while true
            return accepted
        }
        microphoneTask = task
        return task
    }
    private func applyMicrophoneIntent() async -> Bool {
        guard !stopping else {return false}
        let muted = desiredMicrophoneMuted
        // 开麦等待控制就绪；授权窗口导致暂停时保留意图，恢复后继续。
        guard muted || controlReady && !paused && sceneActive && networkAvailable && !audioConfiguring else {return false}
        if muted == microphoneMuted && muted == audio.lifecycleSnapshot.microphoneMuted {return true}
        let revision = microphoneRevision
        let generation = generation
        guard microphoneFailedRevision != revision else {return false}
        let accepted = await audio.setMicrophoneMuted(muted)
        guard accepted, !stopping, revision == microphoneRevision else {
            _ = await audio.setMicrophoneMuted(true)
            if revision == microphoneRevision {microphoneFailedRevision = revision}
            return false
        }
        do {
            try await handle.command("sessionMicMuted", fields: ["generation": String(generation), "muted": String(muted)])
            microphoneMuted = muted
            guard !stopping, revision == microphoneRevision else {_ = await audio.setMicrophoneMuted(true); return false}
            await onEvent(.microphoneMuted(muted)); return true
        } catch {
            guard !stopping, revision == microphoneRevision else { return false }
            microphoneMuted = true; microphoneFailedRevision = revision
            _ = await audio.setMicrophoneMuted(true); await onEvent(.warning("microphone_control: \(error)")); return false
        }
    }
    func consoleMicrophoneChanged(muted: Bool) async {
        if muted && microphoneTask == nil {
            // 已启用采集后服从主机静音；初始静音通知保留尚未执行的自动开麦意图。
            if !microphoneMuted {desiredMicrophoneMuted = true; microphoneRevision &+= 1}
            microphoneMuted = true; _ = await audio.setMicrophoneMuted(true)
        }
        await onEvent(.microphoneMuted(microphoneMuted))
    }
    func sceneChanged(active: Bool) async {
        guard !stopping else { return }
        sceneActive = active
        await reconcilePause()
    }
    private func networkChanged(available: Bool, signature: String) async {
        guard !stopping else { return }
        let changed = networkPath.map { $0 != signature } ?? false
        if networkPath == nil || changed || available != networkAvailable {
            PSTrace.record("ios-streaming", available ? "networkPathChanged" : "networkLost", .network,
                           ["available": .bool(available), "interfaceChanged": .bool(changed), "generation": .count(generation)],
                           category: .state, attempt: handle.traceAttempt)
        }
        networkPath = signature; networkAvailable = available
        if changed && available && !paused {
            await setPaused(true)
        }
        await reconcilePause()
    }
    private func reconcilePause() async {
        await setPaused(!sceneActive || !networkAvailable)
    }
    private func setPaused(_ value: Bool) async {
        guard value != paused, !stopping else { return }
        do { try await transition(toPaused: value) }
        catch { if !stopping { await onEvent(.warning("session_\(value ? "pause" : "resume"): \(error)")) } }
    }
    private func transition(toPaused value: Bool) async throws {
        guard !stopping else { throw CancellationError() }
        paused = value; lifecycleRevision &+= 1
        controlReady = false; microphoneRevision &+= 1; microphoneFailedRevision = nil
        microphoneMuted = true
        let revision = lifecycleRevision
        gate.pause(); renderer.setAcceptsFrames(false); renderer.reset(generation: 0); audio.pause(muteMicrophone: true)
        do {
            try await transitions.submit { [weak self] in
                guard let self, !self.stopping else { throw CancellationError() }
                if !value { self.gate.prepareResume() }
                try await self.handle.command(value ? "sessionPause" : "sessionResume")
                guard !value, revision == self.lifecycleRevision, !self.stopping,
                      self.sceneActive, self.networkAvailable else { return }
                self.gate.resume()
                self.renderer.setAcceptsFrames(self.gate.canConsume)
                self.audio.resume()
            }
        } catch {
            if revision == lifecycleRevision { paused = true }
            throw error
        }
    }
    func stop(putToSleep: Bool) async throws {
        guard !stopping else { return }
        stopping = true; lifecycleRevision &+= 1; gate.pause(); renderer.setAcceptsFrames(false)
        desiredMicrophoneMuted = true; microphoneRevision &+= 1
        audio.pause()
        networkMonitor?.cancel(); networkMonitor = nil
        await transitions.close()
        pollTask?.cancel()
        await pollTask?.value
        pollTask = nil
        let decoder = decoder, audio = audio
        renderer.detach()
        await Task.detached { decoder.stop(); audio.stop() }.value
        try await handle.close(putToSleep: putToSleep)
    }
    var canRetry: Bool { !stopping && sceneActive && networkAvailable }
    func reportVideoStall(generation: UInt64) async throws {
        guard canRetry, !paused else { return }
        guard videoStallRecoveries < 3 else { throw PSRCBridgeError.operationFailed("video_recovery_exhausted") }
        videoStallRecoveries += 1
        try await handle.command("sessionVideoStalled", fields: ["generation": String(generation)])
    }
    func retry() async throws {
        guard canRetry else { throw PSRCBridgeError.operationFailed("session_suspended") }
        try await transition(toPaused: false)
    }
}

