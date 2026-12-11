import Foundation

/// 移动宿主把已有配置与麦克风 C ABI 接入共享 Apple 音频生命周期。
extension PSNativeAudio {
    convenience init(session: UInt64, generation: UInt64 = 1, settings: PSAudioNetworkSettings, traceAttempt: String? = nil, warning: @escaping @Sendable (String) -> Void, microphoneState: @escaping @Sendable (Bool) -> Void) {
        self.init(settings: .init(audioBufferMs: settings.audioBufferMs, voiceProcessingEnabled: false), generation: generation, sendMicrophone: { pcm, generation in
            psrc_mobile_microphone_pcm(session, generation, pcm.baseAddress, pcm.count)
        }, resetMicrophone: { generation in
            _ = psrc_mobile_microphone_reset(session, generation)
        }, warning: warning, microphoneState: microphoneState, diagnostic: { generation, observation in
            guard let traceAttempt else { return }
            var fields: PSTraceFields = ["generation": .count(generation)]
            let event: String
            switch observation {
            case .permission(let allowed):
                event = "microphonePermission"
                fields["allowed"] = .bool(allowed)
            case .route(let inputs, let outputs, let rate):
                event = "audioRouteChanged"
                fields["inputs"] = .count(inputs); fields["outputs"] = .count(outputs); fields["sampleRate"] = .measurement(rate)
            case .microphone(let frames, let accepted, let rejected):
                event = "microphoneSnapshot"
                fields["frames"] = .count(frames); fields["accepted"] = .count(accepted); fields["rejected"] = .count(rejected)
            }
            PSTrace.record("ios-streaming", event, .mediaSupply, fields, category: .snapshot, attempt: traceAttempt)
        })
    }
}
