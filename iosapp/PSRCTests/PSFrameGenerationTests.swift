import Metal
import XCTest
@testable import PSRC

final class PSFrameGenerationTests: XCTestCase {
    func testTakionCadencePacingGapAndReanchors() throws {
        for fps in [30, 60] {
            let period = 0.5 / Double(fps)
            let clock = PSFrameDisplayClock(targetTimestamp: 10, interval: period, maximumFPS: 120)
            for pacing in PSFrameGenerationPacing.allCases {
                var timeline = PSFramePresentationScheduler(fps: fps, pacing: pacing)
                let a = try XCTUnwrap(timeline.admit(sequence: 65_535, now: 10, clock: clock))
                let expectedSlots = pacing.leadCycles.rounded(.up)
                XCTAssertEqual(a.original - 10, period * expectedSlots, accuracy: 1e-6)
                XCTAssertNil(a.midpoint)
                timeline.submitted(target: a.original, originalSequence: 65_535)
                let bNow = 10 + 2 * period
                let b = try XCTUnwrap(timeline.admit(sequence: 65_536, now: bNow, clock: clock))
                XCTAssertEqual(b.original - a.original, 2 * period, accuracy: 1e-6)
                let midpoint = try XCTUnwrap(b.midpoint)
                XCTAssertEqual(midpoint - a.original, period, accuracy: 1e-6)
                // 包含 lowLatency 在内的三档前瞻都必须为光流留出严格大于 0 的中点计算窗口。
                XCTAssertGreaterThan(midpoint - bNow, period * 0.5)
                XCTAssertNil(timeline.admit(sequence: 65_535, now: bNow, clock: clock))
                let gap = try XCTUnwrap(timeline.admit(sequence: 65_538, now: 10 + 6 * period, clock: clock))
                XCTAssertTrue(gap.sourceGap); XCTAssertNil(gap.midpoint)
                let late = try XCTUnwrap(timeline.admit(sequence: 65_539, now: 10.45, clock: clock))
                XCTAssertEqual(late.correction, .behind); XCTAssertNil(late.midpoint)
                XCTAssertGreaterThan(late.original, 10.45)
                timeline.submitted(target: late.original, originalSequence: 65_539)
                let ahead = try XCTUnwrap(timeline.admit(sequence: 65_550, now: 10.451, clock: clock))
                XCTAssertEqual(ahead.correction, .ahead); XCTAssertNil(ahead.midpoint)
                XCTAssertGreaterThan(ahead.original, late.original)
                XCTAssertLessThan(ahead.original - 10.451, period * (expectedSlots + 2))
            }
            // 验证固定扫描偏置不引起 advance 正反馈发散，且晚格收敛、早格回退、异常停顿忽略。
            var clockLearning = PSFramePresentationScheduler(fps: fps, pacing: .balanced)
            for i in 1...50 {
                clockLearning.presented(target: Double(i), actual: Double(i) + 0.002)
            }
            XCTAssertEqual(clockLearning.advance, 0, accuracy: 1e-6)
            let cap = min(period * 0.35, 0.004)
            for i in 51...70 {
                clockLearning.presented(target: Double(i), actual: Double(i) + period)
            }
            XCTAssertEqual(clockLearning.advance, cap, accuracy: 1e-6)
            for i in 71...80 {
                clockLearning.presented(target: Double(i), actual: Double(i) + 0.001)
            }
            XCTAssertEqual(clockLearning.advance, cap, accuracy: 1e-6)
            clockLearning.presented(target: 81, actual: 81 - period)
            XCTAssertLessThan(clockLearning.advance, cap)
            let afterBackoff = clockLearning.advance
            clockLearning.presented(target: 82, actual: 82.45)
            XCTAssertEqual(clockLearning.advance, afterBackoff, accuracy: 1e-6)
        }
        let screen = PSFrameDisplayClock(targetTimestamp: 0, interval: 1.0 / 60, maximumFPS: 60)
        XCTAssertTrue(screen.supportsCadence(60)); XCTAssertFalse(screen.supportsCadence(120))
    }

