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
    let firstReceiveNs: UInt64
    let decodeSubmittedNs: UInt64
    let decodeCompletedNs: UInt64
    let codec: String
    let duration: Double
}

/// 有界原生统计窗口；呈现反馈与 GPU 完成分别记录。
final class PSMediaStatistics: @unchecked Sendable {
    struct Snapshot: Sendable {
        var decoded: UInt64 = 0
        var submitted: UInt64 = 0
        var presented: UInt64 = 0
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
        var fps: Double = 0
        var pendingAgeMs: Double = 0
        var inFlight: Int = 0
        var decodeQueueDepth: Int = 0
        var width: Int = 0
        var height: Int = 0
        var pixelFormat: OSType = 0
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
    private var frameTimes: [UInt64] = []

    func update(_ action: (inout Snapshot) -> Void) { lock.withLock { action(&value) } }
    func decoded(_ frame: PSDecodedVideoFrame) {
        lock.withLock {
            value.decoded += 1
            value.width = CVPixelBufferGetWidth(frame.pixelBuffer)
            value.height = CVPixelBufferGetHeight(frame.pixelBuffer)
            value.pixelFormat = CVPixelBufferGetPixelFormatType(frame.pixelBuffer)
            Self.append(Double(frame.decodeCompletedNs - min(frame.decodeCompletedNs, frame.decodeSubmittedNs)) / 1_000_000, to: &decodeTimes)
        }
    }
    func submitted(_ frame: PSDecodedVideoFrame, at now: UInt64, passes: UInt64) {
        lock.withLock {
            value.submitted += 1
            value.gpuPasses += passes
            value.pendingAgeMs = Double(now - min(now, frame.firstReceiveNs)) / 1_000_000
            Self.append(value.pendingAgeMs, to: &submissionTimes)
        }
    }
    func presented(submittedNs: UInt64, at now: UInt64) {
        lock.withLock {
            value.presented += 1
            Self.append(Double(now - min(now, submittedNs)) / 1_000_000, to: &presentationTimes)
            frameTimes.append(now)
            frameTimes.removeAll { $0 < now.saturatingSubtract(2_000_000_000) }
        }
    }
    func snapshot() -> Snapshot {
        lock.withLock {
            var result = value
            result.decodeP95Ms = Self.percentile(decodeTimes)
            result.receiveToSubmitP95Ms = Self.percentile(submissionTimes)
            result.submitToPresentP95Ms = Self.percentile(presentationTimes)
            if let first = frameTimes.first, let last = frameTimes.last, last > first {
                result.fps = Double(frameTimes.count - 1) * 1_000_000_000 / Double(last - first)
            }
            return result
        }
    }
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
