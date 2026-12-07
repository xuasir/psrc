@preconcurrency import AppKit
import Foundation

/// 回调锁覆盖一次外部调用；关闭后 Rust 可以安全回收 context。
private final class PSAppleCallbacks: @unchecked Sendable {
    private let lock = NSLock()
    private var active = true
    private let context: UnsafeMutableRawPointer?
    private let event: PSRCAppleMediaCallback?
    private let microphone: PSRCAppleMicrophoneCallback?
    init(context: UnsafeMutableRawPointer?, event: PSRCAppleMediaCallback?, microphone: PSRCAppleMicrophoneCallback?) {
        self.context = context; self.event = event; self.microphone = microphone
    }
    func emit(_ kind: UInt32, generation: UInt64 = 0, frame: UInt16 = 0, message: String = "") {
        lock.withLock { if active { message.withCString { event?(context, kind, generation, frame, $0) } } }
    }
    func send(_ pcm: UnsafeBufferPointer<Float>) -> Int32 {
        lock.withLock { active ? (microphone?(context, pcm.baseAddress, pcm.count) ?? -1) : -1 }
    }
    func close() { lock.withLock { active = false } }
}

private final class PSAppleMedia: @unchecked Sendable {
    let statistics = PSMediaStatistics()
    let callbacks: PSAppleCallbacks
    let decoder: PSVideoDecoder
    let renderer: PSMetalRenderer
    let audio: PSNativeAudio
    private let lock = NSLock()
    private var generation: UInt64 = 0
    private var paused = false
    private var displayProhibited = false
    private let avMode: UInt32
    @MainActor private var view: PSAppleViewport?

