import Foundation

/// 移动宿主把已有配置与麦克风 C ABI 接入共享 Apple 音频生命周期。
extension PSNativeAudio {
    convenience init(session: UInt64, generation: UInt64 = 1, settings: PSAudioNetworkSettings, warning: @escaping @Sendable (String) -> Void, microphoneState: @escaping @Sendable (Bool) -> Void) {
        self.init(settings: .init(audioBufferMs: settings.audioBufferMs, voiceProcessingEnabled: false), generation: generation, sendMicrophone: { pcm, generation in
            psrc_mobile_microphone_pcm(session, generation, pcm.baseAddress, pcm.count)
        }, resetMicrophone: { generation in
            _ = psrc_mobile_microphone_reset(session, generation)
        }, warning: warning, microphoneState: microphoneState)
    }
}
