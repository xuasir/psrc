@preconcurrency import AVFoundation
import Foundation
import OSLog
#if os(macOS)
import AudioToolbox
#endif

struct PSNativeAudioSettings: Sendable, Equatable {
    var audioBufferMs: Int = 24
    var voiceProcessingEnabled: Bool = false
}

/// AVAudioEngine 输出、路由和采集共用一个串行生命周期域。
enum PSNativeAudioDiagnostic: Sendable {
    case permission(Bool)
    case route(inputs: Int, outputs: Int, rate: Double)
    case microphone(frames: UInt64, accepted: UInt64, rejected: UInt64)
}

final class PSNativeAudio: @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.xuasir.psrcc", category: "Microphone")
    private final class EngineNotification: @unchecked Sendable {
        let engine: AVAudioEngine
        init(_ engine: AVAudioEngine) { self.engine = engine }
    }
    private final class CaptureBudget: @unchecked Sendable {
        private let lock = NSLock()
        private var pending = 0
        func acquire() -> Bool { lock.withLock { guard pending < 3 else { return false }; pending += 1; return true } }
        func release() { lock.withLock { pending -= 1 } }
    }
    let ring = PSAudioRing()
    private let queue = DispatchQueue(label: "com.xuasir.psrc.audio", qos: .userInitiated)
    private var engine: AVAudioEngine?
    private var source: AVAudioSourceNode?
    private var converter: AVAudioConverter?
    private var notifications: [NSObjectProtocol] = []
    private var rate = 48000
    private var channels = 2
    private var configured = false
    private var suspended = false
    private var closed = false
    private var interrupted = false
    private var interruptionResumeAllowed = true
    private var microphoneMuted = true
    private var microphoneRequest: UInt64 = 0
    private var microphoneWaiter: (request: UInt64, continuation: CheckedContinuation<Bool, Never>)?
    private var generation: UInt64
    private var microphoneFrames: UInt64 = 0
    private var microphoneAccepted: UInt64 = 0
    private var microphoneRejected: UInt64 = 0
    private var microphoneDiagnosticAt = Date.distantPast
    private var epoch: UInt64 = 0
    private var pendingMicrophone: [Float] = []
    private let captureBudget = CaptureBudget()
    private let sendMicrophone: @Sendable (UnsafeBufferPointer<Float>, UInt64) -> Int32
    private let resetMicrophone: @Sendable (UInt64) -> Void
    private var settings: PSNativeAudioSettings
    private var outputVolume: Float = 1
    private var outputMuted = false
#if os(iOS)
    private var appliedRoute = ""
    private var selectedUSBInput: String?
#endif
#if os(macOS)
    private var outputDevice = ""
    private var inputDevice = ""
#endif
    private let warning: @Sendable (String) -> Void
    private let diagnostic: @Sendable (UInt64, PSNativeAudioDiagnostic) -> Void
    private let microphoneState: @Sendable (Bool) -> Void
    private let recordPermission: @Sendable () async -> Bool

    init(settings: PSNativeAudioSettings, generation: UInt64 = 1, sendMicrophone: @escaping @Sendable (UnsafeBufferPointer<Float>, UInt64) -> Int32, resetMicrophone: @escaping @Sendable (UInt64) -> Void = { _ in }, warning: @escaping @Sendable (String) -> Void, microphoneState: @escaping @Sendable (Bool) -> Void, diagnostic: @escaping @Sendable (UInt64, PSNativeAudioDiagnostic) -> Void = { _, _ in }, recordPermission: @escaping @Sendable () async -> Bool = { await PSNativeAudio.systemRecordPermission() }) {
        self.sendMicrophone = sendMicrophone; self.settings = settings; self.warning = warning; self.microphoneState = microphoneState
        self.generation = generation; self.resetMicrophone = resetMicrophone
        self.recordPermission = recordPermission
        self.diagnostic = diagnostic
        let center = NotificationCenter.default
#if os(iOS)
        notifications.append(center.addObserver(forName: AVAudioSession.interruptionNotification, object: nil, queue: nil) { [weak self] note in
            guard let type = (note.userInfo?[AVAudioSessionInterruptionTypeKey] as? NSNumber)?.uintValue else { return }
            let resume = ((note.userInfo?[AVAudioSessionInterruptionOptionKey] as? NSNumber)?.uintValue ?? 0) & AVAudioSession.InterruptionOptions.shouldResume.rawValue != 0
            self?.queue.async { [weak self] in self?.interrupt(type: type, resume: resume) }
        })
        let changes = [AVAudioSession.routeChangeNotification, AVAudioSession.mediaServicesWereResetNotification]
#else
        let changes = [Notification.Name.AVAudioEngineConfigurationChange]
#endif
        for name in changes {
            notifications.append(center.addObserver(forName: name, object: nil, queue: nil) { [weak self] note in
#if os(macOS)
                guard let engine = note.object as? AVAudioEngine else { return }
                self?.configurationChanged(from: engine)
#else
                let reset = note.name == AVAudioSession.mediaServicesWereResetNotification
                self?.queue.async { [weak self] in
                    guard let self, self.canRunAudio,
                          reset || self.appliedRoute != Self.routeIdentity() else { return }
                    do { try self.rebuild() } catch {
                        self.recoverAudioFailure(error, context: "audio_route")
                    }
                }
#endif
            })
        }
    }
