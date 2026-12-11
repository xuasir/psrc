import CoreMedia
import CoreVideo
import Foundation
@preconcurrency import Metal
import QuartzCore

struct PSFrameGenerationBudget {
    private(set) var automaticHeight = 720
    private(set) var reduceMetalFX = false
    private var overloaded = 0
    private var comfortable = 0
    private(set) var skipNext = false

    mutating func observe(flowMs: Double, renderMs: Double, fps: Int, metalFX: Bool) {
        let slot = 500 / Double(fps)
        let cost = flowMs + renderMs
        let pressure = cost > slot * 0.85
        overloaded = pressure ? overloaded + 1 : 0
        comfortable = cost < slot * 0.5 ? comfortable + 1 : 0
        if overloaded >= 3 {
            automaticHeight = automaticHeight > 720 ? 720 : 540
            reduceMetalFX = fps == 60 && metalFX
            skipNext = cost >= slot
            overloaded = 0
        } else if comfortable >= 90 {
            if reduceMetalFX { reduceMetalFX = false }
            else { automaticHeight = automaticHeight < 720 ? 720 : 1080 }
            comfortable = 0
        }
    }

    mutating func admits(thermal: ProcessInfo.ThermalState) -> Bool {
        if thermal == .critical { return false }
        if skipNext { skipNext = false; return false }
        return true
    }

    func workSize(source: SIMD2<Int>, preference: PSFrameGenerationResolution,
                  thermal: ProcessInfo.ThermalState) -> SIMD2<Int> {
        let height: Int = switch preference {
        case .automatic: thermal == .serious || thermal == .critical ? 540 : automaticHeight
        case .p540: 540
        case .p720: 720
        case .p1080: 1080
        }
        guard source.y > height else { return source }
        let width = Int((Double(source.x * height) / Double(source.y)).rounded())
        return SIMD2(max(2, width / 2 * 2), height)
    }
}

/// 每个渲染代次独占一个工作器。创建 PSO、分配纹理和编码均离开解码回调与渲染队列。
private final class PSFrameGenerationWorker: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.xuasir.psrc.video.flow", qos: .userInitiated)
    private let device: any MTLDevice
    private var processor: PSOpticalFlowFrameProcessor?
    init(device: any MTLDevice) { self.device = device }

    func generate(previous: PSDecodedVideoFrame, current: PSDecodedVideoFrame, size: SIMD2<Int>,
                  settings: PSMetalRenderer.Settings, fps: Int,
                  completion: @escaping @Sendable (Result<PSFrameGenerationOutput, Error>) -> Void) {
        queue.async { [weak self] in
            guard let self else { return }
            do {
                if processor?.workWidth != size.x || processor?.workHeight != size.y {
                    processor = try PSOpticalFlowFrameProcessor(device: device, workWidth: size.x, workHeight: size.y)
                }
                let uniforms = PSVideoColor.uniforms(frame: current, displayP3: settings.displayP3,
                    headroom: settings.toneMapping == .sdr ? 1 : settings.headroom, sharpening: 0,
                    quality: false, deband: settings.deband)
                processor?.generateAsync(previous: previous, current: current, uniforms: uniforms,
                    isHighFrameRate: fps == 60, completion: completion)
            } catch { completion(.failure(error)) }
        }
    }
}

/// 调度状态由渲染器的锁保护。解码入口与待播列表共用四个原帧位置，工作器同一时刻只接一对。
final class PSFrameInterpolator: @unchecked Sendable {
    struct Options: Sendable, Equatable {
        var enabled = false
        var pacing: PSFrameGenerationPacing = .balanced
        var resolution: PSFrameGenerationResolution = .p720
        var requestedFPS = 60
    }

    enum Skip: String {
        case displayRate, sourceGap, phaseAhead, phaseBehind, workSize, deadline, busy, pressure, sceneCut, failure
        var localizationKey: String { "video.generation.skip." + rawValue }
    }

    struct Source: Equatable {
        let size: SIMD2<Int>
        let format: OSType
        let description: CMFormatDescription
        let codec: String
        let fps: Int
        init(_ frame: PSDecodedVideoFrame) {
            size = SIMD2(CVPixelBufferGetWidth(frame.pixelBuffer), CVPixelBufferGetHeight(frame.pixelBuffer))
            format = CVPixelBufferGetPixelFormatType(frame.pixelBuffer)
            description = frame.format
            codec = frame.codec
            // duration 直接来自解码元数据的 profile.fps。
            fps = frame.duration == 1.0 / 60 ? 60 : frame.duration == 1.0 / 30 ? 30 : 0
        }
        static func == (lhs: Self, rhs: Self) -> Bool {
            lhs.size == rhs.size && lhs.format == rhs.format && lhs.fps == rhs.fps && lhs.codec == rhs.codec
                && CMFormatDescriptionEqual(lhs.description, otherFormatDescription: rhs.description)
        }
    }

