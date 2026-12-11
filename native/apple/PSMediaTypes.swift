import CoreMedia
import CoreVideo
import Foundation

/// 租约保留 Rust 缓冲；跨线程消费结束后由唯一析构释放。
final class PSNativeMediaPacket: @unchecked Sendable {
    let kind: UInt32
    let generation: UInt64
    let metadata: PSNativeMediaMetadata
    private let metadataData: Data
    private let raw: PSRCMediaPacket

    init(_ raw: PSRCMediaPacket) throws {
        self.raw = raw
        kind = raw.kind
        generation = raw.generation
        guard let pointer = raw.metadata else {
            psrc_media_packet_free(raw.lease)
            throw PSMediaError.invalidPacket
        }
        do {
            let data = Data(String(cString: pointer).utf8)
            metadataData = data
            metadata = try JSONDecoder().decode(PSNativeMediaMetadata.self, from: data)
        } catch {
            psrc_media_packet_free(raw.lease)
            throw error
        }
    }
    deinit { psrc_media_packet_free(raw.lease) }
    func withPayload<T>(_ action: (UnsafeBufferPointer<UInt8>) throws -> T) rethrows -> T {
        try action(UnsafeBufferPointer(start: raw.data, count: raw.length))
    }
    var byteCount: Int { raw.length }
    func decodeMetadata<T: Decodable>(_ type: T.Type) throws -> T {
        try JSONDecoder().decode(type, from: metadataData)
    }
}

struct PSNativeMediaMetadata: Decodable, Sendable {
    var profile: Int?
    var width: Int?
    var height: Int?
    var codec: String?
    var fps: Int?
    var frame: UInt16?
    var independent: Bool?
    var firstReceiveNs: UInt64?
    var lastReceiveNs: UInt64?
    var receivedNs: UInt64?
    var enqueuedNs: UInt64?
    var recovered: Int?
    var audioCodec: Int?
    var fecRecovered: Bool?
    var channels: Int?
    var bits: Int?
    var rate: Int?
    var frameSamples: Int?
    var samples: Int?
    var pcmFormat: String?
    var layout: UInt32?
    var rawPCM: Bool?
    var concealment: Bool?
    var lostEnd: UInt16?
    var event: String?
    var reason: String?
    var message: String?
    var text: String?
    var muted: Bool?
    var prohibited: Bool?
}

enum PSMediaError: Error {
    case invalidPacket
    case formatUnavailable
    case hardwareDecode(OSStatus)
    case decoderUnavailable(OSStatus)
    case metalUnavailable
    case decoderBackpressure
}

struct PSDecodedVideoFrame: @unchecked Sendable {
    let pixelBuffer: CVPixelBuffer
    let format: CMVideoFormatDescription
    let generation: UInt64
    let frame: UInt16
    let sequence: UInt64
    let measuredFirstReceiveNs: UInt64?
    var firstReceiveNs: UInt64 { measuredFirstReceiveNs ?? decodeSubmittedNs }
    let decodeSubmittedNs: UInt64
    let decodeCompletedNs: UInt64
    let codec: String
    let duration: Double
}

