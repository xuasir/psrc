import Foundation

/// 顶栏与诊断行共用同一份采样值和缺测规则。
struct PSStreamMetricContent {
    struct Row: Identifiable {
        let id: String
        let value: String
        var tone: PSStatusTone = .neutral
    }

    let sample: PSStreamTelemetry
    let milestones: PSStreamMetricMilestones
    let now: UInt64
    let host: String?
    let target: PSVideoTargetConfig
    let audioSettings: PSAudioNetworkSettings
    let displayProhibited: Bool

    private var fresh: Bool { sample.isFresh(at: now) }
    private var showsVideo: Bool { audioSettings.avMode != .audioOnly && !displayProhibited }
    private var media: PSMediaStatistics.Snapshot? { fresh ? sample.media : nil }
    private var loss: Double? { fresh ? sample.packetLossPercent : nil }
    var lossWarning: Bool { loss.map { $0 > 0 && $0 >= Double(audioSettings.packetLossWarningPercent) } == true }

    private func number(_ value: Double?, _ digits: Int = 1, unit: String = "") -> String {
        guard let value, value.isFinite, value >= 0 else { return "—" }
        return String(format: "%.*f", locale: PSLocalizationRuntime.shared.locale(), digits, value) + unit
    }
    private func ms(_ value: Double?) -> String { number(value, unit: " ms") }
    private func count<T: BinaryInteger>(_ value: T?) -> String { value.map { String($0) } ?? "—" }
    private func recent(_ ns: UInt64?) -> Bool {
        guard let ns, ns <= now else { return false }
        return now - ns <= 3_000_000_000
    }
    private var observation: String {
        if sample.isPreview { return psLocalizedString("stream.stats.preview") }
        if sample.sampledAtNs == nil { return psLocalizedString("stream.stats.collecting") }
        if !fresh { return psLocalizedString("stream.stats.stale") }
        return sample.windowMs == nil ? psLocalizedString("stream.stats.collecting") : psLocalizedString("common.ready")
    }
    private var mode: String {
        switch audioSettings.avMode {
        case .audioOnly: psLocalizedString("audio.mode.audio_only")
        case .videoOnly: psLocalizedString("audio.mode.video_only")
        case .audioAndVideo: psLocalizedString("audio.mode.av")
        }
    }
    private var localLatency: Double? {
        guard let media, recent(media.lastPresentNs) else { return nil }
        return media.localLatencyMeanMs
    }

    var hudCompact: String {
        guard fresh, sample.windowMs != nil || sample.isPreview else { return observation }
        guard showsVideo else { return displayProhibited ? psLocalizedString("stream.display_prohibited") : mode }
        var parts = ["\(number(sample.fps, 0)) FPS"]
        if target.frameGenerationEnabled { parts.append("\(number(sample.genFPS, 0)) Gen FPS") }
        parts.append(psLocalizedFormat("stream.stats.hud_frame_latency", ms(sample.frameLatencyMs)))
        return parts.joined(separator: " · ")
    }
    var hudStandard: String {
        guard showsVideo, fresh, sample.fps != nil else { return hudCompact }
        return "\(sample.resolutionLabel) · \(hudCompact) · \(number(sample.bitrateMbps)) Mbps"
    }
    var hudFull: String {
        guard fresh, sample.windowMs != nil || sample.isPreview else { return observation }
        var parts = [host, showsVideo && sample.codecLabel != "—" ? sample.codecLabel : nil, hudStandard].compactMap { $0 }
        if let rtt = sample.rttMs { parts.append(psLocalizedFormat("stream.stats.hud_probe", ms(rtt))) }
        return parts.joined(separator: " · ")
    }
    var hudLoss: String { psLocalizedFormat("stream.stats.hud_loss", number(loss, unit: "%")) }

