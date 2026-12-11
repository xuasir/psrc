import Foundation

struct PSStreamMetricMilestones {
    var startedAtNs: UInt64?
    var generation: UInt64 = 1
    var controlReadyMs: Double?
    var firstPlaybackMs: Double?
    var recoveryReason: String?

    func elapsedMs(at ns: UInt64) -> Double? {
        guard let startedAtNs, ns >= startedAtNs else { return nil }
        return Double(ns - startedAtNs) / 1_000_000
    }
}

struct PSStreamTelemetry: Equatable, Sendable {
    var sampledAtNs: UInt64?
    var windowMs: Double?
    var assembledFPS: Double?
    var decodedFPS: Double?
    var submittedPerSecond: Double?
    var fps: Double?
    var genFPS: Double?
    var frameLatencyMs: Double?
    var generatedDelta: UInt64?
    var bitrateMbps: Double?
    var rttMs: Double?
    var packetLossPercent: Double?
    var receivedInWindow: UInt64?
    var lostInWindow: UInt64?
    var status: PSNativeSessionStatus?
    var media: PSMediaStatistics.Snapshot?
    var audio: PSAudioRing.Snapshot?
    var codecLabel = "—"
    var resolutionLabel = "—"
    var isPreview = false

    func ageMs(at now: UInt64) -> Double? {
        guard let sampledAtNs, now >= sampledAtNs else { return nil }
        return Double(now - sampledAtNs) / 1_000_000
    }

    func isFresh(at now: UInt64) -> Bool {
        isPreview || ageMs(at: now).map { $0 <= 3_000 } == true
    }
}

/// 两份界面与 Trace 按各自冻结的统计窗做同一套差分；呈现反馈来源随快照携带。
struct PSFramePresentationCounts {
    let epoch, originals, generated, latencyCount: UInt64
    let latencySum: Double
    let active, actualDisplay: Bool

    init(_ media: PSMediaStatistics.Snapshot) {
        epoch = media.renderEpoch; originals = media.presented; generated = media.generatedPresented
        latencyCount = media.measuredLatencyCount; latencySum = media.measuredLatencySumMs
        active = media.generationMode != nil && media.generatedInEpoch
        actualDisplay = media.presentationSource == "drawablePresented"
    }

    struct Window {
        var fps: Double?
        var genFPS: Double?
        var latencyMs: Double?
        var generatedDelta: UInt64?
    }

    func window(since old: Self?, seconds: Double?) -> Window {
        guard let old, let seconds, seconds > 0, epoch == old.epoch, originals >= old.originals,
              generated >= old.generated, latencyCount >= old.latencyCount else { return Window() }
        let delta = generated - old.generated
        var window = Window(generatedDelta: delta)
        guard actualDisplay && old.actualDisplay else { return window }
        let count = Double(originals - old.originals)
        window.fps = count / seconds
        if active { window.genFPS = (count + Double(delta)) / seconds }
        if latencyCount > old.latencyCount {
            window.latencyMs = (latencySum - old.latencySum) / Double(latencyCount - old.latencyCount)
        }
        return window
    }
}

/// 原生状态与两份本机快照在同一轮轮询汇合。展示计数独立于日志档位。
struct PSStreamMetricSampler {
    private struct Sample {
        let ns: UInt64
        let received: UInt64
        let lost: UInt64
        let bytes: UInt64?
        let assembled: UInt64?
        let decoded: UInt64
        let submitted: UInt64
        let display: PSFramePresentationCounts
        let videoExpected: Bool

        func continues(_ old: Self) -> Bool {
            received >= old.received && lost >= old.lost && decoded >= old.decoded
                && submitted >= old.submitted && display.originals >= old.display.originals
                && (bytes ?? 0) >= (old.bytes ?? 0) && (assembled ?? 0) >= (old.assembled ?? 0)
                && display.generated >= old.display.generated
                && videoExpected == old.videoExpected && ns - old.ns <= 3_000_000_000
        }
    }

    private var previous: Sample?
    private var baseline: Sample?
    private var history: [Sample] = []

    mutating func observe(_ status: PSNativeSessionStatus, media: PSMediaStatistics.Snapshot,
                          audio: PSAudioRing.Snapshot, at ns: UInt64) -> PSStreamTelemetry? {
        let current = Sample(ns: ns, received: status.receivedPackets, lost: status.lostPackets,
                             bytes: status.videoBytes, assembled: status.videoFrames, decoded: media.decoded,
                             submitted: media.submitted, display: .init(media),
                             videoExpected: status.snapshot.phase == "streaming" && !status.paused && !status.displayProhibited)
        if let previous {
            guard ns > previous.ns else { return nil }
            if !current.continues(previous) { self = Self() }
        }
        previous = current
        history.removeAll { ns - $0.ns > 5_000_000_000 }
        if history.count == 64 { history.removeFirst() }
        history.append(current)

        let old = baseline
        if let old, ns - old.ns < 1_000_000_000 { return nil }
        baseline = current
        var result = PSStreamTelemetry()
        result.sampledAtNs = ns
        result.status = status; result.media = media; result.audio = audio
        result.rttMs = status.measuredRTT
        result.codecLabel = media.codec ?? "—"
        if media.width > 0, media.height > 0 { result.resolutionLabel = "\(media.width)×\(media.height)" }
        guard let old else { return result }

        let seconds = Double(ns - old.ns) / 1_000_000_000
        result.windowMs = seconds * 1_000
        if current.videoExpected {
            result.decodedFPS = Double(current.decoded - old.decoded) / seconds
            result.submittedPerSecond = Double(current.submitted - old.submitted) / seconds
            let display = current.display.window(since: old.display, seconds: seconds)
            result.fps = display.fps; result.genFPS = display.genFPS
            result.frameLatencyMs = display.latencyMs; result.generatedDelta = display.generatedDelta
            if let frames = current.assembled, let prior = old.assembled {
                result.assembledFPS = Double(frames - prior) / seconds
            }
            if let bytes = current.bytes, let prior = old.bytes {
                result.bitrateMbps = Double(bytes - prior) * 8 / seconds / 1_000_000
            } else if status.bitrateKbps.isFinite, status.bitrateKbps >= 0 {
                result.bitrateMbps = status.bitrateKbps / 1_000
            }
        }
        if let first = history.first, first.ns < ns {
            let received = current.received - first.received
            let lost = current.lost - first.lost
            result.receivedInWindow = received; result.lostInWindow = lost
            let total = Double(received) + Double(lost)
            if total > 0 { result.packetLossPercent = Double(lost) * 100 / total }
        }
        return result
    }
}