/// 有界原生统计窗口；呈现反馈与 GPU 完成分别记录。
final class PSMediaStatistics: @unchecked Sendable {
    struct Snapshot: Equatable, Sendable {
        var decoded: UInt64 = 0
        var submitted: UInt64 = 0
        var presented: UInt64 = 0
        var renderEpoch: UInt64 = 0
        var generatedPresented: UInt64 = 0
        var generatedInEpoch = false
        var generationPreference: String?
        var generationLastSkip: String?
        var generationMode: String?
        var generationWorkWidth: Int?
        var generationWorkHeight: Int?
        var generatedMetalFXReduced = false
        var flowGPUP95Ms: Double?
        var sceneCut: UInt64 = 0
        var generationExpired: UInt64 = 0
        var sourceGap: UInt64 = 0
        var phaseAheadReanchor: UInt64 = 0
        var phaseBehindReanchor: UInt64 = 0
        var generationPressureSkips: UInt64 = 0
        var generationFailures: UInt64 = 0
        var measuredLatencyCount: UInt64 = 0
        var measuredLatencySumMs = 0.0
        var decoderRejected: UInt64 = 0
        var decoderDropped: UInt64 = 0
        var staleFrames: UInt64 = 0
        var candidateReplaced: UInt64 = 0
        var compressedInputCopies: UInt64 = 0
        var cpuPixelCopies: UInt64 = 0
        var gpuPasses: UInt64 = 0
        var decodeP95Ms: Double = 0
        var receiveToSubmitP95Ms: Double = 0
        var submitToPresentP95Ms: Double = 0
        var drawableWaitP95Ms: Double?
        var gpuExecutionP95Ms: Double?
        var lastGPUTimeNs: UInt64?
        var fps: Double = 0
        var pendingAgeMs: Double = 0
        var inFlight: Int = 0
        var decodeQueueDepth: Int = 0
        var width: Int = 0
        var height: Int = 0
        var pixelFormat: OSType = 0
        var codec: String?
        var outputWidth = 0
        var outputHeight = 0
        var metalFXActive: Bool?
        var lastDecodeNs: UInt64?
        var lastSubmitNs: UInt64?
        var lastTimedSubmitNs: UInt64?
        var lastPresentNs: UInt64?
        var localLatencyMeanMs: Double?
        var localLatencyP95Ms: Double?
        var localLatencySamples = 0
        var presentationSource: String = "drawablePresented"
        var displayTicks: UInt64 = 0
        var cadenceSource: String = "none"
        var drawableUnavailable: UInt64 = 0
    }
    private let lock = NSLock()
    private var value = Snapshot()
    private var decodeTimes: [Double] = []
    private var submissionTimes: [Double] = []
    private var presentationTimes: [Double] = []
    private var drawableWaits: [Double] = []
    private var gpuTimes: [Double] = []
    private var flowTimes: [Double] = []
    private var frameTimes: [UInt64] = []
    private var localLatencies: [(at: UInt64, ms: Double)] = []
    private var activeGeneration: UInt64?
    private var activeRenderEpoch: UInt64 = 0

    typealias FrameObserver = @Sendable (_ stage: String, _ generation: UInt64, _ sequence: UInt64, _ count: UInt64, _ atNs: UInt64, _ durationMs: Double?) -> Void
    private let observer: FrameObserver?
    init(observer: FrameObserver? = nil) { self.observer = observer }

