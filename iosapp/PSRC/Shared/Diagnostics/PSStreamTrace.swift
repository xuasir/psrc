import Foundation

/// 同一个源采样编号覆盖网络、媒体、音频和显示。切代或计数回退后重新建立差值基线。
struct PSStreamTrace {
    let writer: PSTraceWriter
    private(set) var attempt: String?
    private(set) var generation: UInt64 = 0
    private var lastDisplay: PSFramePresentationCounts?
    private var sampleId: UInt64 = 0
    private var lastNs: UInt64?
    private var degradedSince: UInt64?
    private var degraded = false
    private var lossThreshold: Double = 0.35
    private var previous: [String: UInt64] = [:]

    init(writer: PSTraceWriter = PSTrace.writer) { self.writer = writer }

    mutating func begin(_ epoch: UUID, route: String, host: PSConsoleHost, video: PSVideoTargetConfig, audio: PSAudioNetworkSettings) {
        lossThreshold = Double(max(1, audio.packetLossWarningPercent)) / 100
        degradedSince = nil
        degraded = false
        attempt = epoch.uuidString
        generation = 0
        sampleId = 0
        lastNs = nil
        lastDisplay = nil
        previous.removeAll()
        event("streamRequested", .lifecycle, [
            "route": .string(route), "console": .string(host.model.isPS5Family ? "ps5" : "ps4"),
            "resolution": .string(video.resolution.rawValue), "targetFPS": .count(video.fps.rawValue),
            "targetMbps": .measurement(video.bitrateMbps), "codec": .string(video.codec.rawValue),
            "frameGenerationEnabled": .bool(video.frameGenerationEnabled), "frameGenerationPacing": .string(video.frameGenerationPacing.rawValue),
            "frameGenerationResolution": .string(video.frameGenerationResolution.rawValue), "renderPreset": .string(video.renderPreset.rawValue), "avMode": .string(audio.avMode.rawValue),
            "audioBufferMs": .count(audio.audioBufferMs), "requestIdrOnLoss": .bool(audio.requestIDROnFECFailure)
        ], importance: .essential)
    }

    mutating func setGeneration(_ value: UInt64) {
        guard value != generation else { return }
        generation = value
        degradedSince = nil
        degraded = false
        lastNs = nil
        lastDisplay = nil
        previous.removeAll()
        event("generationChanged", .recovery, importance: .essential)
    }

    func event(_ name: String, _ dimension: PSTraceDimension, _ fields: PSTraceFields = [:],
               category: PSTraceCategory = .state, importance: PSTraceImportance = .key) {
        guard let attempt else { return }
        var fields = fields
        fields["attemptId"] = .string(attempt)
        fields["generation"] = .count(generation)
        writer.record(.init(category: category, domain: "ios-streaming", event: name, payload: fields,
                            dimension: dimension, importance: importance, operationID: attempt))
    }

    mutating func end(failed: Bool, reason: String) {
        event(failed ? "streamFailed" : "streamEnded", .lifecycle, ["reason": .string(reason)], importance: .essential)
        attempt = nil
    }

