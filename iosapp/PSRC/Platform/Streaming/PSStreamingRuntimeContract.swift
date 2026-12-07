import CoreHaptics
import CoreMedia
import Foundation
import GameController
import Metal
import VideoToolbox

// MARK: - iOS 原生媒体与输入运行时契约边界

protocol PSStreamingRuntimeContract: Sendable {
    func probeHardwareCapabilities() -> PSHardwareCapabilities
}

struct ApplePlatformStreamingRuntime: PSStreamingRuntimeContract {
    func probeHardwareCapabilities() -> PSHardwareCapabilities {
        // 真实探测当前 iOS / iPadOS 运行时硬件能力（不伪造能力）
        let hevcDecode = VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC)
        let h264Decode = VTIsHardwareDecodeSupported(kCMVideoCodecType_H264)
        let metalDevice = MTLCreateSystemDefaultDevice()
        let hapticsCap = CHHapticEngine.capabilitiesForHardware().supportsHaptics
        let localNetworkDeclared = Bundle.main.object(forInfoDictionaryKey: "NSLocalNetworkUsageDescription") != nil

        return PSHardwareCapabilities(
            videoToolboxAvailable: hevcDecode || h264Decode,
            metalDeviceName: metalDevice?.name ?? "Software Fallback",
            coreHapticsSupported: hapticsCap,
            gameControllerFrameworkReady: true,
            localNetworkDeclared: localNetworkDeclared
        )
    }
}