    func update(_ action: (inout Snapshot) -> Void) { lock.withLock { action(&value) } }
    func beginGeneration(_ generation: UInt64) {
        lock.withLock {
            activeGeneration = generation
            decodeTimes.removeAll(keepingCapacity: true)
            value.lastDecodeNs = nil
            value.width = 0; value.height = 0; value.pixelFormat = 0; value.codec = nil
        }
    }
    func beginRenderEpoch(_ epoch: UInt64) {
        lock.withLock {
            activeRenderEpoch = epoch
            value.renderEpoch = epoch
            value.generatedInEpoch = false
            flowTimes.removeAll(keepingCapacity: true)
            submissionTimes.removeAll(keepingCapacity: true)
            presentationTimes.removeAll(keepingCapacity: true)
            drawableWaits.removeAll(keepingCapacity: true)
            gpuTimes.removeAll(keepingCapacity: true)
            frameTimes.removeAll(keepingCapacity: true)
            localLatencies.removeAll(keepingCapacity: true)
            value.lastSubmitNs = nil; value.lastTimedSubmitNs = nil; value.lastPresentNs = nil
            value.lastGPUTimeNs = nil
            value.outputWidth = 0; value.outputHeight = 0; value.metalFXActive = nil
        }
    }
    func decoded(_ frame: PSDecodedVideoFrame) {
        let count: UInt64? = lock.withLock {
            guard activeGeneration == nil || activeGeneration == frame.generation else { return nil }
            value.decoded += 1
            value.width = CVPixelBufferGetWidth(frame.pixelBuffer)
            value.height = CVPixelBufferGetHeight(frame.pixelBuffer)
            value.pixelFormat = CVPixelBufferGetPixelFormatType(frame.pixelBuffer)
            switch CMFormatDescriptionGetMediaSubType(frame.format) {
            case kCMVideoCodecType_H264: value.codec = "H.264"
            case kCMVideoCodecType_HEVC: value.codec = "HEVC"
            default: value.codec = nil
            }
            value.lastDecodeNs = frame.decodeCompletedNs
            Self.append(Double(frame.decodeCompletedNs - min(frame.decodeCompletedNs, frame.decodeSubmittedNs)) / 1_000_000, to: &decodeTimes)
            return value.decoded
        }
        if let count { observer?("videoDecoded", frame.generation, frame.sequence, count, frame.decodeCompletedNs, nil) }
    }
    func submitted(_ frame: PSDecodedVideoFrame, at now: UInt64, passes: UInt64, epoch: UInt64,
                   width: Int, height: Int, metalFX: Bool, drawableWaitNs: UInt64) -> UInt64? {
        let waitMs = Double(drawableWaitNs) / 1_000_000
        let count: UInt64? = lock.withLock {
            guard epoch == activeRenderEpoch else { return nil }
            value.submitted += 1
            value.gpuPasses += passes
            value.outputWidth = width; value.outputHeight = height; value.metalFXActive = metalFX
            value.lastSubmitNs = now
            Self.append(waitMs, to: &drawableWaits)
            value.pendingAgeMs = Double(now - min(now, frame.firstReceiveNs)) / 1_000_000
            if let received = frame.measuredFirstReceiveNs, received <= now {
                Self.append(value.pendingAgeMs, to: &submissionTimes)
                value.lastTimedSubmitNs = now
            }
            return value.submitted
        }
        if let count { observer?("displaySubmit", frame.generation, frame.sequence, count, now, waitMs) }
        return count
    }
    func gpuCompleted(start: Double, end: Double, epoch: UInt64, frame: PSDecodedVideoFrame, submission: UInt64) {
        // GPU 起止同属 Metal 时钟，只取差值；设备未提供计时时保留缺测。
        guard start.isFinite, end.isFinite, start > 0, end > start else { return }
        let ms = (end - start) * 1_000
        let now = psrc_media_clock_ns()
        let accepted = lock.withLock {
            guard epoch == activeRenderEpoch else { return false }
            Self.append(ms, to: &gpuTimes)
            value.lastGPUTimeNs = now
            return true
        }
        if accepted { observer?("displayGPUCompleted", frame.generation, frame.sequence, submission, now, ms) }
    }
    func presented(_ frame: PSDecodedVideoFrame, submittedNs: UInt64, at now: UInt64, epoch: UInt64) {
        let count: UInt64? = lock.withLock {
            guard epoch == activeRenderEpoch else { return nil }
            value.presented += 1
            value.lastPresentNs = now
            Self.append(Double(now - min(now, submittedNs)) / 1_000_000, to: &presentationTimes)
            // 同一个已呈现原帧携带 Rust 单调时钟的首包时间；旧包缺少时间时仍可正常播放。
            if let received = frame.measuredFirstReceiveNs, received <= submittedNs, submittedNs <= now {
                if localLatencies.count == 256 { localLatencies.removeFirst() }
                let latency = Double(now - received) / 1_000_000
                localLatencies.append((now, latency))
                value.measuredLatencySumMs += latency
                value.measuredLatencyCount += 1
            }
            frameTimes.append(now)
            frameTimes.removeAll { $0 < now.saturatingSubtract(2_000_000_000) }
            return value.presented
        }
        if let count { observer?("displayPresent", frame.generation, frame.sequence, count, now, nil) }
    }
    func generatedPresented(epoch: UInt64) {
        lock.withLock {
            guard activeRenderEpoch == epoch else { return }
            value.generatedPresented += 1
            value.generatedInEpoch = true
        }
    }
    func flowCompleted(ms: Double) { lock.withLock { Self.append(ms, to: &flowTimes) } }