#if os(macOS)
    func configurationChanged(from source: AVAudioEngine) {
        // 保留通知来源到处理结束，避免旧实例释放后地址被新引擎复用。
        let notification = EngineNotification(source)
        queue.async { [weak self] in
            guard let self, self.canRunAudio, self.engine === notification.engine else { return }
            do { try self.rebuild() } catch { self.warning("audio_route: \(error)") }
        }
    }
#endif
    func configure(_ settings: PSNativeAudioSettings) throws {
        guard (5...200).contains(settings.audioBufferMs) else { throw PSMediaError.invalidPacket }
        try queue.sync {
            guard !closed else { throw PSMediaError.invalidPacket }
            guard self.settings != settings else { return }
            let previous = self.settings
            self.settings = settings
            if configured { ring.configure(rate: rate, channels: channels, bufferMs: settings.audioBufferMs) }
            do { try rebuild() } catch {
                self.settings = previous
                if configured { ring.configure(rate: rate, channels: channels, bufferMs: previous.audioBufferMs) }
                do { try rebuild() } catch { tearDown(); microphoneMuted = true }
                warning("audio_configuration: \(error)"); microphoneState(microphoneMuted)
                throw error
            }
        }
    }
    /// 沿共享引擎静音游戏声音，重建后继续沿用当前输出状态。
    func setOutputMuted(_ muted: Bool) throws {
        try queue.sync {
            guard !closed else { throw PSMediaError.invalidPacket }
            outputMuted = muted
            engine?.mainMixerNode.outputVolume = muted ? 0 : outputVolume
        }
    }
#if os(macOS)
    func configurePlayback(volume: Double, muted: Bool, output: String, input: String) throws {
        guard volume.isFinite, (0...1).contains(volume), output.utf8.count < 1024, input.utf8.count < 1024 else { throw PSMediaError.invalidPacket }
        // UID 持久化；每次应用配置时解析当前系统设备，避免沿用过期的数字 ID。
        _ = try PSAudioDevices.resolve(PSAudioDevices.primaryOutput(output), input: false)
        if !input.isEmpty { _ = try PSAudioDevices.resolve(input, input: true) }
        try queue.sync {
            guard !closed else { throw PSMediaError.invalidPacket }
            let previous = (outputDevice, inputDevice, outputVolume, outputMuted)
            let changed = outputDevice != output || inputDevice != input
            outputDevice = output; inputDevice = input; outputVolume = Float(volume); outputMuted = muted
            do {
                if changed { try rebuild() }
                engine?.mainMixerNode.outputVolume = muted ? 0 : Float(volume)
            } catch {
                (outputDevice, inputDevice, outputVolume, outputMuted) = previous
                try? rebuild()
                throw error
            }
        }
    }
