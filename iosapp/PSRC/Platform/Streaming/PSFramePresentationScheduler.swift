import Foundation

/// CADisplayLink 与 Metal 的 atTime / presentedTime 共用 Core Animation 主机时钟（秒）。
struct PSFrameDisplayClock: Sendable {
    var targetTimestamp: Double = 0
    var interval: Double = 1.0 / 60
    var maximumFPS = 0

    func supportsCadence(_ target: Int) -> Bool {
        maximumFPS >= target && interval > 0 && interval <= 1.25 / Double(target)
    }

    func slot(at time: Double, period: Double, rounding: FloatingPointRoundingRule) -> Double {
        // 30→60 在 120Hz 屏幕上也只占用 60 个显示槽。
        let steps = (time - targetTimestamp) / period
        return targetTimestamp + (steps - 1e-7).rounded(rounding) * period
    }
}

struct PSFramePresentationScheduler {
    enum Correction { case ahead, behind }
    struct Plan {
        let original: Double
        let midpoint: Double?
        let correction: Correction?
        let sourceGap: Bool
    }

    let fps: Int
    let pacing: PSFrameGenerationPacing
    var period: Double { 0.5 / Double(fps) }
    private var previousSequence: UInt64?
    private var logicalTime = 0.0
    private(set) var committedTarget: Double?
    private(set) var committedSequence: UInt64?
    private var lateStreak = 0
    private var lastFeedbackTime = 0.0
    private(set) var advance = 0.0

    init(fps: Int, pacing: PSFrameGenerationPacing) {
        self.fps = fps
        self.pacing = pacing
    }

    mutating func admit(sequence: UInt64, now: Double, clock: PSFrameDisplayClock) -> Plan? {
        if let previousSequence, sequence <= previousSequence { return nil }
        let delta = previousSequence.map { sequence - $0 }
        let earliest = earliestSlot(now: now, clock: clock)
        let fixed = clock.slot(at: now + pacing.leadCycles * period + advance, period: period, rounding: .up)
        var target = fixed
        var correction: Correction?
        if let delta {
            // 源时间只按 Takion 展开帧号和协商帧率推进，交付抖动仅影响相位保护。
            let logical = logicalTime + Double(delta) / Double(fps)
            target = clock.slot(at: logical, period: period, rounding: .toNearestOrAwayFromZero)
            if target < earliest - period * 0.01 { correction = .behind }
            else if target > fixed + period * 1.5 { correction = .ahead }
            logicalTime = logical
        }
        if delta == nil || correction != nil {
            target = max(earliest, fixed)
            logicalTime = target
        }
        previousSequence = sequence
        let midpoint = delta == 1 && correction == nil ? target - period : nil
        return Plan(original: target, midpoint: midpoint, correction: correction, sourceGap: (delta ?? 1) > 1)
    }

    func earliestSlot(now: Double, clock: PSFrameDisplayClock) -> Double {
        let afterCommit = (committedTarget ?? -1) + period * 0.5
        return clock.slot(at: max(now + advance + 0.0003, afterCommit), period: period, rounding: .up)
    }

    mutating func submitted(target: Double, originalSequence: UInt64?) {
        committedTarget = target
        if let originalSequence { committedSequence = originalSequence }
    }

    mutating func presented(target: Double, actual: Double) {
        // 以目标槽位误差而非 actual - request 做闭环，消除面板固有扫描偏置引发的正反馈积分发散。
        let error = actual - target
        guard actual > lastFeedbackTime, abs(error) <= 0.050 else { return }
        lastFeedbackTime = actual
        let maxAdvance = min(period * 0.35, 0.004)
        let step = min(0.001, period * 0.1)
        if error > period * 0.45 {
            lateStreak += 1
            if lateStreak >= 2 {
                advance = min(maxAdvance, advance + step)
                lateStreak = 0
            }
        } else if error < -period * 0.45 {
            lateStreak = 0
            advance = max(0, advance - step * 1.5)
        } else {
            lateStreak = 0
        }
    }
}