    func testSharedFourSourceCapacityPreservesWorkingPairAndNewestOriginal() throws {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        let a = try PSFrameGenerationGPUProbe.frame(1, width: 128, height: 72, shift: 0, transfer: .sdr)
        let statistics = PSMediaStatistics()
        let engine = PSFrameInterpolator(source: .init(a), options: .init(enabled: true, pacing: .balanced),
                                         device: device, statistics: statistics)
        let clock = PSFrameDisplayClock(targetTimestamp: 10, interval: 1.0 / 60, maximumFPS: 60)
        for i in 1...8 {
            let frame = PSDecodedVideoFrame(pixelBuffer: a.pixelBuffer, format: a.format, generation: 1, frame: UInt16(i),
                sequence: UInt64(i), measuredFirstReceiveNs: nil, decodeSubmittedNs: 1, decodeCompletedNs: 2, codec: a.codec, duration: a.duration)
            // 刻意保留交接中的 1/2，让后续六帧竞争剩余两个位置。
            engine.enqueue(frame, settings: .init(), now: 10 + Double(i - 1) / 30, clock: clock) { _ in }
        }
        XCTAssertEqual(statistics.snapshot().candidateReplaced, 4)
        let first = try XCTUnwrap(engine.take(now: 10.032, clock: clock, settings: .init()))
        XCTAssertEqual(first.frame.sequence, 1)
        engine.scheduler.submitted(target: first.target, originalSequence: 1)
        let second = try XCTUnwrap(engine.take(now: 10.065, clock: clock, settings: .init()))
        XCTAssertEqual(second.frame.sequence, 2)
        engine.scheduler.submitted(target: second.target, originalSequence: 2)
        let latest = try XCTUnwrap(engine.take(now: 10.45, clock: clock, settings: .init()))
        XCTAssertEqual(latest.frame.sequence, 8)
        XCTAssertNil(latest.texture); XCTAssertGreaterThan(latest.target, 10.45)
    }

    func testAutomaticBudgetAndManualSourceCaps() {
        let size = SIMD2(1920, 1080)
        var budget = PSFrameGenerationBudget()
        XCTAssertEqual(budget.workSize(source: size, preference: .automatic, thermal: .nominal), SIMD2(1280, 720))
        for _ in 0..<3 { budget.observe(flowMs: 6, renderMs: 3, fps: 60, metalFX: true) }
        XCTAssertTrue(budget.reduceMetalFX)
        XCTAssertFalse(budget.admits(thermal: .nominal)); XCTAssertTrue(budget.admits(thermal: .nominal))
        XCTAssertEqual(budget.workSize(source: size, preference: .automatic, thermal: .nominal), SIMD2(960, 540))
        XCTAssertEqual(budget.workSize(source: size, preference: .p1080, thermal: .serious), size)
        for _ in 0..<270 { budget.observe(flowMs: 1, renderMs: 1, fps: 60, metalFX: true) }
        XCTAssertFalse(budget.reduceMetalFX)
        XCTAssertEqual(budget.workSize(source: size, preference: .automatic, thermal: .nominal), size)
        XCTAssertEqual(budget.workSize(source: size, preference: .automatic, thermal: .serious), SIMD2(960, 540))
        XCTAssertFalse(budget.admits(thermal: .critical))
        for preference in PSFrameGenerationResolution.allCases {
            XCTAssertEqual(budget.workSize(source: SIMD2(640, 360), preference: preference, thermal: .nominal), SIMD2(640, 360))
        }
    }

