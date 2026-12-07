import CoreMedia
import CoreVideo
import Foundation
import VideoToolbox

/// 流控维持参考链恢复；实际解码失败使用独立的连续失败预算。
struct PSVideoFailureBudget {
    private var consecutive = 0
    mutating func reset() { consecutive = 0 }
    mutating func record(_ error: Error) -> Bool {
        if let media = error as? PSMediaError {
            if case .decoderBackpressure = media { return false }
            if case .decoderUnavailable = media { return true }
        }
        consecutive += 1
        return consecutive >= 3
    }
}

/// 单执行域提交硬件解码；回调把 IOSurface-backed 缓冲交给呈现器。
final class PSVideoDecoder: @unchecked Sendable {
    private struct Profile {
        var codec: String
        var parameterSets: [Int: NSData] = [:]
        var fps: Int = 60
        var format: CMVideoFormatDescription?
    }
    private final class Context: @unchecked Sendable {
        weak var decoder: PSVideoDecoder?
        let generation: UInt64
        let decoderEpoch: UInt64
        let frame: UInt16
        let sequence: UInt64
        let firstReceiveNs: UInt64
        let submittedNs: UInt64
        let format: CMVideoFormatDescription
        let codec: String
        let fps: Int
        init(decoder: PSVideoDecoder, generation: UInt64, decoderEpoch: UInt64, frame: UInt16, sequence: UInt64, received: UInt64, format: CMVideoFormatDescription, codec: String, fps: Int) {
            self.decoder = decoder; self.generation = generation; self.frame = frame; self.sequence = sequence
            self.decoderEpoch = decoderEpoch
            firstReceiveNs = received; submittedNs = psrc_media_clock_ns(); self.format = format; self.codec = codec; self.fps = fps
        }
    }
    private let queue = DispatchQueue(label: "com.xuasir.psrc.video.decode", qos: .userInteractive)
    private let lock = NSLock()
    private var generation: UInt64 = 0
    private var decoderEpoch: UInt64 = 0
    private var inFlight: Int = 0
    private var awaitingIndependent = true
    private var failureBudget = PSVideoFailureBudget()
    private var terminated = false
    private var profiles: [Int: Profile] = [:]
    private var session: VTDecompressionSession?
    private var currentFormat: CMVideoFormatDescription?
    private var currentProfile: Int?
    private var lastFrame: UInt16?
    private var sequence: UInt64 = 0
    private let statistics: PSMediaStatistics
    private let output: @Sendable (PSDecodedVideoFrame) -> Void
    private let rejected: @Sendable (UInt16, UInt64) -> Void
    private let failure: @Sendable (Error) -> Void
    private let terminalFailure: @Sendable (UInt64, Error) -> Void