    struct Ticket: Sendable {
        let frame: PSDecodedVideoFrame
        let texture: PSGeneratedTextureLease?
        var target: Double
        var request: Double
        let useMetalFX: Bool
    }

    private struct Slot {
        let frame: PSDecodedVideoFrame
        let target: Double
        var midpoint: Double?
        var texture: PSGeneratedTextureLease?
        var issued = false
    }

    let source: Source
    private(set) var options: Options
    var scheduler: PSFramePresentationScheduler
    private let worker: PSFrameGenerationWorker
    private let statistics: PSMediaStatistics
    private var slots: [Slot] = []
    private(set) var unavailable = false
    private var workingPair: ClosedRange<UInt64>?
    private var budget = PSFrameGenerationBudget()
    private var renderCostMs = 0.0
    private var previousSize: SIMD2<Int>?
    private var thermal = ProcessInfo.ThermalState.nominal
    var latest: PSDecodedVideoFrame? { slots.last?.frame }
    var pending: Bool { slots.contains { !$0.issued } }

    init(source: Source, options: Options, device: any MTLDevice, statistics: PSMediaStatistics) {
        self.source = source; self.options = options; self.statistics = statistics
        scheduler = .init(fps: source.fps, pacing: options.pacing)
        worker = .init(device: device)
        statistics.update { $0.generationMode = "\(source.fps)->\(source.fps * 2)" }
    }

    func updateOptions(_ options: Options) {
        self.options = options
    }
    func enqueue(_ frame: PSDecodedVideoFrame, settings: PSMetalRenderer.Settings, now: Double,
                 clock: PSFrameDisplayClock,
                 completion: @escaping @Sendable (Result<PSFrameGenerationOutput, Error>) -> Void) {
        guard let plan = scheduler.admit(sequence: frame.sequence, now: now, clock: clock) else { return }
        let previous = latest
        // 已交给光流的 A/B 受保护。被替换的原帧会连同依赖它的中点一起撤销。
        slots.removeAll { $0.issued && $0.frame.sequence != previous?.sequence && workingPair?.contains($0.frame.sequence) != true }
        if slots.count == 4, let oldest = slots.firstIndex(where: { workingPair?.contains($0.frame.sequence) != true }) {
            let removed = slots.remove(at: oldest).frame.sequence
            if let dependent = slots.firstIndex(where: { $0.frame.sequence == removed &+ 1 }) {
                slots[dependent].midpoint = nil; slots[dependent].texture = nil
            }
            statistics.update { $0.candidateReplaced += 1 }
        }
        slots.append(Slot(frame: frame, target: plan.original))
        thermal = ProcessInfo.processInfo.thermalState
        let size = budget.workSize(source: source.size, preference: options.resolution, thermal: thermal)
        let changed = previousSize != nil && previousSize != size
        previousSize = size
        statistics.update {
            $0.generationWorkHeight = size.y; $0.generationWorkWidth = size.x
            $0.generatedMetalFXReduced = shouldReduceMetalFX(settings)
            if plan.sourceGap { $0.sourceGap += 1; $0.generationLastSkip = Skip.sourceGap.rawValue }
            if plan.correction == .ahead { $0.phaseAheadReanchor += 1; $0.generationLastSkip = Skip.phaseAhead.rawValue }
            if plan.correction == .behind { $0.phaseBehindReanchor += 1; $0.generationLastSkip = Skip.phaseBehind.rawValue }
            if changed { $0.generationLastSkip = Skip.workSize.rawValue }
        }
        guard let previous, let midpoint = plan.midpoint, !changed else { return }
        guard clock.supportsCadence(source.fps * 2) else {
            statistics.update { $0.generationLastSkip = Skip.displayRate.rawValue }
            return
        }
        guard workingPair == nil else {
            statistics.update { $0.generationPressureSkips += 1; $0.generationLastSkip = Skip.busy.rawValue }
            return
        }
        guard midpoint > now + scheduler.advance else {
            statistics.update { $0.generationExpired += 1; $0.generationLastSkip = Skip.deadline.rawValue }
            return
        }
        guard budget.admits(thermal: thermal) else {
            statistics.update { $0.generationPressureSkips += 1; $0.generationLastSkip = Skip.pressure.rawValue }
            return
        }
        workingPair = previous.sequence...frame.sequence
        slots[slots.count - 1].midpoint = midpoint
        worker.generate(previous: previous, current: frame, size: size, settings: settings,
                        fps: source.fps, completion: completion)
    }