    func testLegacyConfigAndHotSettings() async throws {
        for target in PSStreamTargetProfile.allCases {
            var config = PSVideoTargetConfig.defaults(for: target)
            var json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(config)) as? [String: Any])
            for key in ["frameGenerationEnabled", "frameGenerationPacing", "frameGenerationResolution"] { json.removeValue(forKey: key) }
            let migrated = try JSONDecoder().decode(PSVideoTargetConfig.self, from: JSONSerialization.data(withJSONObject: json))
            XCTAssertEqual(migrated, config); XCTAssertFalse(migrated.frameGenerationEnabled)
            XCTAssertEqual(migrated.frameGenerationPacing, .balanced); XCTAssertEqual(migrated.frameGenerationResolution, .p720)
            config.frameGenerationEnabled = true; config.frameGenerationPacing = .smooth; config.frameGenerationResolution = .automatic
            XCTAssertEqual(try JSONDecoder().decode(PSVideoTargetConfig.self, from: JSONEncoder().encode(config)), config)
        }
        await MainActor.run {
            let store = PSRCStreamStore()
            store.frameGenerationEnabled = true; store.frameGenerationPacing = .lowLatency; store.frameGenerationResolution = .p540
            XCTAssertTrue(store.metricContent().target.frameGenerationEnabled)
            XCTAssertEqual(store.metricContent().target.frameGenerationPacing, .lowLatency)
            XCTAssertEqual(store.metricContent().target.frameGenerationResolution, .p540)
        }
    }

    func testActualPresentationWindowAndHUD() {
        var media = PSMediaStatistics.Snapshot()
        let old = PSFramePresentationCounts(media)
        media.presented = 30; media.generatedPresented = 28; media.generationMode = "30->60"; media.generatedInEpoch = true
        media.measuredLatencyCount = 30; media.measuredLatencySumMs = 30 * 42
        let window = PSFramePresentationCounts(media).window(since: old, seconds: 1)
        XCTAssertEqual(window.fps, 30); XCTAssertEqual(window.genFPS, 58); XCTAssertEqual(window.latencyMs, 42)
        var telemetry = PSStreamTelemetry(sampledAtNs: 1, windowMs: 1000, fps: window.fps, genFPS: window.genFPS, frameLatencyMs: window.latencyMs)
        telemetry.media = media
        var config = PSVideoTargetConfig.defaults(for: .ps5)
        func content() -> PSStreamMetricContent {
            .init(sample: telemetry, milestones: .init(), now: 1, host: nil, target: config, audioSettings: .init(), displayProhibited: false)
        }
        XCTAssertFalse(content().hudCompact.contains("Gen FPS"))
        XCTAssertEqual(content().rows.first { $0.id == "stream.stats.gen_fps" }?.value, "—")
        config.frameGenerationEnabled = true
        for hud in [content().hudCompact, content().hudStandard, content().hudFull] {
            XCTAssertTrue(hud.contains("30 FPS")); XCTAssertTrue(hud.contains("58 Gen FPS")); XCTAssertTrue(hud.contains("42.0 ms"))
        }
        XCTAssertEqual(content().rows.first { $0.id == "stream.stats.frame_latency" }?.value, "42.0 ms")
        media.presentationSource = "gpuCompleted"
        XCTAssertNil(PSFramePresentationCounts(media).window(since: old, seconds: 1).genFPS)
        media.renderEpoch += 1
        XCTAssertNil(PSFramePresentationCounts(media).window(since: old, seconds: 1).generatedDelta)
    }

    func testLowLatencyPacingTriggersGenerationAndDoesNotPreIssueOriginal() throws {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        for fps in [30, 60] {
            let period = 0.5 / Double(fps)
            let fixture = try PSFrameGenerationGPUProbe.frame(1, width: 128, height: 72, shift: 0, transfer: .sdr, fps: fps)
            let statistics = PSMediaStatistics()
            let engine = PSFrameInterpolator(source: .init(fixture),
                                             options: .init(enabled: true, pacing: .lowLatency, resolution: .p540, requestedFPS: fps),
                                             device: device, statistics: statistics)
            let clock = PSFrameDisplayClock(targetTimestamp: 10, interval: period, maximumFPS: fps * 2)
            func makeFrame(_ seq: UInt64) -> PSDecodedVideoFrame {
                PSDecodedVideoFrame(pixelBuffer: fixture.pixelBuffer, format: fixture.format, generation: 1,
                                    frame: UInt16(seq), sequence: seq, measuredFirstReceiveNs: nil,
                                    decodeSubmittedNs: 1, decodeCompletedNs: 2, codec: fixture.codec, duration: fixture.duration)
            }
            // 在相位偏移 0.35P 的严苛到达点，lowLatency 仍应正常排队光流而非因 0ms 余量触发 deadline。
            let t1 = 10 + 0.35 * period
            engine.enqueue(makeFrame(1), settings: .init(), now: t1, clock: clock) { _ in }
            let first = try XCTUnwrap(engine.take(now: 10 + 1.5 * period, clock: clock, settings: .init()))
            XCTAssertEqual(first.frame.sequence, 1)
            // 模拟首帧晚醒推迟到下一格（覆盖帧 2 的中点槽位）。
            let delayedCommit = first.target + period
            engine.scheduler.submitted(target: delayedCommit, originalSequence: 1)

            let t2 = t1 + 2 * period
            engine.enqueue(makeFrame(2), settings: .init(), now: t2, clock: clock) { _ in }
            XCTAssertEqual(statistics.snapshot().generationExpired, 0)
            // 此时帧 2 中点已被 delayedCommit 覆盖，但帧 2 原帧尚未到 lead 窗口，canIssue 与 take 必须一致拒绝提前发出。
            XCTAssertFalse(engine.isDue(now: t2))
            XCTAssertNil(engine.take(now: t2, clock: clock, settings: .init()))
            // 当时间进入帧 2 原帧的 lead 窗口后，才应丢弃失效中点并按期发出原帧 2。
            let dueOriginal = delayedCommit + 0.5 * period
            XCTAssertTrue(engine.isDue(now: dueOriginal))
            let second = try XCTUnwrap(engine.take(now: dueOriginal, clock: clock, settings: .init()))
            XCTAssertEqual(second.frame.sequence, 2)
            XCTAssertNil(second.texture)
        }
    }

    @MainActor
    func testNonStructuralSettingsPreserveEpochAndThrottledCadenceFallsBack() throws {
        let statistics = PSMediaStatistics()
        let renderer = try PSMetalRenderer(statistics: statistics, failure: { _, error in XCTFail("Metal: \(error)") }, presented: { _ in })
        let layer = CAMetalLayer()
        layer.drawableSize = CGSize(width: 320, height: 180)
        renderer.attach(layer)
        defer { renderer.detach() }

        let clock120 = PSFrameDisplayClock(targetTimestamp: CACurrentMediaTime(), interval: 1.0 / 120, maximumFPS: 120)
        renderer.updateDisplayClock(clock120)
        var settings = PSMetalRenderer.Settings(
            aspect: .fit, preset: .balanced, displayP3: true, sharpening: 0.35,
            toneMapping: .automatic, headroom: 3.0, deband: .off,
            frameGeneration: .init(enabled: true, pacing: .balanced, resolution: .p720, requestedFPS: 60))
        renderer.configure(settings)
        let fixture = try PSFrameGenerationGPUProbe.frame(1, width: 128, height: 72, shift: 0, transfer: .pq, fps: 60)
        renderer.enqueue(fixture)
        let epochAfterStart = statistics.snapshot().renderEpoch
        XCTAssertEqual(statistics.snapshot().generationMode, "60->120")

        // HDR headroom 连续微调、锐化、纵横比、去色带及中间帧工作分辨率热切换都不应销毁插帧器或重置 epoch。
        settings.headroom = 2.85
        renderer.configure(settings)
        settings.sharpening = 0.5
        settings.aspect = .fill
        settings.deband = .light
        settings.frameGeneration.resolution = .p540
        renderer.configure(settings)
        XCTAssertEqual(statistics.snapshot().renderEpoch, epochAfterStart)
        XCTAssertEqual(statistics.snapshot().generationMode, "60->120")
        XCTAssertEqual(statistics.snapshot().generationPreference, PSFrameGenerationResolution.p540.rawValue)

        // 模拟 ProMotion 在低电量模式下持续以 60Hz 刷新（maximumFPS=120 但 interval=1/60）：12 帧后自动回退原帧直通。
        let throttled = PSFrameDisplayClock(targetTimestamp: CACurrentMediaTime(), interval: 1.0 / 60, maximumFPS: 120)
        for _ in 0..<12 { renderer.updateDisplayClock(throttled) }
        XCTAssertGreaterThan(statistics.snapshot().renderEpoch, epochAfterStart)
        XCTAssertNil(statistics.snapshot().generationMode)
        XCTAssertEqual(statistics.snapshot().generationLastSkip, PSFrameInterpolator.Skip.displayRate.rawValue)
        XCTAssertEqual(renderer.preferredDisplayFPS, 120)

        // 恢复 120Hz 刷新率后自动重新激活插帧。
        renderer.updateDisplayClock(clock120)
        let nextFrame = PSDecodedVideoFrame(pixelBuffer: fixture.pixelBuffer, format: fixture.format, generation: 1,
                                            frame: 2, sequence: 2, measuredFirstReceiveNs: nil,
                                            decodeSubmittedNs: 1, decodeCompletedNs: 2, codec: fixture.codec, duration: fixture.duration)
        renderer.enqueue(nextFrame)
        XCTAssertEqual(statistics.snapshot().generationMode, "60->120")
    }
}