    // 在同一取包时刻冻结计数与窗口，排序留给统计消费者。
    struct Sample: Sendable {
        fileprivate let value: Snapshot
        fileprivate let decode, submission, presentation, drawable, gpu, flow: [Double]
        fileprivate let frames: [UInt64]
        fileprivate let latencies: [(at: UInt64, ms: Double)]

        func snapshot() -> Snapshot {
            var result = value
            if !latencies.isEmpty {
                let values = latencies.map(\.ms)
                result.localLatencySamples = values.count
                result.localLatencyMeanMs = values.reduce(0, +) / Double(values.count)
                result.localLatencyP95Ms = percentile(values)
            }
            result.flowGPUP95Ms = flow.isEmpty ? nil : percentile(flow)
            result.decodeP95Ms = percentile(decode)
            result.receiveToSubmitP95Ms = percentile(submission)
            result.submitToPresentP95Ms = percentile(presentation)
            result.drawableWaitP95Ms = drawable.isEmpty ? nil : percentile(drawable)
            result.gpuExecutionP95Ms = gpu.isEmpty ? nil : percentile(gpu)
            if let first = frames.first, let last = frames.last, last > first {
                result.fps = Double(frames.count - 1) * 1_000_000_000 / Double(last - first)
            }
            return result
        }
    }
    func sample() -> Sample {
        lock.withLock {
            let now = psrc_media_clock_ns()
            frameTimes.removeAll { $0 < now.saturatingSubtract(2_000_000_000) }
            localLatencies.removeAll { $0.at < now.saturatingSubtract(5_000_000_000) }
            return Sample(value: value, decode: decodeTimes, submission: submissionTimes, presentation: presentationTimes,
                          drawable: drawableWaits, gpu: gpuTimes, flow: flowTimes, frames: frameTimes, latencies: localLatencies)
        }
    }
    func snapshot() -> Snapshot { sample().snapshot() }
    private static func append(_ value: Double, to values: inout [Double]) {
        if values.count == 256 { values.removeFirst() }
        values.append(value)
    }
    private static func percentile(_ values: [Double]) -> Double {
        guard !values.isEmpty else { return 0 }
        let sorted = values.sorted()
        return sorted[min(sorted.count - 1, Int(Double(sorted.count - 1) * 0.95))]
    }
}
private extension UInt64 {
    func saturatingSubtract(_ value: UInt64) -> UInt64 { self - Swift.min(self, value) }
}

enum PSAnnexB {
    /// 仅转换系统解码器的长度前缀格式；参考依赖与丢失恢复继续由 Rust 管理。
    static func ranges(in bytes: UnsafeBufferPointer<UInt8>) throws -> [Range<Int>] {
        guard bytes.count > 3, bytes.count <= 16 * 1024 * 1024 else { throw PSMediaError.invalidPacket }
        var starts: [(offset: Int, payload: Int)] = []
        var index = 0
        while index + 2 < bytes.count {
            if bytes[index] == 0 && bytes[index + 1] == 0 {
                if bytes[index + 2] == 1 { starts.append((index, index + 3)); index += 3; continue }
                if index + 3 < bytes.count && bytes[index + 2] == 0 && bytes[index + 3] == 1 { starts.append((index, index + 4)); index += 4; continue }
            }
            index += 1
        }
        guard !starts.isEmpty, starts.count <= 512 else { throw PSMediaError.invalidPacket }
        return try starts.enumerated().map { item, start in
            let end = item + 1 < starts.count ? starts[item + 1].offset : bytes.count
            guard start.payload < end else { throw PSMediaError.invalidPacket }
            return start.payload..<end
        }
    }
    static func lengthPrefixed(_ bytes: UnsafeBufferPointer<UInt8>, ranges: [Range<Int>]) -> NSData {
        let result = NSMutableData(capacity: bytes.count + ranges.count * 4)!
        for range in ranges {
            var length = UInt32(range.count).bigEndian
            result.append(&length, length: 4)
            result.append(bytes.baseAddress!.advanced(by: range.lowerBound), length: range.count)
        }
        return result
    }
}
