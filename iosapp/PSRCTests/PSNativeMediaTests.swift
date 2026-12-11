import AVFoundation
import CoreVideo
#if canImport(MetalFX)
import MetalFX
#endif
import QuartzCore
@preconcurrency import XCTest
@testable import PSRC

private final class FrameArrivalLayer: CAMetalLayer, @unchecked Sendable {
    private let lock = NSLock()
    private var arrival: (@Sendable () -> Void)?
    func onAcquire(_ action: @escaping @Sendable () -> Void) { lock.withLock { arrival = action } }
    override func nextDrawable() -> (any CAMetalDrawable)? {
        guard let drawable = super.nextDrawable() else { return nil }
        let action = lock.withLock { let action = arrival; arrival = nil; return action }
        action?()
        return drawable
    }
}

private final class FrameArrivalView: UIView {
    override class var layerClass: AnyClass { FrameArrivalLayer.self }
}

@MainActor
final class PSNativeMediaTests: XCTestCase {
    private final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0
        func increment() { lock.withLock { count += 1 } }
        var value: Int { lock.withLock { count } }
    }
    private final class Permission: @unchecked Sendable {
        let started: XCTestExpectation
        private let lock = NSLock()
        private var continuation: CheckedContinuation<Bool, Never>?
        init(started: XCTestExpectation) { self.started = started }
        func request() async -> Bool {
            await withCheckedContinuation { value in
                lock.withLock { continuation = value }
                started.fulfill()
            }
        }
        func allow() {
            let value = lock.withLock { let value = continuation; continuation = nil; return value }
            value?.resume(returning: true)
        }
    }
    private func withPacket(kind: UInt32, generation: UInt64 = 1, metadata: [String: Any], data: Data, consume: (PSNativeMediaPacket) throws -> Void) throws {
        let json = String(decoding: try JSONSerialization.data(withJSONObject: metadata), as: UTF8.self)
        try json.withCString { metadata in
            try data.withUnsafeBytes { bytes in
                var raw = PSRCMediaPacket()
                raw.kind = kind; raw.generation = generation; raw.metadata = metadata
                raw.data = bytes.baseAddress?.assumingMemoryBound(to: UInt8.self); raw.length = data.count; raw.lease = nil
                try consume(PSNativeMediaPacket(raw))
            }
        }
    }

    func testAutomaticMicrophonePrioritizesControllerAndRejectsAmbiguity() throws {
        let builtin = (id: "builtin", name: "iPad Microphone", usb: false)
        let controller = (id: "dualsense", name: "DualSense Wireless Controller", usb: true)
        let usb = (id: "usb", name: "USB Audio", usb: true)
        XCTAssertNil(try PSNativeAudio.automaticInputID(available: [builtin]))
        XCTAssertNil(try PSNativeAudio.automaticInputID(available: []))
        XCTAssertEqual(try PSNativeAudio.automaticInputID(available: [builtin, controller, usb]), controller.id)
        XCTAssertEqual(try PSNativeAudio.automaticInputID(available: [builtin, usb]), usb.id)
        XCTAssertEqual(try PSNativeAudio.automaticInputID(available: [("cn", "无线控制器", true)]), "cn")
        XCTAssertThrowsError(try PSNativeAudio.automaticInputID(available: [controller, ("second", "DualSense", true)]))
        XCTAssertThrowsError(try PSNativeAudio.automaticInputID(available: [usb, ("second", "USB microphone", true)]))
    }

    func testMicrophonePermissionWaitIsCancelledByMutePauseGenerationAndStop() async {
        for action in 0..<4 {
            let permission = Permission(started: expectation(description: "录音授权等待 \(action)"))
            let opened = Counter()
            let audio = PSNativeAudio(settings: .init(voiceProcessingEnabled: false), sendMicrophone: { _, _ in 1 }, warning: { XCTFail($0) }, microphoneState: { if !$0 { opened.increment() } }, recordPermission: { await permission.request() })
            let request = Task { await audio.setMicrophoneMuted(false) }
            await fulfillment(of: [permission.started], timeout: 1)
            switch action {
            case 0: _ = await audio.setMicrophoneMuted(true)
            case 1: audio.pause(muteMicrophone: true)
            case 2: audio.reset(generation: 2, muteMicrophone: true)
            default: audio.stop()
            }
            permission.allow()
            let accepted = await request.value
            XCTAssertFalse(accepted)
            XCTAssertTrue(audio.lifecycleSnapshot.microphoneMuted)
            XCTAssertFalse(audio.lifecycleSnapshot.running)
            XCTAssertEqual(opened.value, 0)
            audio.stop()
        }
    }

    func testMicrophoneWaitsForCaptureReadinessDuringInterruption() async {
        let opened = Counter()
        let audio = PSNativeAudio(settings: .init(voiceProcessingEnabled: false), sendMicrophone: { _, _ in 1 }, warning: { XCTFail($0) }, microphoneState: { if !$0 { opened.increment() } }, recordPermission: { true })
        defer { audio.stop() }
        NotificationCenter.default.post(name: AVAudioSession.interruptionNotification, object: nil, userInfo: [AVAudioSessionInterruptionTypeKey: AVAudioSession.InterruptionType.began.rawValue])
        XCTAssertTrue(audio.lifecycleSnapshot.interrupted)
        let accepted = await audio.setMicrophoneMuted(false)
        XCTAssertFalse(accepted)
        XCTAssertTrue(audio.lifecycleSnapshot.microphoneMuted)
        XCTAssertEqual(opened.value, 0)
    }

    func testOutputMuteReachesMixerAndSurvivesRebuild() throws {
        let audio = PSNativeAudio(session: 0, settings: .init(), warning: { XCTFail($0) }, microphoneState: { _ in })
        defer { audio.stop() }
        try audio.setOutputMuted(true)
        try withPacket(kind: 4, metadata: ["rate": 48000, "channels": 2], data: Data()) { audio.consume($0) }
        XCTAssertEqual(try XCTUnwrap(audio.lifecycleSnapshot.engine).mainMixerNode.outputVolume, 0)
        try audio.setOutputMuted(false)
        XCTAssertEqual(audio.lifecycleSnapshot.engine?.mainMixerNode.outputVolume, 1)
        try audio.setOutputMuted(true)
        audio.pause(muteMicrophone: true); audio.resume()
        XCTAssertEqual(try XCTUnwrap(audio.lifecycleSnapshot.engine).mainMixerNode.outputVolume, 0)
    }

    func testAudioInterruptionBlocksEveryRebuildEntryAndHonorsResumePermission() async throws {
        let audio = PSNativeAudio(session: 0, settings: .init(), warning: { XCTFail($0) }, microphoneState: { _ in })
        defer { audio.stop() }
        let center = NotificationCenter.default
        func interruption(_ type: AVAudioSession.InterruptionType, resume: Bool = false) {
            center.post(name: AVAudioSession.interruptionNotification, object: nil, userInfo: [
                AVAudioSessionInterruptionTypeKey: type.rawValue,
                AVAudioSessionInterruptionOptionKey: resume ? AVAudioSession.InterruptionOptions.shouldResume.rawValue : 0
            ])
        }
        interruption(.began)
        let stopped = audio.lifecycleSnapshot.epoch
        XCTAssertTrue(audio.lifecycleSnapshot.interrupted)
        try withPacket(kind: 4, metadata: ["rate": 48000, "channels": 2], data: Data()) { audio.consume($0) }
        center.post(name: AVAudioSession.routeChangeNotification, object: nil)
        center.post(name: AVAudioSession.mediaServicesWereResetNotification, object: nil)
        audio.resume()
        let muted = await audio.setMicrophoneMuted(true)
        XCTAssertTrue(muted)
        XCTAssertEqual(audio.lifecycleSnapshot.epoch, stopped)
        interruption(.ended)
        XCTAssertFalse(audio.lifecycleSnapshot.interrupted)
        XCTAssertFalse(audio.lifecycleSnapshot.resumeAllowed)
        center.post(name: AVAudioSession.routeChangeNotification, object: nil)
        XCTAssertEqual(audio.lifecycleSnapshot.epoch, stopped)
        audio.pause()
        let paused = audio.lifecycleSnapshot.epoch
        interruption(.ended, resume: true)
        XCTAssertTrue(audio.lifecycleSnapshot.resumeAllowed)
        XCTAssertEqual(audio.lifecycleSnapshot.epoch, paused)
    }

    func testRepeatedDecodeFailureTerminatesOncePerGeneration() throws {
        let terminal = expectation(description: "解码恢复预算耗尽")
        terminal.expectedFulfillmentCount = 2
        let decoder = PSVideoDecoder(statistics: .init(), output: { _ in XCTFail("损坏数据产生画面") }, rejected: { _, _ in }, failure: { _ in }, terminalFailure: { _, _ in terminal.fulfill() })
        defer { decoder.stop() }
        for generation: UInt64 in [1, 2] {
            for frame in 1...4 {
                try withPacket(kind: 3, generation: generation, metadata: ["profile": 0, "frame": frame, "independent": true], data: Data([0])) { decoder.consume($0) }
            }
        }
        wait(for: [terminal], timeout: 1)
    }

    func testSuccessfulDecodeResetsRecoveryBudget() async throws {
        let decoded = expectation(description: "恢复独立帧")
        let terminal = expectation(description: "后续三次独立帧恢复失败")
        let failures = Counter()
        let data = try Data(contentsOf: XCTUnwrap(Bundle(for: Self.self).url(forResource: "h264", withExtension: "h264", subdirectory: "Fixtures")))
        let decoder = PSVideoDecoder(statistics: .init(), output: { _ in decoded.fulfill() }, rejected: { _, _ in }, failure: { _ in }, terminalFailure: { _, _ in failures.increment(); terminal.fulfill() })
        defer { decoder.stop() }
        for frame in 1...2 { try withPacket(kind: 3, metadata: ["profile": 0, "frame": frame, "independent": true], data: Data([0])) { decoder.consume($0) } }
        try withPacket(kind: 2, metadata: ["profile": 0, "codec": "h264", "fps": 30], data: data) { decoder.consume($0) }
        try withPacket(kind: 3, metadata: ["profile": 0, "frame": 3, "independent": true], data: data) { decoder.consume($0) }
        await fulfillment(of: [decoded], timeout: 3)
        XCTAssertEqual(failures.value, 0)
        for frame in 4...5 { try withPacket(kind: 3, metadata: ["profile": 0, "frame": frame, "independent": true], data: Data([0])) { decoder.consume($0) } }
        XCTAssertEqual(failures.value, 0)
        try withPacket(kind: 3, metadata: ["profile": 0, "frame": 6, "independent": true], data: Data([0])) { decoder.consume($0) }
        await fulfillment(of: [terminal], timeout: 1)
        XCTAssertEqual(failures.value, 1)
    }

    func testPCMBufferPrefillUnderflowAndBoundedBacklog() throws {
        let ring = PSAudioRing()
        ring.configure(rate: 48000, channels: 2, bufferMs: 10)
        var pcm = Data()
        for index in 0..<480 {
            for sample in [Float(index) / 480, -Float(index) / 480] {
                var bits = sample.bitPattern.littleEndian
                withUnsafeBytes(of: &bits) { pcm.append(contentsOf: $0) }
            }
        }
        try withPacket(kind: 5, metadata: ["rate": 48000, "channels": 2, "samples": 480, "pcmFormat": "float32"], data: pcm) { try ring.append($0) }
        let format = try XCTUnwrap(AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 2))
        let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 960))
        buffer.frameLength = 960
        ring.render(frames: 960, buffers: buffer.mutableAudioBufferList)
        XCTAssertEqual(buffer.floatChannelData![0][240], 0.5, accuracy: 0.0001)
        XCTAssertEqual(buffer.floatChannelData![1][240], -0.5, accuracy: 0.0001)
        XCTAssertEqual(buffer.floatChannelData![0][500], 0)
        XCTAssertEqual(ring.snapshot().underruns, 1)
        for _ in 0..<20 { try withPacket(kind: 5, metadata: ["rate": 48000, "channels": 2, "samples": 480], data: pcm) { try ring.append($0) } }
        XCTAssertLessThanOrEqual(ring.snapshot().queuedMs, 50)
        XCTAssertGreaterThan(ring.snapshot().droppedFrames, 0)
        ring.flush()
        XCTAssertEqual(ring.snapshot().queuedMs, 0)
    }

    func testH264VideoToolboxAndMetalPresentation() async throws {
        try await samplePlayback(name: "h264", ext: "h264", codec: "h264", tenBit: false)
    }

    func testLatestFrameIsSelectedAfterDrawableAcquisition() async throws {
        let presented = expectation(description: "等待 drawable 时到达的新帧首次呈现")
        let statistics = PSMediaStatistics { stage, _, sequence, _, _, _ in
            if stage == "displaySubmit" { XCTAssertEqual(sequence, 2) }
        }
        let renderer = try PSMetalRenderer(statistics: statistics, failure: { _, error in XCTFail("\(error)") },
                                           presented: { _ in presented.fulfill() })
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 128, height: 72)
        let view = FrameArrivalView(frame: window.bounds)
        let controller = UIViewController()
        controller.view = view; window.rootViewController = controller; window.isHidden = false
        let layer = try XCTUnwrap(view.layer as? FrameArrivalLayer)
        layer.drawableSize = window.bounds.size
        defer { renderer.detach(); window.isHidden = true }

        var image: CVPixelBuffer?
        let attributes = [kCVPixelBufferMetalCompatibilityKey: true, kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary
        XCTAssertEqual(CVPixelBufferCreate(nil, 128, 72, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, attributes, &image), kCVReturnSuccess)
        let buffer = try XCTUnwrap(image)
        var description: CMVideoFormatDescription?
        XCTAssertEqual(CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: buffer, formatDescriptionOut: &description), noErr)
        let format = try XCTUnwrap(description)
        let now = psrc_mobile_clock_ns()
        func frame(_ sequence: UInt64) -> PSDecodedVideoFrame {
            .init(pixelBuffer: buffer, format: format, generation: 1, frame: UInt16(sequence), sequence: sequence,
                  measuredFirstReceiveNs: now, decodeSubmittedNs: now, decodeCompletedNs: now, codec: "h264", duration: 1.0 / 60)
        }
        let newer = frame(2)
        renderer.attach(layer)
        layer.onAcquire { renderer.enqueue(newer) }
        renderer.enqueue(frame(1))
        await fulfillment(of: [presented], timeout: 3)
        XCTAssertNotNil(statistics.snapshot().drawableWaitP95Ms)

        let timing = PSMediaStatistics()
        timing.beginRenderEpoch(1)
        timing.gpuCompleted(start: 0, end: 0, epoch: 1, frame: newer, submission: 1)
        XCTAssertNil(timing.snapshot().gpuExecutionP95Ms)
        timing.gpuCompleted(start: 1, end: 1.002, epoch: 1, frame: newer, submission: 1)
        XCTAssertEqual(try XCTUnwrap(timing.snapshot().gpuExecutionP95Ms), 2, accuracy: 0.001)
        timing.beginRenderEpoch(2)
        timing.gpuCompleted(start: 1, end: 2, epoch: 1, frame: newer, submission: 1)
        XCTAssertNil(timing.snapshot().gpuExecutionP95Ms)
    }

    func testFrameGenerationSharesSurfaceAndResetsOnHotSwitch() async throws {
        let first = Counter()
        let statistics = PSMediaStatistics()
        let renderer = try PSMetalRenderer(statistics: statistics, failure: { _, error in XCTFail("Metal: \(error)") },
                                           presented: { _ in first.increment() })
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 320, height: 180)
        let view = FrameArrivalView(frame: window.bounds)
        let controller = UIViewController()
        controller.view = view; window.rootViewController = controller; window.isHidden = false
        let layer = try XCTUnwrap(view.layer as? CAMetalLayer)
        layer.drawableSize = window.bounds.size
        defer { renderer.detach(); window.isHidden = true }
        let fixture = try PSFrameGenerationGPUProbe.frame(0, width: 320, height: 180, shift: 0, transfer: .sdr)
        func enqueue(_ sequence: UInt64, fps: Int = 30) {
            let now = psrc_media_clock_ns()
            renderer.enqueue(.init(pixelBuffer: fixture.pixelBuffer, format: fixture.format, generation: 1,
                frame: UInt16(sequence), sequence: sequence, measuredFirstReceiveNs: now, decodeSubmittedNs: now,
                decodeCompletedNs: now, codec: fixture.codec, duration: 1 / Double(fps)))
        }
        renderer.attach(layer)
        let display = PSFrameDisplayClock(targetTimestamp: CACurrentMediaTime(), interval: 1.0 / 60, maximumFPS: 60)
        renderer.updateDisplayClock(display)
        renderer.configure(.init(frameGeneration: .init(enabled: true, pacing: .smooth, requestedFPS: 30)))
        let start = ContinuousClock.now
        for i in 0..<90 {
            try await Task.sleep(until: start.advanced(by: .microseconds(i * 1_000_000 / 60)), clock: .continuous)
            if i.isMultiple(of: 2) { enqueue(UInt64(i / 2 + 1)) }
            renderer.displayTick()
        }
        let snapshot = statistics.snapshot()
        XCTAssertEqual(first.value, 1)
        XCTAssertEqual(layer.maximumDrawableCount, 3)
        XCTAssertEqual(snapshot.generationMode, "30->60"); XCTAssertGreaterThan(snapshot.generatedPresented, 0)
        XCTAssertEqual(snapshot.measuredLatencyCount, snapshot.presented)
        XCTAssertEqual(snapshot.generationWorkHeight, 180)
        enqueue(46, fps: 60)
        XCTAssertNil(renderer.preferredDisplayFPS)
        XCTAssertNil(statistics.snapshot().generationMode)
        renderer.configure(.init())
        enqueue(47)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(layer.maximumDrawableCount, 2); XCTAssertGreaterThan(statistics.snapshot().presented, snapshot.presented)
        XCTAssertFalse(statistics.snapshot().generatedInEpoch)
        renderer.setAcceptsFrames(false); renderer.reset(generation: 2)
        enqueue(48)
        XCTAssertNil(statistics.snapshot().lastPresentNs)
        XCTAssertEqual(first.value, 1)
    }

    func testMetalFXUsesVisiblePixelsAndBypassesNativeSize() {
        let source = SIMD2(1920, 1080)
        func layout(_ width: Int, _ height: Int, _ mode: PSVideoAspectMode) -> PSVideoRenderLayout {
            PSVideoRenderLayout(source: source, drawable: SIMD2(width, height), mode: mode)
        }
        let fit = layout(2732, 2048, .fit)
        XCTAssertEqual(fit.inputPixels, source)
        XCTAssertEqual(fit.outputPixels, SIMD2(2732, 1537))
        XCTAssertTrue(fit.upscales)
        XCTAssertFalse(layout(2400, 1080, .fit).upscales)
        XCTAssertFalse(layout(1280, 720, .fit).upscales)
        let fill = layout(1080, 1080, .fill)
        XCTAssertEqual(fill.inputPixels, SIMD2(1080, 1080))
        XCTAssertFalse(fill.upscales)
        let zoom = layout(1920, 1080, .zoom)
        XCTAssertTrue(zoom.upscales)
        XCTAssertEqual(zoom.inputPixels, SIMD2(1670, 939))
        XCTAssertEqual(zoom.outputPixels, source)
        XCTAssertFalse(layout(2560, 720, .stretch).upscales)
    }

    func testPeriodicStatusCoalescesAroundOrderedFeedback() async throws {
        let blocked = expectation(description: "首个快照等待界面")
        let gate = Permission(started: blocked)
        var received: [String] = []
        let delivery = PSStreamUIDelivery { event in
            switch event {
            case .status(let status, _, _):
                if status.receivedPackets == 1 { _ = await gate.request() }
                received.append(String(status.receivedPackets))
            case .packet(let packet): received.append("feedback-\(packet.kind)")
            default: XCTFail("意外事件")
            }
        }
        let statistics = PSMediaStatistics()
        func sample(_ count: UInt64, paused: Bool = false) -> PSNativeStatusSample {
            let status = PSNativeSessionStatus(snapshot: .init(phase: "streaming", controlReady: true, message: nil,
                recovery: .init(interrupted: false, resumeAttempt: 0, resumeAttemptLimit: 3, interruptionReason: nil)),
                loginPinRequested: nil, paused: paused, displayProhibited: false, route: "direct", rttMs: 3,
                bitrateKbps: 0, receivedPackets: count, lostPackets: 0, recoveredUnits: 0, lostFrames: 0, queueDropped: 0, protocolDropped: 0)
            return .init(status: status, media: statistics.sample(), audio: .init())
        }
        delivery.publish(sample(1))
        await fulfillment(of: [blocked], timeout: 2)
        delivery.publish(sample(2)); delivery.publish(sample(3))
        var feedback: PSNativeMediaPacket?
        try withPacket(kind: 9, metadata: [:], data: Data()) { feedback = $0 }
        await delivery.publishFeedback(try XCTUnwrap(feedback))
        delivery.publish(sample(4)); delivery.publish(sample(5))
        gate.allow()
        await delivery.flush()
        XCTAssertEqual(received, ["1", "3", "feedback-9", "5"])
        XCTAssertTrue(sample(2).status.hasSameControlState(as: sample(1).status))
        XCTAssertFalse(sample(2, paused: true).status.hasSameControlState(as: sample(1).status))
    }
    func testMain10HDRVideoToolboxAndMetalPresentation() async throws {
        try await samplePlayback(name: "hdr", ext: "hevc", codec: "hevcHdr", tenBit: true)
    }

    func testMetalFXH264AndMain10HDRPresentation() async throws {
        try await samplePlayback(name: "h264", ext: "h264", codec: "h264", tenBit: false, preset: .metalFX)
        try await samplePlayback(name: "hdr", ext: "hevc", codec: "hevcHdr", tenBit: true, preset: .metalFX)
    }

    func testDebandH264AndMetalFXMain10HDRPresentation() async throws {
        try await samplePlayback(name: "h264", ext: "h264", codec: "h264", tenBit: false, deband: .light)
        try await samplePlayback(name: "hdr", ext: "hevc", codec: "hevcHdr", tenBit: true, preset: .metalFX, deband: .standard)
    }

    private func samplePlayback(name: String, ext: String, codec: String, tenBit: Bool, preset: PSMetalRenderPreset = .balanced, deband: PSVideoDebandMode = .off) async throws {
        let url = try XCTUnwrap(Bundle(for: Self.self).url(forResource: name, withExtension: ext, subdirectory: "Fixtures"))
        let data = try Data(contentsOf: url)
        let decoded = expectation(description: "VideoToolbox 输出 IOSurface")
        let presented = expectation(description: "Metal drawable 实际呈现")
        let statistics = PSMediaStatistics()
        let renderer = try PSMetalRenderer(statistics: statistics, failure: { _, error in XCTFail("Metal: \(error)") }, presented: { _ in presented.fulfill() })
        renderer.configure(.init(preset: preset, headroom: tenBit ? 2 : 1, deband: deband))
        let view = PSMetalView(renderer: renderer, headroomChanged: { _ in })
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 320, height: 180)
        let controller = UIViewController(); controller.view = view
        window.rootViewController = controller; window.isHidden = false
        view.frame = window.bounds; view.layoutIfNeeded()
        // 测试窗口先完成一次布局与空画面提交，再注入独立帧。
        try await Task.sleep(for: .milliseconds(50))
        let decoder = PSVideoDecoder(statistics: statistics, output: { frame in
            XCTAssertNotNil(CVPixelBufferGetIOSurface(frame.pixelBuffer))
            XCTAssertEqual(CVPixelBufferGetWidth(frame.pixelBuffer), 128)
            XCTAssertEqual(CVPixelBufferGetHeight(frame.pixelBuffer), 72)
            if tenBit { XCTAssertTrue([kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange].contains(CVPixelBufferGetPixelFormatType(frame.pixelBuffer))) }
            renderer.enqueue(frame); decoded.fulfill()
        }, rejected: { _, _ in XCTFail("有效样本被拒绝") }, failure: { error in XCTFail("VideoToolbox: \(error)") })
        defer { decoder.stop(); view.stop(); window.isHidden = true }
        try withPacket(kind: 2, metadata: ["profile": 0, "codec": codec, "fps": 30], data: data) { decoder.consume($0) }
        try withPacket(kind: 3, metadata: ["profile": 0, "frame": 1, "independent": true, "firstReceiveNs": psrc_mobile_clock_ns()], data: data) { decoder.consume($0) }
        await fulfillment(of: [decoded, presented], timeout: 3)
        XCTAssertEqual(statistics.snapshot().cpuPixelCopies, 0)
        XCTAssertEqual(statistics.snapshot().decoded, 1)
        XCTAssertEqual(statistics.snapshot().presented, 1, String(describing: statistics.snapshot()))
        var usesScaler = false
#if canImport(MetalFX)
        usesScaler = preset == .metalFX && MTLFXSpatialScalerDescriptor.supportsDevice(renderer.device)
#endif
        let passes: UInt64 = (usesScaler ? 3 : 1) + (deband == .off ? 0 : 1)
        let snapshot = statistics.snapshot()
        XCTAssertEqual(snapshot.gpuPasses, passes)
        XCTAssertEqual(snapshot.codec, tenBit ? "HEVC" : "H.264")
        XCTAssertEqual(snapshot.metalFXActive, usesScaler)
        XCTAssertEqual(snapshot.outputWidth, Int((view.layer as? CAMetalLayer)?.drawableSize.width ?? 0))
        XCTAssertGreaterThan(snapshot.outputHeight, 0)
        XCTAssertEqual(snapshot.localLatencySamples, 1)
        XCTAssertEqual(try XCTUnwrap(snapshot.localLatencyMeanMs), try XCTUnwrap(snapshot.localLatencyP95Ms))
        XCTAssertGreaterThanOrEqual(try XCTUnwrap(snapshot.localLatencyMeanMs), snapshot.submitToPresentP95Ms)
    }
}