#endif
    func consume(_ packet: PSNativeMediaPacket) {
        queue.sync {
            guard !closed else { return }
            do {
                if packet.kind == 4 {
                    guard let rate = packet.metadata.rate, [8000, 12000, 16000, 24000, 48000].contains(rate),
                          let channels = packet.metadata.channels, (1...2).contains(channels) else { throw PSMediaError.invalidPacket }
                    self.rate = rate; self.channels = channels; configured = true
                    ring.configure(rate: rate, channels: channels, bufferMs: settings.audioBufferMs)
                    try rebuild()
                } else if packet.kind == 5 && configured && canRunAudio { try ring.append(packet) }
            } catch { warning("audio: \(error)") }
        }
    }
    func setMicrophoneMuted(_ muted: Bool) async -> Bool {
        guard let request = beginMicrophoneRequest() else { return false }
        return await applyMicrophoneRequest(muted, request: request)
    }
    /// C 调用顺序在同步入口分配代次，权限返回后仍服从最后一次静音操作。
    func requestMicrophoneMuted(_ muted: Bool) {
        guard let request = beginMicrophoneRequest() else { return }
        Task { @Sendable [weak self] in _ = await self?.applyMicrophoneRequest(muted, request: request) }
    }
    private func beginMicrophoneRequest() -> UInt64? {
        queue.sync {
            guard !closed else { return nil }
            microphoneRequest &+= 1
            finishMicrophoneWaiter(accepted: false)
            return microphoneRequest
        }
    }
    private func applyMicrophoneRequest(_ muted: Bool, request: UInt64) async -> Bool {
        Self.logger.notice("microphone_request muted=\(muted) request=\(request)")
        var allowed = true
        if !muted { allowed = await recordPermission() }
        let authorized = allowed
        Self.logger.notice("microphone_permission allowed=\(authorized) request=\(request)")
        return await withCheckedContinuation { continuation in
            queue.async { [weak self] in
                guard let self, !self.closed, self.microphoneRequest == request else { continuation.resume(returning: false); return }
                if !muted { self.diagnostic(self.generation, .permission(authorized)) }
                guard authorized else {
                    self.microphoneMuted = true; self.pendingMicrophone.removeAll(keepingCapacity: true)
                    try? self.rebuild()
                    self.warning("microphone_permission"); self.microphoneState(true)
                    continuation.resume(returning: false); return
                }
                do {
                    self.microphoneMuted = muted; self.pendingMicrophone.removeAll(keepingCapacity: true)
                    if !self.interrupted { self.interruptionResumeAllowed = true }
                    try self.rebuild()
                    if muted {
#if os(iOS)
                        self.selectedUSBInput = nil
#endif
                        self.microphoneState(true)
                        continuation.resume(returning: true)
                    } else {
                        guard self.canRunAudio, self.engine?.isRunning == true else {
                            self.microphoneMuted = true; continuation.resume(returning: false); return
                        }
                        // 开麦成功由实际采集帧确认，授权与引擎启动只表示准备完成。
                        self.microphoneWaiter = (request, continuation)
                        self.queue.asyncAfter(deadline: .now() + 3) { [weak self] in
                            guard let self, self.microphoneWaiter?.request == request else { return }
                            self.microphoneMuted = true; self.tearDown()
                            self.warning("microphone_capture_timeout"); self.microphoneState(true)
                            try? self.rebuild()
                        }
                    }
                } catch {
                    self.microphoneMuted = true; self.warning("microphone: \(error)"); self.microphoneState(true)
                    try? self.rebuild()
                    continuation.resume(returning: false)
                }
            }
        }
    }
    static func systemRecordPermission() async -> Bool {
#if os(iOS)
        return await AVAudioApplication.requestRecordPermission()
#else
        return await AVCaptureDevice.requestAccess(for: .audio)
#endif
    }
    func pause(muteMicrophone: Bool = false) {
        queue.sync {
            microphoneRequest &+= 1; suspended = true
            if muteMicrophone { microphoneMuted = true; microphoneState(true) }
            tearDown(); ring.flush()
        }
    }
    func reset(generation: UInt64, muteMicrophone: Bool = false) {
        queue.sync {
            self.generation = generation
            if muteMicrophone { microphoneMuted = true; microphoneState(true) }
            microphoneRequest &+= 1; tearDown(); ring.flush(); configured = false
            do { try rebuild() } catch { recoverAudioFailure(error, context: "audio_generation") }
        }
    }
    func resume() {
        queue.async { [weak self] in
            guard let self, !self.closed else { return }
            self.suspended = false
            if !self.interrupted { self.interruptionResumeAllowed = true }
            do { try self.rebuild() } catch { self.recoverAudioFailure(error, context: "audio_resume") }
        }
    }
    func stop() {
        for observer in notifications { NotificationCenter.default.removeObserver(observer) }
        notifications.removeAll()
        queue.sync {
            closed = true; suspended = true; microphoneRequest &+= 1; tearDown(); ring.flush()
#if os(iOS)
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
#endif
        }
    }
    private func recoverAudioFailure(_ error: Error, context: String) {
        let wasRecording = !microphoneMuted
        tearDown()
        if wasRecording {
            microphoneMuted = true; microphoneState(true)
            warning("microphone_route: \(error)")
            try? rebuild()
        } else { warning("\(context): \(error)") }
    }
    private func tearDown() {
        epoch &+= 1
        finishMicrophoneWaiter(accepted: false)
        engine?.stop()
        if converter != nil { engine?.inputNode.removeTap(onBus: 0) }
        converter = nil; source = nil; engine = nil; pendingMicrophone.removeAll(keepingCapacity: true)
        resetMicrophone(generation)
    }
    private func finishMicrophoneWaiter(accepted: Bool) {
        let waiter = microphoneWaiter; microphoneWaiter = nil
        waiter?.continuation.resume(returning: accepted)
    }
    /// 所有重建入口共用系统中断门控，资源代次用于生命周期诊断。
    var lifecycleSnapshot: (epoch: UInt64, interrupted: Bool, resumeAllowed: Bool, engine: AVAudioEngine?, running: Bool, audioBufferMs: Int, voiceProcessing: Bool, microphoneMuted: Bool) {
        queue.sync { (epoch, interrupted, interruptionResumeAllowed, engine, engine?.isRunning ?? false, settings.audioBufferMs, settings.voiceProcessingEnabled, microphoneMuted) }
    }
    private var canRunAudio: Bool {
        !closed && !suspended && (configured || !microphoneMuted) && !interrupted && interruptionResumeAllowed
    }
    private func rebuild() throws {
        guard canRunAudio else { if engine != nil { tearDown() }; return }
        tearDown()
#if os(iOS)
        let audioSession = AVAudioSession.sharedInstance()
        if microphoneMuted {
            try audioSession.setCategory(.playback, mode: .default)
        } else {
            try audioSession.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .allowBluetoothHFP])
        }
        try audioSession.setPreferredSampleRate(48000)
        try audioSession.setPreferredIOBufferDuration(0.005)
        try audioSession.setActive(true)
        if !microphoneMuted {
            let available = audioSession.availableInputs ?? []
            if let selectedUSBInput, !available.contains(where: { $0.uid == selectedUSBInput }) {
                self.selectedUSBInput = nil
                throw PSMediaError.formatUnavailable
            }
            let preferred = try Self.resolveInput(available: available)
            if audioSession.preferredInput?.uid != preferred?.uid { try audioSession.setPreferredInput(preferred) }
            if let preferred, !audioSession.currentRoute.inputs.contains(where: { $0.uid == preferred.uid }) {
                throw PSMediaError.formatUnavailable
            }
            selectedUSBInput = preferred?.portType == .usbAudio ? preferred?.uid : nil
        }
        appliedRoute = Self.routeIdentity()
        let inputs = audioSession.currentRoute.inputs.map { "\($0.portName):\($0.portType.rawValue)" }.joined(separator: ",")
        let outputs = audioSession.currentRoute.outputs.map { "\($0.portName):\($0.portType.rawValue)" }.joined(separator: ",")
        diagnostic(generation, .route(inputs: audioSession.currentRoute.inputs.count, outputs: audioSession.currentRoute.outputs.count, rate: audioSession.sampleRate))
        Self.logger.notice("audio_route inputs=\(inputs, privacy: .public) outputs=\(outputs, privacy: .public) inputChannels=\(audioSession.inputNumberOfChannels) maxInputChannels=\(audioSession.maximumInputNumberOfChannels) outputChannels=\(audioSession.outputNumberOfChannels) maxOutputChannels=\(audioSession.maximumOutputNumberOfChannels)")