    var rows: [Row] {
        let status = sample.status
        var result = [Row]()
        func add(_ key: String, _ value: String, _ tone: PSStatusTone = .neutral) {
            result.append(Row(id: key, value: value, tone: tone))
        }
        add("stream.stats.sample", observation + " · " + ms(sample.ageMs(at: now)))
        if showsVideo {
            add("stream.stats.original_fps", number(fresh ? sample.fps : nil))
            add("stream.stats.gen_fps", number(fresh && target.frameGenerationEnabled ? sample.genFPS : nil))
            add("stream.stats.frame_latency", ms(fresh ? sample.frameLatencyMs : nil))
            add("stream.stats.video_rate", number(fresh ? sample.bitrateMbps : nil, unit: " Mbps") + " / " + number(target.bitrateMbps, unit: " Mbps"))
        }
        add("stream.stats.loss_window", number(loss, unit: "%"), loss == nil ? .neutral : (lossWarning ? .danger : .success))
        add("stream.stats.packet_window", count(fresh ? sample.receivedInWindow : nil) + " / " + count(fresh ? sample.lostInWindow : nil))
        let sessionLoss = status.flatMap { status -> Double? in
            let total = Double(status.receivedPackets) + Double(status.lostPackets)
            return total > 0 ? 100 * Double(status.lostPackets) / total : nil
        }
        add("stream.stats.session_loss", number(sessionLoss, 2, unit: "%"))
        var probe = ms(sample.rttMs) + " / " + count(status?.probeSamples)
        if status?.probeStatus == "fallback" { probe += " · " + psLocalizedString("stream.stats.probe_fallback") }
        add("stream.stats.probe", probe)

        if showsVideo {
            let rates = [sample.assembledFPS, sample.decodedFPS, sample.submittedPerSecond, sample.fps]
            add("stream.stats.frame_rates", rates.map { number(fresh ? $0 : nil) }.joined(separator: " / "))
            let output = media.flatMap { $0.outputWidth > 0 && $0.outputHeight > 0 ? "\($0.outputWidth)×\($0.outputHeight)" : nil }
            add("stream.stats.sizes", (fresh ? sample.resolutionLabel : "—") + " / " + (output ?? "—"))
            add("stream.stats.codec", (fresh ? sample.codecLabel : "—") + " / " + target.codec.rawValue)
            let renderer = media?.metalFXActive.map { $0 ? "MetalFX" : "Metal" } ?? "—"
            add("stream.stats.renderer", renderer + " / " + (target.renderPreset == .metalFX ? "MetalFX" : "Metal"))
            let feedback = media.map { $0.presentationSource == "gpuCompleted" ? "stream.stats.gpu_completed" : "stream.stats.drawable_presented" }
            add("stream.stats.feedback", feedback.map(psLocalizedString) ?? "—")
            if target.frameGenerationEnabled {
                let size = media.flatMap { m in m.generationWorkWidth.flatMap { w in m.generationWorkHeight.map { "\(w)×\($0)" } } }
                add("stream.stats.generation_mode", media?.generationMode ?? "—")
                add("stream.stats.generation_size", psLocalizedString(target.frameGenerationResolution.localizationKey) + " / " + (size ?? "—"))
                add("stream.stats.generated_frames", count(media?.generatedPresented) + " / " + count(fresh ? sample.generatedDelta : nil))
                let reason = media?.generationLastSkip.flatMap(PSFrameInterpolator.Skip.init(rawValue:))
                add("stream.stats.last_generation_skip", reason.map { psLocalizedString($0.localizationKey) } ?? "—")
                add("stream.stats.flow_p95", ms(media?.flowGPUP95Ms))
                add("stream.stats.generation_skips", [media?.sceneCut, media?.generationExpired, media?.sourceGap].map { count($0) }.joined(separator: " / "))
                add("stream.stats.generation_pressure", count(media?.generationPressureSkips) + " / " + count(media?.generationFailures))
                add("stream.stats.phase_reanchors", count(media?.phaseAheadReanchor) + " / " + count(media?.phaseBehindReanchor))
                add("stream.stats.generated_metalfx", media.map { psLocalizedString($0.generatedMetalFXReduced ? "stream.stats.reduced" : "stream.stats.normal") } ?? "—")
            }
            add("stream.stats.queue_depth", count(media?.decodeQueueDepth))
            let decode = recent(media?.lastDecodeNs) ? media?.decodeP95Ms : nil
            let submit = recent(media?.lastTimedSubmitNs) ? media?.receiveToSubmitP95Ms : nil
            let present = recent(media?.lastPresentNs) ? media?.submitToPresentP95Ms : nil
            add("stream.stats.decode_p95", ms(decode))
            add("stream.stats.submit_p95", ms(submit))
            add("stream.stats.render_work_p95", ms(recent(media?.lastSubmitNs) ? media?.drawableWaitP95Ms : nil)
                + " / " + ms(recent(media?.lastGPUTimeNs) ? media?.gpuExecutionP95Ms : nil))
            add("stream.stats.present_p95", ms(present))
            add("stream.stats.local_latency", ms(localLatency) + " / " + ms(localLatency == nil ? nil : media?.localLatencyP95Ms)
                + " / " + count(localLatency == nil ? nil : media?.localLatencySamples))
            add("stream.stats.render_drops", count(media?.candidateReplaced) + " / " + count(media?.staleFrames))
            add("stream.stats.decode_drops", count(media?.decoderRejected) + " / " + count(media?.decoderDropped))
            add("stream.stats.frame_recovery", count(status?.lostFrames) + " / " + count(status?.idrRequests))
            add("stream.stats.recovery_failures", [status?.assemblyFailures, status?.referenceFailures, status?.bitstreamFailures].map { count($0) }.joined(separator: " / "))
        }
        add("stream.stats.queue_drops", count(status?.protocolDropped) + " / " + count(status?.queueDropped))
        add("stream.stats.fec", count(status?.recoveredUnits))
        if let reason = milestones.recoveryReason { add("stream.stats.recovery_reason", recoveryLabel(reason)) }
        if let recovery = status?.snapshot.recovery {
            var progress = "\(recovery.resumeAttempt) / \(recovery.resumeAttemptLimit)"
            if milestones.generation > 1, milestones.firstPlaybackMs != nil {
                progress += " · " + psLocalizedString("stream.stats.playback_resumed")
            }
            add("stream.stats.retries", progress)
        }

        let route: String? = switch status?.route {
        case "direct": psLocalizedString("host.route.direct")
        case "psn": psLocalizedString("host.route.psn")
        default: nil
        }
        add("stream.stats.session", [host, route, mode].compactMap { $0 }.joined(separator: " · "))
        let ready = status.map { psLocalizedString($0.snapshot.controlReady ? "common.ready" : "stream.stats.waiting") }
        add("stream.stats.control", ready ?? "—")
        add("stream.stats.control_time", ms(milestones.controlReadyMs))
        add(audioSettings.avMode == .audioOnly ? "stream.stats.first_audio" : "stream.stats.first_video", ms(milestones.firstPlaybackMs))
        add("stream.stats.window_time", ms(sample.windowMs))
        if audioSettings.avMode != .videoOnly {
            let audio = fresh ? sample.audio : nil
            add("stream.stats.audio_queue", ms(audio?.queuedMs))
            add("stream.stats.audio_drops", count(audio?.underruns) + " / " + count(audio?.droppedFrames))
        }
        return result
    }

    private func recoveryLabel(_ reason: String) -> String {
        switch reason {
        case "assembly", "gap", "reference", "bitstream", "decoder", "network", "timeout", "stalled":
            let key = "stream.stats.reason." + reason
            return psLocalizedString(key)
        default: return psLocalizedString("stream.stats.reason.other")
        }
    }
}