    func completed(sequence: UInt64, result: Result<PSFrameGenerationOutput, Error>, now: Double, metalFX: Bool) {
        guard workingPair?.upperBound == sequence else { return }
        workingPair = nil
        let index = slots.firstIndex { $0.frame.sequence == sequence && !$0.issued }
        switch result {
        case .success(let output):
            if let ms = output.timing.gpuTotalMs {
                statistics.flowCompleted(ms: ms)
                budget.observe(flowMs: ms, renderMs: renderCostMs, fps: source.fps, metalFX: metalFX)
            }
            if output.timing.sceneCut {
                statistics.update { $0.sceneCut += 1; $0.generationLastSkip = Skip.sceneCut.rawValue }
            } else if let index, let time = slots[index].midpoint, now <= time - scheduler.advance, let lease = output.lease {
                slots[index].texture = lease
                return
            } else if let index, slots[index].midpoint != nil {
                statistics.update { $0.generationExpired += 1; $0.generationLastSkip = Skip.deadline.rawValue }
            }
        case .failure(let error):
            let failure = error as? PSOpticalFlowFrameProcessor.Failure
            unavailable = failure != .busy && failure != .outputPoolExhausted
            statistics.update { $0.generationFailures += 1; $0.generationLastSkip = Skip.failure.rawValue }
        }
        if let index { slots[index].midpoint = nil }
    }

    private func shouldReduceMetalFX(_ settings: PSMetalRenderer.Settings) -> Bool {
        settings.preset == .metalFX && source.fps == 60 && (budget.reduceMetalFX || thermal == .serious || thermal == .critical)
    }

    func rendered(ms: Double) { renderCostMs = renderCostMs == 0 ? ms : renderCostMs * 0.85 + ms * 0.15 }

    private func midpointEligible(_ slot: Slot, now: Double) -> Bool {
        guard let midpoint = slot.midpoint,
              now < midpoint - scheduler.advance,
              scheduler.committedSequence == slot.frame.sequence - 1,
              midpoint > (scheduler.committedTarget ?? -1)
        else { return false }
        return true
    }

    private func canIssue(_ slot: Slot, now: Double) -> Bool {
        let lead = scheduler.period * 1.05 + scheduler.advance
        if let midpoint = slot.midpoint, midpointEligible(slot, now: now) {
            return slot.texture != nil && midpoint <= now + lead
        }
        return slot.target <= now + lead
    }

    func isDue(now: Double) -> Bool {
        guard let slot = slots.first(where: { !$0.issued }) else { return false }
        return canIssue(slot, now: now)
    }

    func take(now: Double, clock: PSFrameDisplayClock, settings: PSMetalRenderer.Settings) -> Ticket? {
        guard var index = slots.firstIndex(where: { !$0.issued }), canIssue(slots[index], now: now) else { return nil }
        // 线程晚醒时把最新可播原帧送往下一格，旧中点不能挤占原帧的机会。
        if let newestDue = slots.lastIndex(where: { !$0.issued && $0.target <= now }), newestDue > index {
            for i in index..<newestDue {
                slots[i].issued = true; slots[i].texture = nil; slots[i].midpoint = nil
            }
            statistics.update { $0.candidateReplaced += UInt64(newestDue - index) }
            index = newestDue
        }
        let slot = slots[index]
        slots[index].texture = nil; slots[index].midpoint = nil
        if let midpoint = slot.midpoint, let texture = slot.texture, midpointEligible(slot, now: now) {
            return Ticket(frame: slot.frame, texture: texture, target: midpoint, request: midpoint - scheduler.advance,
                          useMetalFX: !shouldReduceMetalFX(settings))
        }
        if slot.midpoint != nil { statistics.update { $0.generationExpired += 1; $0.generationLastSkip = Skip.deadline.rawValue } }
        let lead = scheduler.period * 1.05 + scheduler.advance
        guard slot.target <= now + lead else { return nil }
        slots[index].issued = true
        let target = max(slot.target, scheduler.earliestSlot(now: now, clock: clock))
        return Ticket(frame: slot.frame, texture: nil, target: target, request: target - scheduler.advance, useMetalFX: true)
    }
}