#endif
        let engine = AVAudioEngine()
        self.engine = engine
#if os(macOS)
        if !microphoneMuted && settings.voiceProcessingEnabled {
            do { try engine.inputNode.setVoiceProcessingEnabled(true) }
            catch {
                try engine.inputNode.setVoiceProcessingEnabled(false)
                warning("当前输入设备采用系统标准采集模式")
            }
        }
        // 语音处理会重建 IO 单元；在其后绑定用户选中的设备，保持 USB 录音归属。
        do { try bindDevices(engine) }
        catch {
            guard engine.inputNode.isVoiceProcessingEnabled else { throw error }
            try engine.inputNode.setVoiceProcessingEnabled(false)
            try bindDevices(engine)
            warning("当前输入设备采用系统标准采集模式")
        }
#endif
        // 游戏音频输出和录音采集独立，videoOnly 仍可启用语音上行。
        if configured {
            guard let format = AVAudioFormat(standardFormatWithSampleRate: Double(rate), channels: AVAudioChannelCount(channels)) else { throw PSMediaError.formatUnavailable }
            let ring = ring
            let node = AVAudioSourceNode(format: format) { _, _, frames, buffers in
                ring.render(frames: Int(frames), buffers: buffers)
                return noErr
            }
            engine.attach(node); engine.connect(node, to: engine.mainMixerNode, format: format)
            source = node
        }
        if !microphoneMuted { try installMicrophone(engine) }