    @MainActor init(window: NSWindow?, library: Data, settings: PSRCAppleMediaSettings, callbacks: PSAppleCallbacks) throws {
        let renderSettings = try Self.renderSettings(settings)
        self.callbacks = callbacks; avMode = settings.av_mode
        let statistics = statistics
        let renderer = try PSMetalRenderer(statistics: statistics, libraryData: library, failure: { generation, error in
            callbacks.emit(4, generation: generation, message: "render: \(error)")
        }, presented: { generation in callbacks.emit(1, generation: generation) })
        self.renderer = renderer
        decoder = PSVideoDecoder(statistics: statistics, output: { renderer.enqueue($0) }, rejected: { frame, generation in
            callbacks.emit(2, generation: generation, frame: frame)
        }, failure: { error in callbacks.emit(3, message: "decode: \(error)") }, terminalFailure: { generation, error in
            callbacks.emit(4, generation: generation, message: "decode: \(error)")
        })
        audio = PSNativeAudio(settings: .init(audioBufferMs: Int(settings.audio_buffer_ms), voiceProcessingEnabled: settings.voice_processing != 0), sendMicrophone: { pcm, _ in callbacks.send(pcm) }, warning: { callbacks.emit(3, message: $0) }, microphoneState: { callbacks.emit(5, frame: $0 ? 1 : 0) })
        if let window, let container = window.contentView {
            let view = PSAppleViewport(renderer: renderer, settings: renderSettings, frame: container.bounds, warning: { callbacks.emit(3, message: $0) })
            self.view = view
            container.addSubview(view)
            do { try view.start() } catch {
                callbacks.close(); decoder.stop(); audio.stop()
                view.stop(); view.removeFromSuperview(); self.view = nil
                throw error
            }
        } else { renderer.configure(renderSettings) }
    }
    private static func renderSettings(_ value: PSRCAppleMediaSettings) throws -> PSMetalRenderer.Settings {
        guard value.aspect < 4, value.preset < 4, value.tone_mapping < 2, value.av_mode < 3,
              value.sharpening.isFinite, (0...1).contains(value.sharpening), (5...200).contains(value.audio_buffer_ms) else { throw PSMediaError.invalidPacket }
        return .init(aspect: [.fit, .fill, .stretch, .zoom][Int(value.aspect)], preset: [.fast, .balanced, .highQuality, .metalFX][Int(value.preset)], displayP3: value.display_p3 != 0, sharpening: value.sharpening, toneMapping: value.tone_mapping == 0 ? .automatic : .sdr)
    }
    @MainActor func configure(_ settings: PSRCAppleMediaSettings) throws {
        let render = try Self.renderSettings(settings)
        // 音视频协议模式属于建连参数；现场配置消费音频和呈现参数。
        guard settings.av_mode == avMode else { throw PSMediaError.invalidPacket }
        try audio.configure(.init(audioBufferMs: Int(settings.audio_buffer_ms), voiceProcessingEnabled: settings.voice_processing != 0))
        if let view { view.configure(render) } else { renderer.configure(render) }
    }
    func configureAudio(volume: Double, muted: Bool, output: String, input: String) throws {
        try audio.configurePlayback(volume: volume, muted: muted, output: output, input: input)
    }
    func consume(_ packet: PSNativeMediaPacket) {
        lock.withLock {
            guard !paused, packet.generation >= generation else { return }
            if packet.generation != generation {
                generation = packet.generation
                decoder.stop(); renderer.reset(generation: generation); audio.reset(generation: generation)
            }
            switch packet.kind {
            case 2, 3: if avMode != 2 { decoder.consume(packet) }
            case 4, 5: if avMode != 1 { audio.consume(packet) }
            default: break
            }
        }
    }
    func pause(_ paused: Bool) {
        lock.withLock {
            self.paused = paused
            renderer.setAcceptsFrames(!paused && !displayProhibited)
            if paused { decoder.stop(); renderer.reset(generation: 0); audio.pause(); generation = 0 }
            else { audio.resume() }
        }
    }
    func prohibitDisplay(_ prohibited: Bool) {
        lock.withLock {
            displayProhibited = prohibited
            renderer.setAcceptsFrames(!paused && !prohibited)
            renderer.reset(generation: prohibited ? 0 : generation)
        }
    }
    @MainActor func detach() { view?.stop(); view?.removeFromSuperview(); view = nil; renderer.detach() }
    func close() {
        callbacks.close()
        decoder.stop(); audio.stop()
        // 视图清理回到主线程，媒体资源等待留在调用方的执行域。
        if Thread.isMainThread { MainActor.assumeIsolated { detach() } }
        else { DispatchQueue.main.async { [self] in detach() } }
    }
    func snapshot() -> PSRCAppleMediaStatistics {
        let video = statistics.snapshot(), sound = audio.ring.snapshot()
        let lifecycle = audio.lifecycleSnapshot
        var result = PSRCAppleMediaStatistics()
        result.generation = lock.withLock { generation }
        result.decoded = video.decoded; result.submitted = video.submitted; result.presented = video.presented
        result.rejected = video.decoderRejected; result.stale = video.staleFrames; result.replaced = video.candidateReplaced
        result.compressed_copies = video.compressedInputCopies; result.cpu_pixel_copies = video.cpuPixelCopies; result.gpu_passes = video.gpuPasses
        result.audio_played_frames = sound.playedFrames; result.audio_underruns = sound.underruns; result.audio_dropped_frames = sound.droppedFrames
        result.decode_p95_ms = video.decodeP95Ms; result.receive_submit_p95_ms = video.receiveToSubmitP95Ms; result.submit_present_p95_ms = video.submitToPresentP95Ms
        result.fps = video.fps; result.audio_queued_ms = sound.queuedMs
        result.width = UInt32(video.width); result.height = UInt32(video.height); result.pixel_format = video.pixelFormat
        result.decode_queue = UInt32(video.decodeQueueDepth); result.gpu_in_flight = UInt32(video.inFlight)
        result.display_ticks = video.displayTicks
        result.cadence_source = video.cadenceSource == "CVDisplayLink" ? 1 : (video.cadenceSource == "sourceTimer" ? 2 : 0)
        result.drawable_unavailable = video.drawableUnavailable
        result.audio_epoch = lifecycle.epoch
        result.audio_buffer_ms = UInt32(lifecycle.audioBufferMs)
        result.voice_processing = lifecycle.voiceProcessing ? 1 : 0
        result.av_mode = avMode
        result.audio_running = lifecycle.running ? 1 : 0
        return result
    }
}

