import AppKit
@preconcurrency import AVFoundation
import Foundation

/// 验收专用窗口，仅在 apple-smoke feature 下编译。
@MainActor private var smokeWindow: NSWindow?

@_cdecl("psrc_apple_smoke_window")
func appleSmokeWindow() -> UnsafeMutableRawPointer? {
    guard Thread.isMainThread else { return nil }
    let address = MainActor.assumeIsolated {
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        app.finishLaunching()
        let window = NSWindow(contentRect: NSRect(x: 80, y: 80, width: 256, height: 144), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.title = "PSRC 媒体冒烟"
        window.isReleasedWhenClosed = false
        window.center()
        window.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        smokeWindow = window
        return UInt(bitPattern: Unmanaged.passUnretained(window).toOpaque())
    }
    return UnsafeMutableRawPointer(bitPattern: address)
}
@_cdecl("psrc_apple_smoke_run")
func appleSmokeRun() {
    guard Thread.isMainThread else { return }
    MainActor.assumeIsolated { NSApp.run() }
}
@_cdecl("psrc_apple_smoke_finish")
func appleSmokeFinish() {
    DispatchQueue.main.async {
        NSApp.stop(nil)
        if let event = NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0) { NSApp.postEvent(event, atStart: false) }
    }
}
@_cdecl("psrc_apple_smoke_resize")
func appleSmokeResize() {
    if Thread.isMainThread { MainActor.assumeIsolated { smokeWindow?.setContentSize(NSSize(width: 320, height: 180)) } }
    else { DispatchQueue.main.sync { smokeWindow?.setContentSize(NSSize(width: 320, height: 180)) } }
}
@_cdecl("psrc_apple_smoke_close")
func appleSmokeClose() {
    guard Thread.isMainThread else { return }
    MainActor.assumeIsolated { smokeWindow?.close(); smokeWindow = nil }
}

private final class SmokeEvents: @unchecked Sendable {
    private let lock = NSLock()
    private var failures: [UInt64] = []
    private var warnings: [String] = []
    func failed(_ generation: UInt64) { lock.withLock { failures.append(generation) } }
    func warned(_ message: String) { lock.withLock { warnings.append(message) } }
    var generations: [UInt64] { lock.withLock { failures } }
    var audioWarnings: [String] { lock.withLock { warnings } }
}

private final class SmokePermission: @unchecked Sendable {
    let started = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var pending: CheckedContinuation<Bool, Never>?
    func request() async -> Bool {
        await withCheckedContinuation { continuation in
            lock.withLock { pending = continuation }
            started.signal()
        }
    }
    func allow() {
        let continuation = lock.withLock { let value = pending; pending = nil; return value }
        continuation?.resume(returning: true)
    }
}
private final class SmokeMicrophoneResult: @unchecked Sendable {
    let finished = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var result: Bool?
    func complete(_ accepted: Bool) { lock.withLock { result = accepted }; finished.signal() }
    var accepted: Bool? { lock.withLock { result } }
}