#if os(macOS)
        if engine.outputNode.outputFormat(forBus: 0).channelCount == 4 {
            // 四声道 USB 设备的游戏音频只占用前两声道，后两声道由触觉端点写入。
            guard let stereo = AVAudioFormat(standardFormatWithSampleRate: engine.outputNode.outputFormat(forBus: 0).sampleRate, channels: 2),
                  let unit = engine.outputNode.audioUnit else { throw PSMediaError.formatUnavailable }
            engine.connect(engine.mainMixerNode, to: engine.outputNode, format: stereo)
            var map: [Int32] = [0, 1, -1, -1]
            let status = map.withUnsafeMutableBytes {
                AudioUnitSetProperty(unit, kAudioOutputUnitProperty_ChannelMap, kAudioUnitScope_Input, 0, $0.baseAddress!, UInt32($0.count))
            }
            guard status == noErr else { throw PSMediaError.formatUnavailable }
        }
#endif
        engine.prepare()
        engine.mainMixerNode.outputVolume = outputMuted ? 0 : outputVolume
        try engine.start()
    }
#if os(macOS)
    private func bindDevices(_ engine: AVAudioEngine) throws {
        // 默认输出每次重建重新解析，普通系统端点继续随系统切换。
        var output = try PSAudioDevices.resolve(PSAudioDevices.primaryOutput(outputDevice), input: false)
        guard let unit = engine.outputNode.audioUnit,
              AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &output, UInt32(MemoryLayout<AudioDeviceID>.size)) == noErr else { throw PSMediaError.formatUnavailable }
        if !microphoneMuted && !inputDevice.isEmpty {
            var device = try PSAudioDevices.resolve(inputDevice, input: true)
            guard let unit = engine.inputNode.audioUnit,
                  AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &device, UInt32(MemoryLayout<AudioDeviceID>.size)) == noErr else { throw PSMediaError.formatUnavailable }
        }
    }
#endif
    private func installMicrophone(_ engine: AVAudioEngine) throws {
        let input = engine.inputNode
        let inputFormat = input.outputFormat(forBus: 0)
        guard inputFormat.sampleRate > 0, inputFormat.channelCount > 0,
              let target = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 1),
              let converter = AVAudioConverter(from: inputFormat, to: target) else { throw PSMediaError.formatUnavailable }
        self.converter = converter
        microphoneFrames = 0; microphoneAccepted = 0; microphoneRejected = 0; microphoneDiagnosticAt = .distantPast
#if os(iOS)
        let session = AVAudioSession.sharedInstance()
        let route = session.currentRoute.inputs.map { $0.portType.rawValue }.joined(separator: ",")
        let available = session.availableInputs?.map { $0.portType.rawValue }.joined(separator: ",") ?? ""
        Self.logger.notice("microphone_route inputs=\(route, privacy: .public) available=\(available, privacy: .public) rate=\(inputFormat.sampleRate) channels=\(inputFormat.channelCount) myMac=\(ProcessInfo.processInfo.isiOSAppOnMac)")
#else
        Self.logger.notice("microphone_route rate=\(inputFormat.sampleRate) channels=\(inputFormat.channelCount)")