@_cdecl("psrc_apple_media_create")
func appleMediaCreate(_ window: UnsafeMutableRawPointer?, _ library: UnsafePointer<UInt8>?, _ length: Int, _ settings: UnsafePointer<PSRCAppleMediaSettings>?, _ event: PSRCAppleMediaCallback?, _ microphone: PSRCAppleMicrophoneCallback?, _ context: UnsafeMutableRawPointer?, _ output: UnsafeMutablePointer<UnsafeMutableRawPointer?>?, _ error: UnsafeMutablePointer<CChar>?, _ errorCapacity: Int) -> Int32 {
    guard Thread.isMainThread, let library, length > 0, let settings, let output else { return -1 }
    output.pointee = nil
    let windowAddress = window.map { UInt(bitPattern: $0) }
    let libraryData = Data(bytes: library, count: length)
    let configuration = settings.pointee
    let callbacks = PSAppleCallbacks(context: context, event: event, microphone: microphone)
    do {
        let value = try MainActor.assumeIsolated {
            try PSAppleMedia(window: windowAddress.flatMap(UnsafeMutableRawPointer.init(bitPattern:)).map { Unmanaged<NSWindow>.fromOpaque($0).takeUnretainedValue() }, library: libraryData, settings: configuration, callbacks: callbacks)
        }
        output.pointee = Unmanaged.passRetained(value).toOpaque()
        return 0
    } catch let failure {
        if let error, errorCapacity > 0 {
            let bytes = Array(String(describing: failure).utf8.prefix(errorCapacity - 1))
            for (index, value) in bytes.enumerated() { error[index] = CChar(bitPattern: value) }
            error[bytes.count] = 0
        }
        return -1
    }
}

private func media(_ pointer: UnsafeMutableRawPointer) -> PSAppleMedia { Unmanaged<PSAppleMedia>.fromOpaque(pointer).takeUnretainedValue() }

@_cdecl("psrc_apple_media_push")
func appleMediaPush(_ handle: UnsafeMutableRawPointer?, _ raw: UnsafePointer<PSRCMediaPacket>?) {
    guard let raw else { return }
    guard let handle else { psrc_media_packet_free(raw.pointee.lease); return }
    do { media(handle).consume(try PSNativeMediaPacket(raw.pointee)) }
    catch { media(handle).callbacks.emit(4, generation: raw.pointee.generation, message: "media_packet: \(error)") }
}
@_cdecl("psrc_apple_media_configure")
func appleMediaConfigure(_ handle: UnsafeMutableRawPointer?, _ settings: UnsafePointer<PSRCAppleMediaSettings>?) -> Int32 {
    guard Thread.isMainThread, let handle, let settings else { return -1 }
    let value = media(handle), configuration = settings.pointee
    do { try MainActor.assumeIsolated { try value.configure(configuration) }; return 0 } catch { return -1 }
}

@_cdecl("psrc_apple_media_audio")
func appleMediaAudio(_ handle: UnsafeMutableRawPointer?, _ volume: Double, _ muted: Int32, _ output: UnsafePointer<CChar>?, _ input: UnsafePointer<CChar>?) -> Int32 {
    guard let handle, let output, let input else { return -1 }
    do { try media(handle).configureAudio(volume: volume, muted: muted != 0, output: String(cString: output), input: String(cString: input)); return 0 }
    catch { return -1 }
}
@_cdecl("psrc_apple_media_pause")
func appleMediaPause(_ handle: UnsafeMutableRawPointer?, _ paused: Int32) { if let handle { media(handle).pause(paused != 0) } }
@_cdecl("psrc_apple_media_display")
func appleMediaDisplay(_ handle: UnsafeMutableRawPointer?, _ prohibited: Int32) { if let handle { media(handle).prohibitDisplay(prohibited != 0) } }
@_cdecl("psrc_apple_media_microphone")
func appleMediaMicrophone(_ handle: UnsafeMutableRawPointer?, _ muted: Int32) {
    guard let handle else { return }
    let value = media(handle)
    value.audio.requestMicrophoneMuted(muted != 0)
}
@_cdecl("psrc_apple_media_statistics")
func appleMediaStatistics(_ handle: UnsafeMutableRawPointer?, _ output: UnsafeMutablePointer<PSRCAppleMediaStatistics>?) { if let handle, let output { output.pointee = media(handle).snapshot() } }
@_cdecl("psrc_apple_media_detach")
func appleMediaDetach(_ handle: UnsafeMutableRawPointer?) {
    guard Thread.isMainThread, let handle else { return }
    let value = media(handle)
    MainActor.assumeIsolated { value.detach() }
}
@_cdecl("psrc_apple_media_destroy")
func appleMediaDestroy(_ handle: UnsafeMutableRawPointer?) { if let handle { Unmanaged<PSAppleMedia>.fromOpaque(handle).takeRetainedValue().close() } }
