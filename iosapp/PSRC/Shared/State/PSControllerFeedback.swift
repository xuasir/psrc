import CoreHaptics
import Foundation
import GameController

extension PSRumbleIntensity {
    var controllerGain: Double {
        switch self {case .off: 0; case .veryWeak: 0.2; case .weak: 0.5; case .standard: 0.75; case .strong: 0.9; case .veryStrong: 1}
    }
}
struct PSControllerFeedbackEnvelope: Decodable {
    struct Feedback: Decodable {
        let kind: String
        let left: Value?
        let right: Value?
        let left_type: UInt8?
        let right_type: UInt8?
        let led: [UInt8]?
        let player: UInt8?
        let motion_reset: Bool?
        let haptic_intensity: UInt8?
        let trigger_intensity: UInt8?
    }
    enum Value: Decodable {
        case strength(UInt8), effect([UInt8])
        init(from decoder: Decoder) throws {
            let value = try decoder.singleValueContainer()
            if let strength = try? value.decode(UInt8.self) {self = .strength(strength)} else {self = .effect(try value.decode([UInt8].self))}
        }
        var strength: UInt8 {if case .strength(let value) = self {return value}; return 0}
        var bytes: [UInt8] {if case .effect(let value) = self {return value}; return []}
    }
    // 震动的 left/right 为数值，扳机为数组，按反馈类型独立解码。
    let feedback: Feedback
}