#endif
        let epoch = epoch
        let budget = captureBudget
        input.installTap(onBus: 0, bufferSize: 1024, format: inputFormat) { [weak self] buffer, _ in
            // tap 的缓冲可能由系统复用；复制采集样本后在音频域重采样。
            guard budget.acquire() else { return }
            guard let self, let copy = AVAudioPCMBuffer(pcmFormat: buffer.format, frameCapacity: buffer.frameLength) else { budget.release(); return }
            copy.frameLength = buffer.frameLength
            let origin = UnsafeMutableAudioBufferListPointer(buffer.mutableAudioBufferList)
            let destination = UnsafeMutableAudioBufferListPointer(copy.mutableAudioBufferList)
            for index in 0..<min(origin.count, destination.count) {
                if let from = origin[index].mData, let to = destination[index].mData { memcpy(to, from, Int(origin[index].mDataByteSize)) }
            }
            self.queue.async { [weak self] in
                defer { budget.release() }
                self?.encodeMicrophone(copy, epoch: epoch)
            }
        }
    }
    private func encodeMicrophone(_ input: AVAudioPCMBuffer, epoch: UInt64) {
        guard canRunAudio, !microphoneMuted, self.epoch == epoch, let converter else { return }
        let capacity = AVAudioFrameCount(ceil(Double(input.frameLength) * 48000 / input.format.sampleRate)) + 512
        guard let output = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: capacity) else { return }
        var supplied = false
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { _, state in
            if supplied { state.pointee = .noDataNow; return nil }
            supplied = true; state.pointee = .haveData; return input
        }
        guard status != .error, error == nil, let samples = output.floatChannelData?[0] else { warning("microphone_conversion"); return }
        pendingMicrophone.append(contentsOf: UnsafeBufferPointer(start: samples, count: Int(output.frameLength)))
        while pendingMicrophone.count >= 480 {
            let result = pendingMicrophone.withUnsafeBufferPointer { pcm in sendMicrophone(UnsafeBufferPointer(start: pcm.baseAddress, count: 480), generation) }
            if result > 0, microphoneWaiter != nil {
                finishMicrophoneWaiter(accepted: true); microphoneState(false)
            }
            microphoneFrames += 1
            if result > 0 {microphoneAccepted += 1} else {microphoneRejected += 1}
            if Date().timeIntervalSince(microphoneDiagnosticAt) >= 5 {
                microphoneDiagnosticAt = Date()
                diagnostic(generation, .microphone(frames: microphoneFrames, accepted: microphoneAccepted, rejected: microphoneRejected))
                let peak = pendingMicrophone.prefix(480).map {abs($0)}.max() ?? 0
                Self.logger.notice("microphone_pcm frames=\(self.microphoneFrames) accepted=\(self.microphoneAccepted) rejected=\(self.microphoneRejected) peak=\(peak)")
            }
            pendingMicrophone.removeFirst(480)
            if result < 0 { pendingMicrophone.removeAll(keepingCapacity: true); return }
        }
    }
#if os(iOS)
    static func automaticInputID(available: [(id: String, name: String, usb: Bool)]) throws -> String? {
        let usb = available.filter { $0.usb }
        let controllers = usb.filter { isControllerName($0.name) }
        let candidates = controllers.isEmpty ? usb : controllers
        guard candidates.count <= 1 else { throw PSMediaError.formatUnavailable }
        return candidates.first?.id
    }
    private static func isControllerName(_ name: String) -> Bool {
        ["dualsense", "wireless controller", "无线控制器"].contains { name.localizedCaseInsensitiveContains($0) }
    }
    private static func resolveInput(available: [AVAudioSessionPortDescription]) throws -> AVAudioSessionPortDescription? {
        guard let id = try automaticInputID(available: available.map { ($0.uid, $0.portName, $0.portType == .usbAudio) }) else { return nil }
        return available.first { $0.uid == id }
    }
    /// 展示已生效的系统路由；唯一普通 USB 端点保持系统 USB 身份。
    static func routeDescription(input: Bool) -> String {
        let route = AVAudioSession.sharedInstance().currentRoute
        let ports = input ? route.inputs : route.outputs
        guard !ports.isEmpty else { return psLocalizedString("settings.audio.route_inactive") }
        return ports.map { port in
            port.portType == .usbAudio && !isControllerName(port.portName)
                ? psLocalizedFormat("settings.audio.system_usb_format", port.portName) : port.portName
        }.joined(separator: " · ")
    }
    private static func routeIdentity() -> String {
        let session = AVAudioSession.sharedInstance()
        let route = session.currentRoute
        let devices = (route.inputs + route.outputs).map { $0.uid }.joined(separator: "|")
        return "\(devices)|\(session.sampleRate)|\(session.inputNumberOfChannels)|\(session.outputNumberOfChannels)"
    }
    private func interrupt(type: UInt, resume: Bool) {
        guard !closed else { return }
        if type == AVAudioSession.InterruptionType.began.rawValue {
            interrupted = true; interruptionResumeAllowed = false
            tearDown(); ring.flush()
        } else if type == AVAudioSession.InterruptionType.ended.rawValue {
            interrupted = false; interruptionResumeAllowed = resume
            do { try rebuild() } catch { recoverAudioFailure(error, context: "audio_interruption") }
        }
    }
#endif
}