    mutating func sample(_ status: PSNativeSessionStatus, _ media: PSMediaStatistics.Snapshot, _ audio: PSAudioRing.Snapshot) {
        guard attempt != nil, writer.currentProfile != .off || writer.isCapturing else { return }
        let now = status.clockNs ?? psrc_mobile_clock_ns()
        let interval: UInt64 = writer.detailed ? 250_000_000 : 1_000_000_000
        if let lastNs, now >= lastNs, now - lastNs < interval { return }
        let span = lastNs.flatMap { now > $0 ? Double(now - $0) / 1_000_000 : nil }
        sampleId += 1
        let counters = ["receivedPackets": status.receivedPackets, "lostPackets": status.lostPackets,
                        "recoveredUnits": status.recoveredUnits, "decoded": media.decoded, "submitted": media.submitted,
                        "presented": media.presented, "playedFrames": audio.playedFrames, "underruns": audio.underruns]
        var deltas: PSTraceFields = [:]
        for (key, value) in counters {
            if span != nil, let previous = previous[key], value >= previous { deltas[key] = .count(value - previous) }
            else { deltas[key] = .null }
        }
        let common: PSTraceFields = ["sampleId": .count(sampleId), "sourceClockNs": .count(now), "windowMs": .measurement(span)]
        func snapshot(_ name: String, _ dimension: PSTraceDimension, _ fields: PSTraceFields) {
            event(name, dimension, common.merging(fields) { _, value in value }, category: .snapshot)
        }
        snapshot("networkHealthSnapshot", .network, [
            "route": .string(status.route), "rttSource": "senkusha", "rttMs": .measurement(status.rttMs),
            "bitrateKbps": .measurement(status.bitrateKbps), "receivedPackets": .count(status.receivedPackets),
            "lostPackets": .count(status.lostPackets), "lostFrames": .count(status.lostFrames), "recoveredUnits": .count(status.recoveredUnits),
            "queueDropped": .count(status.queueDropped), "protocolDropped": .count(status.protocolDropped),
            "idrRequests": status.idrRequests.map(PSTraceValue.count) ?? .null,
            "assemblyFailures": status.assemblyFailures.map(PSTraceValue.count) ?? .null,
            "referenceFailures": status.referenceFailures.map(PSTraceValue.count) ?? .null,
            "bitstreamFailures": status.bitstreamFailures.map(PSTraceValue.count) ?? .null,
            "receivedDelta": deltas["receivedPackets"] ?? .null, "lostDelta": deltas["lostPackets"] ?? .null,
            "recoveredDelta": deltas["recoveredUnits"] ?? .null
        ])
        snapshot("mediaHealthSnapshot", .mediaSupply, [
            "decoded": .count(media.decoded), "decodedDelta": deltas["decoded"] ?? .null, "decoderRejected": .count(media.decoderRejected),
            "decoderDropped": .count(media.decoderDropped), "decodeQueueDepth": .count(media.decodeQueueDepth),
            "decodeP95Ms": media.lastDecodeNs == nil ? .null : .measurement(media.decodeP95Ms),
            "width": .count(media.width), "height": .count(media.height), "pixelFormat": .count(media.pixelFormat),
            "playedFrames": .count(audio.playedFrames), "playedDelta": deltas["playedFrames"] ?? .null,
            "underruns": .count(audio.underruns), "underrunDelta": deltas["underruns"] ?? .null,
            "audioDroppedFrames": .count(audio.droppedFrames), "audioQueuedMs": .measurement(audio.queuedMs)
        ])
        let display = PSFramePresentationCounts(media)
        let rates = display.window(since: lastDisplay, seconds: span.map { $0 / 1_000 })
        lastDisplay = display
        snapshot("displayHealthSnapshot", .presentation, [
            "submitted": .count(media.submitted), "submitDelta": deltas["submitted"] ?? .null,
            "presented": .count(media.presented), "presentDelta": deltas["presented"] ?? .null,
            "presentationSource": .string(media.presentationSource), "cadenceSource": .string(media.cadenceSource),
            "fps": .measurement(rates.fps), "genFPS": .measurement(rates.genFPS), "frameLatencyMs": .measurement(rates.latencyMs),
            "generatedPresented": .count(media.generatedPresented), "generatedDelta": rates.generatedDelta.map(PSTraceValue.count) ?? .null,
            "generationMode": media.generationMode.map(PSTraceValue.string) ?? .null,
            "generationPreference": media.generationPreference.map(PSTraceValue.string) ?? .null,
            "generationWorkWidth": media.generationWorkWidth.map(PSTraceValue.count) ?? .null,
            "generationWorkHeight": media.generationWorkHeight.map(PSTraceValue.count) ?? .null,
            "generationLastSkip": media.generationLastSkip.map(PSTraceValue.string) ?? .null,
            "thermalState": .count(ProcessInfo.processInfo.thermalState.rawValue),
            "flowGPUP95Ms": .measurement(media.flowGPUP95Ms), "sceneCut": .count(media.sceneCut),
            "generationExpired": .count(media.generationExpired), "sourceGap": .count(media.sourceGap),
            "phaseAheadReanchor": .count(media.phaseAheadReanchor), "phaseBehindReanchor": .count(media.phaseBehindReanchor),
            "generationPressureSkips": .count(media.generationPressureSkips), "generationFailures": .count(media.generationFailures),
            "generatedMetalFXReduced": .bool(media.generatedMetalFXReduced), "displayTicks": .count(media.displayTicks), "drawableUnavailable": .count(media.drawableUnavailable),
            "staleFrames": .count(media.staleFrames), "candidateReplaced": .count(media.candidateReplaced),
            "gpuPasses": .count(media.gpuPasses), "inFlight": .count(media.inFlight),
            "drawableWaitP95Ms": .measurement(media.drawableWaitP95Ms), "gpuExecutionP95Ms": .measurement(media.gpuExecutionP95Ms),
            "receiveToSubmitP95Ms": media.lastTimedSubmitNs == nil ? .null : .measurement(media.receiveToSubmitP95Ms),
            "submitToPresentP95Ms": media.lastPresentNs == nil ? .null : .measurement(media.submitToPresentP95Ms)
        ])
        if status.snapshot.phase == "streaming", !status.paused, span != nil,
           case .integer(let received) = deltas["receivedPackets"], case .integer(let lost) = deltas["lostPackets"] {
            let total = Double(received) + Double(lost)
            let loss = total > 0 ? Double(lost) / total : 0
            if loss >= lossThreshold {
                if degradedSince == nil { degradedSince = lastNs }
                if !degraded, let since = degradedSince, now >= since, now - since >= 2_000_000_000 {
                    degraded = true
                    event("streamHealthDegraded", .recovery, ["sampleId": .count(sampleId), "reason": "packetLoss",
                          "lossPercent": .measurement(100 * loss)], importance: .essential)
                }
            } else {
                if degraded { event("streamHealthRecovered", .recovery, ["sampleId": .count(sampleId)]) }
                degraded = false
                degradedSince = nil
            }
        }
        previous = counters
        lastNs = now
    }
}