@MainActor private func validateLifecycle(_ library: Data) throws {
    func check(_ condition: @autoclosure () -> Bool, _ message: String) throws {
        guard condition() else { throw NSError(domain: "PSRCLifecycleSmoke", code: 1, userInfo: [NSLocalizedDescriptionKey: message]) }
    }
    var decodeBudget = PSVideoFailureBudget()
    for _ in 0..<8 { try check(!decodeBudget.record(PSMediaError.decoderBackpressure), "持续背压应允许 IDR 恢复") }
    for _ in 0..<2 { try check(!decodeBudget.record(PSMediaError.hardwareDecode(-1)), "损坏帧应使用恢复预算") }
    try check(!decodeBudget.record(PSMediaError.decoderBackpressure), "背压应保留实际失败预算")
    try check(decodeBudget.record(PSMediaError.hardwareDecode(-1)), "第三次实际失败应终结")
    decodeBudget.reset()
    try check(!decodeBudget.record(PSMediaError.hardwareDecode(-1)), "成功解码应重置连续失败")
    try check(decodeBudget.record(PSMediaError.decoderUnavailable(-1)), "硬件能力失败应立即终结")
    let events = SmokeEvents()
    let renderer = try PSMetalRenderer(statistics: .init(), libraryData: library, failure: { generation, _ in events.failed(generation) }, presented: { _ in })
    defer { renderer.detach() }
    renderer.reset(generation: 1)
    let retired = renderer.scopeSnapshot
    renderer.reset(generation: 2)
    renderer.reportFailure(PSMediaError.metalUnavailable, generation: retired.generation, renderEpoch: retired.renderEpoch)
    try check(events.generations.isEmpty, "旧 GPU 失败越过新代次")
    let current = renderer.scopeSnapshot
    for _ in 0..<2 { renderer.reportFailure(PSMediaError.metalUnavailable, generation: current.generation, renderEpoch: current.renderEpoch) }
    try check(events.generations == [2], "当前呈现失败应终结一次并携带代次")
    renderer.configure(.init(displayP3: false))
    renderer.reportFailure(PSMediaError.metalUnavailable, generation: current.generation, renderEpoch: current.renderEpoch)
    try check(events.generations == [2], "旧配置完成反馈越过新配置")
    renderer.setAcceptsFrames(false)
    let paused = renderer.scopeSnapshot
    renderer.reportFailure(PSMediaError.metalUnavailable, generation: paused.generation, renderEpoch: paused.renderEpoch)
    try check(events.generations == [2], "暂停后的 GPU 失败仍触发终结")
    renderer.setAcceptsFrames(true); renderer.reset(generation: 3)
    let resumed = renderer.scopeSnapshot
    renderer.reportFailure(PSMediaError.metalUnavailable, generation: resumed.generation, renderEpoch: resumed.renderEpoch)
    try check(events.generations == [2, 3], "新代次应重新接收有效失败")
    renderer.detach()
    renderer.reportFailure(PSMediaError.metalUnavailable, generation: resumed.generation, renderEpoch: resumed.renderEpoch)
    try check(events.generations == [2, 3], "退出后的 GPU 失败仍触发终结")

    let audio = PSNativeAudio(settings: .init(), sendMicrophone: { _, _ in -1 }, warning: { events.warned($0) }, microphoneState: { _ in })
    defer { audio.stop() }
    func packet(kind: UInt32, metadata: String, samples: [Float] = []) throws {
        try metadata.withCString { metadata in
            try samples.withUnsafeBytes { bytes in
                var raw = PSRCMediaPacket()
                raw.kind = kind; raw.generation = 1; raw.metadata = metadata
                raw.data = bytes.baseAddress?.assumingMemoryBound(to: UInt8.self); raw.length = bytes.count
                audio.consume(try PSNativeMediaPacket(raw))
            }
        }
    }
    try packet(kind: 4, metadata: "{\"rate\":48000,\"channels\":2}")
    let initial = audio.lifecycleSnapshot
    try check(initial.running && initial.engine != nil, "真实 AVAudioEngine 输出启动失败：\(events.audioWarnings)")
    try audio.configurePlayback(volume: 0.4, muted: false, output: "", input: "")
    try check(audio.lifecycleSnapshot.engine?.mainMixerNode.outputVolume == 0.4, "音量应应用到真实音频引擎")
    try audio.configurePlayback(volume: 0.4, muted: true, output: "", input: "")
    try check(audio.lifecycleSnapshot.engine?.mainMixerNode.outputVolume == 0, "静音应应用到真实音频引擎")
    try audio.configurePlayback(volume: 0.4, muted: false, output: "", input: "")
    let devices = try PSAudioDevices.list()
    try check(devices.contains(where: { $0.output }), "系统应枚举可用输出设备")
    try audio.configure(.init(audioBufferMs: 40, voiceProcessingEnabled: false))
    let configured = audio.lifecycleSnapshot
    try check(configured.epoch > initial.epoch && configured.engine !== initial.engine && configured.running, "音频配置应重建当前引擎")
    try check(configured.audioBufferMs == 40 && !configured.voiceProcessing, "音频配置应记录有效值")
    let center = NotificationCenter.default
    center.post(name: .AVAudioEngineConfigurationChange, object: initial.engine)
    center.post(name: .AVAudioEngineConfigurationChange, object: AVAudioEngine())
    try check(audio.lifecycleSnapshot.epoch == configured.epoch, "退休或其他引擎通知触发了重建")
    center.post(name: .AVAudioEngineConfigurationChange, object: configured.engine)
    let rerouted = audio.lifecycleSnapshot
    try check(rerouted.epoch > configured.epoch && rerouted.running, "当前引擎路由通知应重建输出")
    audio.pause()
    let suspended = audio.lifecycleSnapshot
    try audio.configure(.init(audioBufferMs: 20, voiceProcessingEnabled: true))
    center.post(name: .AVAudioEngineConfigurationChange, object: rerouted.engine)
    try check(audio.lifecycleSnapshot.epoch == suspended.epoch && !audio.lifecycleSnapshot.running, "暂停时配置/路由重启了音频")
    audio.resume()
    try check(audio.lifecycleSnapshot.running, "音频恢复后应重新启动")
    try packet(kind: 5, metadata: "{\"rate\":48000,\"channels\":2,\"samples\":1920}", samples: Array(repeating: 0.002, count: 3840))
    let deadline = Date().addingTimeInterval(1)
    while audio.ring.snapshot().playedFrames == 0 && Date() < deadline { Thread.sleep(forTimeInterval: 0.01) }
    try check(audio.ring.snapshot().playedFrames > 0, "真实音频回调应消费 PCM")
    audio.stop()
    let stopped = audio.lifecycleSnapshot
    center.post(name: .AVAudioEngineConfigurationChange, object: rerouted.engine)
    try check(audio.lifecycleSnapshot.epoch == stopped.epoch && !audio.lifecycleSnapshot.running && audio.ring.snapshot().queuedMs == 0, "退出应停止音频、移除通知并清空 PCM")
    try check(events.audioWarnings.isEmpty, "音频警告：\(events.audioWarnings)")

    // 外部授权返回时序可控，实际消费仍走生产静音/暂停/退出入口。
    let permission = SmokePermission()
    let microphone = PSNativeAudio(settings: .init(), sendMicrophone: { _, _ in -1 }, warning: { events.warned($0) }, microphoneState: { muted in if !muted { events.failed(99) } }, recordPermission: { await permission.request() })
    defer { permission.allow(); microphone.stop() }
    for action in 0..<3 {
        let result = SmokeMicrophoneResult()
        Task.detached { result.complete(await microphone.setMicrophoneMuted(false)) }
        try check(permission.started.wait(timeout: .now() + 1) == .success, "录音请求应进入授权等待")
        switch action {
        case 0: microphone.requestMicrophoneMuted(true)
        case 1: microphone.pause()
        default: microphone.stop()
        }
        permission.allow()
        try check(result.finished.wait(timeout: .now() + 1) == .success, "迟到的授权应完成回收")
        try check(result.accepted == false && microphone.lifecycleSnapshot.microphoneMuted, "静音/暂停/退出应取消迟到的录音授权")
    }
    try check(events.generations == [2, 3], "迟到授权触发了取消静音")
}

@_cdecl("psrc_apple_smoke_lifecycle")
func appleSmokeLifecycle(_ library: UnsafePointer<UInt8>?, _ length: Int, _ error: UnsafeMutablePointer<CChar>?, _ capacity: Int) -> Int32 {
    guard Thread.isMainThread, let library, length > 0 else { return -1 }
    do {
        let data = Data(bytes: library, count: length)
        try MainActor.assumeIsolated { try validateLifecycle(data) }
        return 0
    } catch let failure {
        if let error, capacity > 0 {
            let bytes = Array(String(describing: failure).utf8.prefix(capacity - 1))
            for (index, value) in bytes.enumerated() { error[index] = CChar(bitPattern: value) }
            error[bytes.count] = 0
        }
        return -1
    }
}