/// 系统触觉保留毫秒级左右包络；完整波形由 PC 的 USB 音频端点输出。
struct PSControllerHapticEnvelope {
    struct Point { let time: Double; let left: Float; let right: Float }
    let duration: Double
    let points: [Point]
    init(pcm: UnsafeBufferPointer<UInt8>) throws {
        guard !pcm.isEmpty, pcm.count % 4 == 0, pcm.count <= 12000 else {throw PSMediaError.invalidPacket}
        let frames = pcm.count / 4
        duration = Double(frames) / 3000
        var output = [Point]()
        // 每三个采样对应 1ms，保留攻击、停顿和左右强度差。
        for start in stride(from: 0, to: frames, by: 3) {
            let end = min(start + 3, frames)
            var left: Float = 0, right: Float = 0
            for frame in start..<end {
                let i = frame * 4
                let l = Float(Int16(bitPattern: UInt16(pcm[i]) | UInt16(pcm[i + 1]) << 8)) / 32768
                let r = Float(Int16(bitPattern: UInt16(pcm[i + 2]) | UInt16(pcm[i + 3]) << 8)) / 32768
                left += l * l; right += r * r
            }
            let count = Float(end - start)
            output.append(.init(time: Double(start) / 3000, left: sqrt(left / count), right: sqrt(right / count)))
        }
        if let last = output.last {output.append(.init(time: duration, left: last.left, right: last.right))}
        points = output
    }
}
@MainActor
final class PSControllerFeedback {
    enum Failure: Error { case hapticsUnavailable, hapticsEngineUnavailable, adaptiveTriggersUnavailable }
    private weak var controller: GCController?
    private var engines: [GCHapticsLocality: CHHapticEngine] = [:]
    private var players: [any CHHapticPatternPlayer] = []
    private var deadline: Task<Void, Never>?
    private struct HapticPlayback {let player: any CHHapticPatternPlayer; let engine: CHHapticEngine; let end: Double}
    private var hapticPlayers = [HapticPlayback]()
    private var hapticEnd: [GCHapticsLocality: Double] = [:]
    private var hapticCleanup: Task<Void, Never>?
    private(set) var motionReset = false
    private var hapticGain: Float = 1
    private var triggerGain: Float = 1
    func stop() {
        deadline?.cancel(); deadline = nil
        stopHaptics()
        for player in players {try? player.stop(atTime: CHHapticTimeImmediate)}; players.removeAll()
        for engine in engines.values {engine.stop(completionHandler: nil)}; engines.removeAll()
        if let gamepad = controller?.extendedGamepad as? GCDualSenseGamepad {gamepad.leftTrigger.setModeOff(); gamepad.rightTrigger.setModeOff()}
        controller = nil
    }
    func test(controller: GCController, intensity: Float = 0.3) throws {
        stop(); guard intensity > 0 else { return }
        bind(controller); try rumble(left: intensity, right: intensity, duration: 0.2)
    }
    private func bind(_ selected: GCController) {
        if controller !== selected {stop(); controller = selected}
    }
    func consume(_ packet: PSNativeMediaPacket, controller: GCController, preferences: PSControllerPreferences) throws {
        bind(controller); motionReset = false
        if packet.kind == 10 {
            guard preferences.enhancedControllerHaptics else {return}
            guard packet.metadata.rate == 3000, packet.metadata.channels == 2 else {throw PSMediaError.invalidPacket}
            let envelope = try packet.withPayload {try PSControllerHapticEnvelope(pcm: $0)}
            let gain = Float(preferences.rumbleIntensity.controllerGain) * hapticGain
            try playHaptics(envelope, gain: gain)
            return
        }
        guard packet.kind == 9 else {return}
        let f = try packet.decodeMetadata(PSControllerFeedbackEnvelope.self).feedback
        let kind = f.kind
        switch kind {
        case "rumble":
            let gain = Float(preferences.rumbleIntensity.controllerGain) * hapticGain
            try rumble(left: Float(f.left?.strength ?? 0) / 255 * gain, right: Float(f.right?.strength ?? 0) / 255 * gain, duration: 5)
        case "trigger":
            guard let g = controller.extendedGamepad as? GCDualSenseGamepad else {throw Failure.adaptiveTriggersUnavailable}
            let gain = preferences.adaptiveTriggerFollowConsole ? triggerGain : Float(min(1, max(0, preferences.adaptiveTriggerStrength)))
            trigger(g.leftTrigger, type: f.left_type ?? 5, bytes: f.left?.bytes ?? [], gain: gain)
            trigger(g.rightTrigger, type: f.right_type ?? 5, bytes: f.right?.bytes ?? [], gain: gain)
        case "pad":
            if let led = f.led, led.count == 3 {controller.light?.color = GCColor(red: Float(led[0]) / 255, green: Float(led[1]) / 255, blue: Float(led[2]) / 255)}
            if let player = f.player.map(Int.init) {controller.playerIndex = GCControllerPlayerIndex(rawValue: min(3, max(0, player))) ?? .indexUnset}
            motionReset = f.motion_reset ?? false
            // 主机的 0/1/2/3 强度档：关闭/强/中/弱。
            hapticGain = gain(Int(f.haptic_intensity ?? 0)); triggerGain = gain(Int(f.trigger_intensity ?? 0))
            if hapticGain == 0 {stopHaptics(); for player in players {try? player.stop(atTime: CHHapticTimeImmediate)}; players.removeAll()}
            if triggerGain == 0 && preferences.adaptiveTriggerFollowConsole, let g = controller.extendedGamepad as? GCDualSenseGamepad {g.leftTrigger.setModeOff(); g.rightTrigger.setModeOff()}
        default: break
        }
    }
    private func gain(_ level: Int) -> Float {switch level {case 0: 0; case 2: 0.5; case 3: 0.33; default: 1}}
    private func stopHaptics() {
        hapticCleanup?.cancel(); hapticCleanup = nil
        for playback in hapticPlayers {try? playback.player.stop(atTime: CHHapticTimeImmediate)}
        hapticPlayers.removeAll(); hapticEnd.removeAll()
    }
    private func playHaptics(_ envelope: PSControllerHapticEnvelope, gain: Float) throws {
        guard let haptics = controller?.haptics else {throw Failure.hapticsUnavailable}
        guard gain > 0 else {stopHaptics(); return}
        deadline?.cancel()
        for player in players {try? player.stop(atTime: CHHapticTimeImmediate)}; players.removeAll()
        hapticCleanup?.cancel()
        hapticPlayers.removeAll { $0.end <= $0.engine.currentTime }
        if hapticPlayers.contains(where: {$0.end - $0.engine.currentTime > 0.1}) {stopHaptics()}
        let supported = haptics.supportedLocalities
        let localities: [GCHapticsLocality] = supported.contains(.leftHandle) && supported.contains(.rightHandle) ? [.leftHandle, .rightHandle] : [.default]
        var cleanupAfter = envelope.duration
        for locality in localities {
            let values = envelope.points.map { point in
                min(1, (locality == .leftHandle ? point.left : locality == .rightHandle ? point.right : max(point.left, point.right)) * gain)
            }
            let engine: CHHapticEngine
            if let existing = engines[locality] {engine = existing}
            else {guard let created = haptics.createEngine(withLocality: locality) else {throw Failure.hapticsEngineUnavailable}; engine = created; engines[locality] = engine}
            try engine.start()
            let now = engine.currentTime
            let start = max(now + 0.002, hapticEnd[locality] ?? now)
            let pattern = try Self.hapticPattern(envelope, values: values)
            let player = try engine.makePlayer(with: pattern)
            try player.start(atTime: start)
            let end = start + envelope.duration
            hapticPlayers.append(.init(player: player, engine: engine, end: end)); hapticEnd[locality] = end
            cleanupAfter = max(cleanupAfter, end - now)
        }
        hapticCleanup = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(cleanupAfter + 0.01))
            guard !Task.isCancelled, let self else {return}
            self.hapticPlayers.removeAll { $0.end <= $0.engine.currentTime }
        }
    }
    static func hapticPattern(_ envelope: PSControllerHapticEnvelope, values: [Float]) throws -> CHHapticPattern {
        guard values.count == envelope.points.count else {throw PSMediaError.invalidPacket}
        let event = CHHapticEvent(eventType: .hapticContinuous, parameters: [.init(parameterID: .hapticIntensity, value: 1), .init(parameterID: .hapticSharpness, value: 0.5)], relativeTime: 0, duration: envelope.duration)
        // 分段曲线共用端点，避免单条曲线控制点过长。
        var curves = [CHHapticParameterCurve]()
        for start in stride(from: 0, to: values.count - 1, by: 15) {
            let end = min(start + 16, values.count), base = envelope.points[start].time
            let points = (start..<end).map {CHHapticParameterCurve.ControlPoint(relativeTime: envelope.points[$0].time - base, value: values[$0])}
            curves.append(.init(parameterID: .hapticIntensityControl, controlPoints: points, relativeTime: base))
        }
        return try CHHapticPattern(events: [event], parameterCurves: curves)
    }
    private func rumble(left: Float, right: Float, duration: Double) throws {
        guard let haptics = controller?.haptics else {throw Failure.hapticsUnavailable}
        if hapticPlayers.contains(where: {$0.end > $0.engine.currentTime}) {return}
        deadline?.cancel()
        for player in players {try? player.stop(atTime: CHHapticTimeImmediate)}; players.removeAll()
        let supported = haptics.supportedLocalities
        let channels: [(GCHapticsLocality, Float)] = supported.contains(GCHapticsLocality.leftHandle) && supported.contains(GCHapticsLocality.rightHandle)
            ? [(GCHapticsLocality.leftHandle, left), (GCHapticsLocality.rightHandle, right)] : [(GCHapticsLocality.default, max(left, right))]
        for (locality, intensity) in channels where intensity > 0 {
            let engine: CHHapticEngine
            if let existing = engines[locality] {engine = existing}
            else {guard let created = haptics.createEngine(withLocality: locality) else {throw Failure.hapticsEngineUnavailable}; engine = created; engines[locality] = engine}
            try engine.start()
            let event = CHHapticEvent(eventType: .hapticContinuous, parameters: [.init(parameterID: .hapticIntensity, value: min(1, intensity)), .init(parameterID: .hapticSharpness, value: 0.5)], relativeTime: 0, duration: duration)
            let pattern = try CHHapticPattern(events: [event], parameters: [])
            let player = try engine.makePlayer(with: pattern); try player.start(atTime: CHHapticTimeImmediate); players.append(player)
        }
        deadline = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(duration)); guard !Task.isCancelled, let self else {return}
            for player in self.players {try? player.stop(atTime: CHHapticTimeImmediate)}; self.players.removeAll()
        }
    }
    private func trigger(_ trigger: GCDualSenseAdaptiveTrigger, type: UInt8, bytes: [UInt8], gain: Float) {
        guard bytes.count == 10, gain > 0 else {trigger.setModeOff(); return}
        let b = bytes
        func value(_ i: Int) -> Float {Float(b[i]) / 255}
        switch type {
        case 0, 5: trigger.setModeOff()
        case 1: trigger.setModeFeedbackWithStartPosition(value(0), resistiveStrength: value(1) * gain)
        case 2: let start = value(0), end = value(1); if end > start {trigger.setModeWeaponWithStartPosition(start, endPosition: end, resistiveStrength: value(2) * gain)} else {trigger.setModeOff()}
        case 6: trigger.setModeVibrationWithStartPosition(value(2), amplitude: value(1) * gain, frequency: value(0))
        case 0x21, 0x26:
            let mask = UInt16(b[0]) | UInt16(b[1]) << 8
            let packed = UInt32(b[2]) | UInt32(b[3]) << 8 | UInt32(b[4]) << 16 | UInt32(b[5]) << 24
            let strengths = (0..<10).map {index in mask & (1 << index) == 0 ? Float(0) : Float(((packed >> (3*index)) & 7) + 1) / 8 * gain}
            if type == 0x21 {
                var positions = GCDualSenseAdaptiveTrigger.PositionalResistiveStrengths()
                withUnsafeMutableBytes(of: &positions.values) {raw in for (i, value) in strengths.enumerated() {raw.bindMemory(to: Float.self)[i] = value}}
                trigger.setModeFeedback(resistiveStrengths: positions)
            } else {
                var positions = GCDualSenseAdaptiveTrigger.PositionalAmplitudes()
                withUnsafeMutableBytes(of: &positions.values) {raw in for (i, value) in strengths.enumerated() {raw.bindMemory(to: Float.self)[i] = value}}
                trigger.setModeVibration(amplitudes: positions, frequency: Float(b[8]) / 255)
            }
        case 0x25:
            let mask = UInt16(b[0]) | UInt16(b[1]) << 8; let positions = (0..<10).filter {mask & (1 << $0) != 0}
            if let start = positions.first, let end = positions.last, end > start {trigger.setModeWeaponWithStartPosition(Float(start) / 10, endPosition: Float(end) / 10, resistiveStrength: Float((b[2] & 7) + 1) / 8 * gain)} else {trigger.setModeOff()}
        default: trigger.setModeOff()
        }
    }
}