    init(statistics: PSMediaStatistics, output: @escaping @Sendable (PSDecodedVideoFrame) -> Void, rejected: @escaping @Sendable (UInt16, UInt64) -> Void, failure: @escaping @Sendable (Error) -> Void, terminalFailure: @escaping @Sendable (UInt64, Error) -> Void = { _, _ in }) {
        self.statistics = statistics; self.output = output; self.rejected = rejected; self.failure = failure
        self.terminalFailure = terminalFailure
    }
    func consume(_ packet: PSNativeMediaPacket) {
        // 调用方为媒体消费线程，主线程仅承载界面。
        queue.sync {
            do {
                guard packet.generation >= lock.withLock({ generation }) else { return }
                if packet.generation != lock.withLock({ generation }) { reset(generation: packet.generation) }
                guard !lock.withLock({ terminated }) else { return }
                if packet.kind == 2 { try configure(packet) }
                if packet.kind == 3 { try decode(packet) }
            } catch {
                handleFailure(error, frame: packet.metadata.frame, generation: packet.generation)
            }
        }
    }
    func stop() { queue.sync { reset(generation: 0) } }
    deinit {
        if let session { VTDecompressionSessionWaitForAsynchronousFrames(session); VTDecompressionSessionInvalidate(session) }
    }
    private func reset(generation: UInt64) {
        lock.withLock { self.generation = generation; decoderEpoch &+= 1; awaitingIndependent = true; failureBudget.reset(); terminated = false }
        if let session { VTDecompressionSessionWaitForAsynchronousFrames(session); VTDecompressionSessionInvalidate(session) }
        session = nil; currentFormat = nil; currentProfile = nil; lastFrame = nil; sequence = 0; profiles.removeAll()
    }
    private func configure(_ packet: PSNativeMediaPacket) throws {
        guard let index = packet.metadata.profile, (0..<8).contains(index), let codec = packet.metadata.codec,
              ["h264", "hevc", "hevcHdr"].contains(codec) else { throw PSMediaError.invalidPacket }
        var profile = Profile(codec: codec, fps: packet.metadata.fps ?? profiles[index]?.fps ?? 60)
        guard (1...240).contains(profile.fps) else { throw PSMediaError.invalidPacket }
        try packet.withPayload { bytes in
            for range in try PSAnnexB.ranges(in: bytes) { saveParameter(bytes, range: range, profile: &profile) }
        }
        if let existing = profiles[index], existing.codec == profile.codec && existing.parameterSets == profile.parameterSets {
            profile.fps = packet.metadata.fps ?? existing.fps
            profile.format = existing.format
        }
        profiles[index] = profile
    }
    private func saveParameter(_ bytes: UnsafeBufferPointer<UInt8>, range: Range<Int>, profile: inout Profile) {
        let type = profile.codec == "h264" ? Int(bytes[range.lowerBound] & 0x1f) : Int((bytes[range.lowerBound] >> 1) & 0x3f)
        let wanted = profile.codec == "h264" ? [7, 8] : [32, 33, 34]
        if wanted.contains(type) {
            let parameter = NSData(bytes: bytes.baseAddress!.advanced(by: range.lowerBound), length: range.count)
            if profile.parameterSets[type] != parameter {
                profile.parameterSets[type] = parameter
                profile.format = nil
            }
        }
    }
    private func decode(_ packet: PSNativeMediaPacket) throws {
        guard let index = packet.metadata.profile, var profile = profiles[index], let frame = packet.metadata.frame else { throw PSMediaError.formatUnavailable }
        // 先丢弃重复/旧网络帧，保持参考链并省去 Annex-B 转换和格式创建。
        let delta = lastFrame.map { frame &- $0 } ?? 0
        guard lastFrame == nil || delta > 0 && delta < 0x8000 else { return }
        let independent = packet.metadata.independent == true
        if lock.withLock({ awaitingIndependent }) && !independent { return }
        guard lock.withLock({ inFlight < 8 }) else { throw PSMediaError.decoderBackpressure }
        let bytes = try packet.withPayload { bytes -> NSData in
            let ranges = try PSAnnexB.ranges(in: bytes)
            for range in ranges { saveParameter(bytes, range: range, profile: &profile) }
            return PSAnnexB.lengthPrefixed(bytes, ranges: ranges)
        }
        // 格式随实际参数集失效；持续视频复用同一个系统格式描述。
        if profile.format == nil { profile.format = try makeFormat(profile) }
        profiles[index] = profile
        guard let format = profile.format else { throw PSMediaError.formatUnavailable }
        if currentProfile != index || currentFormat.map({ $0 !== format && !CMFormatDescriptionEqual($0, otherFormatDescription: format) }) ?? true {
            guard independent else { throw PSMediaError.formatUnavailable }
            try createSession(format: format, profile: profile)
            currentProfile = index
        }
        guard let session, let currentFormat else { throw PSMediaError.formatUnavailable }
        let nextSequence = sequence + UInt64(delta)
        let block = try makeBlock(bytes)
        var timing = CMSampleTimingInfo(duration: CMTime(value: 1, timescale: CMTimeScale(profile.fps)), presentationTimeStamp: CMTime(value: Int64(nextSequence), timescale: CMTimeScale(profile.fps)), decodeTimeStamp: .invalid)
        var size = bytes.length
        var sample: CMSampleBuffer?
        let sampleStatus = CMSampleBufferCreateReady(allocator: kCFAllocatorDefault, dataBuffer: block, formatDescription: currentFormat, sampleCount: 1, sampleTimingEntryCount: 1, sampleTimingArray: &timing, sampleSizeEntryCount: 1, sampleSizeArray: &size, sampleBufferOut: &sample)
        guard sampleStatus == noErr, let sample else { throw PSMediaError.hardwareDecode(sampleStatus) }
        // 构造 sample 期间回调可要求 IDR；提交点再次检查参考链门控。
        let epoch: UInt64? = lock.withLock {
            guard generation == packet.generation, !terminated, !awaitingIndependent || independent else { return nil }
            inFlight += 1; awaitingIndependent = false
            return decoderEpoch
        }
        guard let epoch else { return }
        let context = Context(decoder: self, generation: packet.generation, decoderEpoch: epoch, frame: frame, sequence: nextSequence, received: packet.metadata.firstReceiveNs ?? psrc_media_clock_ns(), format: currentFormat, codec: profile.codec, fps: profile.fps)
        let pointer = Unmanaged.passRetained(context).toOpaque()
        statistics.update { $0.compressedInputCopies += 1; $0.decodeQueueDepth = lock.withLock { inFlight } }
        var flags = VTDecodeInfoFlags()
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [._EnableAsynchronousDecompression, ._1xRealTimePlayback], frameRefcon: pointer, infoFlagsOut: &flags)
        if status != noErr {
            Unmanaged<Context>.fromOpaque(pointer).release()
            lock.withLock { inFlight -= 1 }
            throw PSMediaError.hardwareDecode(status)
        }
        lastFrame = frame; sequence = nextSequence
    }
    private func makeFormat(_ profile: Profile) throws -> CMVideoFormatDescription {
        let types = profile.codec == "h264" ? [7, 8] : [32, 33, 34]
        let parameters = types.compactMap { profile.parameterSets[$0] }
        guard parameters.count == types.count else { throw PSMediaError.formatUnavailable }
        let pointers = parameters.map { $0.bytes.assumingMemoryBound(to: UInt8.self) }
        let sizes = parameters.map(\.length)
        var format: CMVideoFormatDescription?
        let status = pointers.withUnsafeBufferPointer { pointers in
            sizes.withUnsafeBufferPointer { sizes in
                if profile.codec == "h264" {
                    return CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: kCFAllocatorDefault, parameterSetCount: parameters.count, parameterSetPointers: pointers.baseAddress!, parameterSetSizes: sizes.baseAddress!, nalUnitHeaderLength: 4, formatDescriptionOut: &format)
                }
                return CMVideoFormatDescriptionCreateFromHEVCParameterSets(allocator: kCFAllocatorDefault, parameterSetCount: parameters.count, parameterSetPointers: pointers.baseAddress!, parameterSetSizes: sizes.baseAddress!, nalUnitHeaderLength: 4, extensions: nil, formatDescriptionOut: &format)
            }
        }
        withExtendedLifetime(parameters) {}
        guard status == noErr, let format else { throw PSMediaError.hardwareDecode(status) }
        return format
    }
    private func createSession(format: CMVideoFormatDescription, profile: Profile) throws {
        lock.withLock { decoderEpoch &+= 1 }
        if let session { VTDecompressionSessionWaitForAsynchronousFrames(session); VTDecompressionSessionInvalidate(session) }
        session = nil
        let fullRange = (CMFormatDescriptionGetExtension(format, extensionKey: kCMFormatDescriptionExtension_FullRangeVideo) as? Bool) == true
        let depth = (CMFormatDescriptionGetExtension(format, extensionKey: kCMFormatDescriptionExtension_BitsPerComponent) as? NSNumber)?.intValue ?? (profile.codec == "h264" ? 8 : 10)
        let pixelFormat: OSType = depth > 8
            ? (fullRange ? kCVPixelFormatType_420YpCbCr10BiPlanarFullRange : kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange)
            : (fullRange ? kCVPixelFormatType_420YpCbCr8BiPlanarFullRange : kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
        let attributes: [CFString: Any] = [kCVPixelBufferPixelFormatTypeKey: pixelFormat, kCVPixelBufferMetalCompatibilityKey: true, kCVPixelBufferIOSurfacePropertiesKey: [:] as [String: Any]]
#if targetEnvironment(simulator)
        let specification: [CFString: Any] = [kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: false]
#else
        let specification: [CFString: Any] = [kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: true, kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder: true]
#endif
        var callback = VTDecompressionOutputCallbackRecord(decompressionOutputCallback: { _, refcon, status, flags, imageBuffer, _, _ in
            guard let refcon else { return }
            let context = Unmanaged<Context>.fromOpaque(refcon).takeRetainedValue()
            context.decoder?.complete(context, status: status, flags: flags, buffer: imageBuffer)
        }, decompressionOutputRefCon: nil)
        let status = VTDecompressionSessionCreate(allocator: kCFAllocatorDefault, formatDescription: format, decoderSpecification: specification as CFDictionary, imageBufferAttributes: attributes as CFDictionary, outputCallback: &callback, decompressionSessionOut: &session)
        guard status == noErr, let session else { throw PSMediaError.decoderUnavailable(status) }
        let realTime = VTSessionSetProperty(session, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        guard realTime == noErr else { VTDecompressionSessionInvalidate(session); self.session = nil; throw PSMediaError.decoderUnavailable(realTime) }
        currentFormat = format
    }
    private func makeBlock(_ bytes: NSData) throws -> CMBlockBuffer {
        let retained = Unmanaged.passRetained(bytes)
        var source = CMBlockBufferCustomBlockSource(version: UInt32(kCMBlockBufferCustomBlockSourceVersion), AllocateBlock: nil, FreeBlock: { refcon, _, _ in
            if let refcon { Unmanaged<NSData>.fromOpaque(refcon).release() }
        }, refCon: retained.toOpaque())
        var block: CMBlockBuffer?
        let status = CMBlockBufferCreateWithMemoryBlock(allocator: kCFAllocatorDefault, memoryBlock: UnsafeMutableRawPointer(mutating: bytes.bytes), blockLength: bytes.length, blockAllocator: nil, customBlockSource: &source, offsetToData: 0, dataLength: bytes.length, flags: 0, blockBufferOut: &block)
        guard status == noErr, let block else { retained.release(); throw PSMediaError.hardwareDecode(status) }
        return block
    }
    private func complete(_ context: Context, status: OSStatus, flags: VTDecodeInfoFlags, buffer: CVPixelBuffer?) {
        let dropped = status == noErr && flags.contains(.frameDropped)
        let validBuffer = buffer.map { CVPixelBufferGetIOSurface($0) != nil } ?? false
        let current = lock.withLock {
            inFlight -= 1
            guard context.generation == generation, context.decoderEpoch == decoderEpoch, !terminated else { return false }
            if status == noErr && (dropped || validBuffer) { failureBudget.reset() }
            return true
        }
        statistics.update { $0.decodeQueueDepth = lock.withLock { inFlight } }
        guard current else { return }
        // VideoToolbox 的正常丢帧仍完成解码请求，保留压缩参考链并释放回调租约。
        if dropped { statistics.update { $0.decoderDropped += 1 }; return }
        guard status == noErr, let buffer, CVPixelBufferGetIOSurface(buffer) != nil else {
            handleFailure(PSMediaError.hardwareDecode(status), frame: context.frame, generation: context.generation, epoch: context.decoderEpoch)
            return
        }
        let frame = PSDecodedVideoFrame(pixelBuffer: buffer, format: context.format, generation: context.generation, frame: context.frame, sequence: context.sequence, firstReceiveNs: context.firstReceiveNs, decodeSubmittedNs: context.submittedNs, decodeCompletedNs: psrc_media_clock_ns(), codec: context.codec, duration: 1 / Double(context.fps))
        statistics.decoded(frame)
        output(frame)
    }
    private func handleFailure(_ error: Error, frame: UInt16?, generation: UInt64, epoch: UInt64? = nil) {
        let shouldTerminate: Bool? = lock.withLock {
            guard generation == self.generation, !terminated, epoch == nil || epoch == decoderEpoch else { return nil }
            let terminal = failureBudget.record(error)
            if frame != nil { awaitingIndependent = true; decoderEpoch &+= 1 }
            if terminal { terminated = true }
            return terminal
        }
        guard let shouldTerminate else { return }
        if let frame {
            statistics.update { $0.decoderRejected += 1 }
            rejected(frame, generation)
        }
        failure(error)
        // 硬件能力失败立即终结；损坏码流允许三个独立帧恢复尝试。
        if shouldTerminate { terminalFailure(generation, error) }
    }
}
