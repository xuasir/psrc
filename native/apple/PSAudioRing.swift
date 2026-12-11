@preconcurrency import AVFoundation
import Foundation

/// 有界 PCM 环形缓冲；渲染回调只读预分配内存，欠载后重新预填充。
final class PSAudioRing: @unchecked Sendable {
    struct Snapshot: Equatable, Sendable {
        var playedFrames: UInt64 = 0
        var underruns: UInt64 = 0
        var droppedFrames: UInt64 = 0
        var queuedMs: Double = 0
    }
    private let lock = NSLock()
    private var samples: [Float] = []
    private var channels = 2
    private var rate = 48000
    private var targetFrames = 1152
    private var capacity = 4096
    private var readIndex = 0
    private var count = 0
    private var primed = false
    private var value = Snapshot()

    func configure(rate: Int, channels: Int, bufferMs: Int) {
        lock.withLock {
            self.rate = rate; self.channels = channels
            targetFrames = max(1, rate * min(200, max(5, bufferMs)) / 1000)
            capacity = max(targetFrames * 3, rate / 10)
            samples = Array(repeating: 0, count: capacity * channels)
            readIndex = 0; count = 0; primed = false
        }
    }
    func flush() { lock.withLock { readIndex = 0; count = 0; primed = false } }
    func append(_ packet: PSNativeMediaPacket) throws {
        guard let frames = packet.metadata.samples, let packetChannels = packet.metadata.channels,
              frames > 0, packet.byteCount == frames * packetChannels * 4 else { throw PSMediaError.invalidPacket }
        try packet.withPayload { bytes in
            try lock.withLock {
                guard packetChannels == channels, packet.metadata.rate == rate, !samples.isEmpty else { throw PSMediaError.invalidPacket }
                // 积压超出低延迟水位时丢弃最老 PCM，随后保持连续播放。
                let highWater = min(capacity, targetFrames + rate / 25)
                let discard = max(0, count + frames - highWater)
                let existing = min(discard, count)
                readIndex = (readIndex + existing) % capacity; count -= existing
                value.droppedFrames += UInt64(existing)
                let incomingSkip = min(frames, discard - existing)
                value.droppedFrames += UInt64(incomingSkip)
                for frame in incomingSkip..<frames {
                    let write = (readIndex + count) % capacity
                    for channel in 0..<channels {
                        let offset = (frame * channels + channel) * 4
                        let bits = UInt32(bytes[offset]) | UInt32(bytes[offset + 1]) << 8 | UInt32(bytes[offset + 2]) << 16 | UInt32(bytes[offset + 3]) << 24
                        let sample = Float(bitPattern: bits)
                        samples[write * channels + channel] = sample.isFinite ? sample : 0
                    }
                    count += 1
                }
            }
        }
    }
    func render(frames: Int, buffers: UnsafeMutablePointer<AudioBufferList>) {
        let list = UnsafeMutableAudioBufferListPointer(buffers)
        lock.withLock {
            if !primed && count >= targetFrames { primed = true }
            let available = primed ? min(count, frames) : 0
            for channel in 0..<list.count {
                guard let pointer = list[channel].mData?.assumingMemoryBound(to: Float.self) else { continue }
                for frame in 0..<frames {
                    pointer[frame] = frame < available && channel < channels ? samples[((readIndex + frame) % capacity) * channels + channel] : 0
                }
            }
            readIndex = (readIndex + available) % capacity; count -= available
            value.playedFrames += UInt64(available)
            if available < frames && primed { value.underruns += 1; primed = false }
        }
    }
    func snapshot() -> Snapshot {
        lock.withLock { var result = value; result.queuedMs = Double(count) * 1000 / Double(rate); return result }
    }
}

