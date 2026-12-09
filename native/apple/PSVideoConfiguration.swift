import Foundation

enum PSVideoDebandMode: String, CaseIterable, Identifiable, Codable, Sendable {
    case off
    case light
    case standard

    var id: String { rawValue }
    var localizationKey: String { "video.deband.\(rawValue)" }
    // 单轮源分辨率处理；阈值使用归一化码值，HDR 与 SDR 共用强度语义。
    var threshold: Float { self == .off ? 0 : (self == .light ? 1.3 : 2.5) / 255 }
    var radius: Float { self == .off ? 0 : (self == .light ? 3 : 4) }
    var grain: Float { self == .off ? 0 : (self == .light ? 0.15 : 0.25) / 255 }
}

enum PSVideoAspectMode: String, CaseIterable, Identifiable, Codable, Sendable {
    case fit
    case fill
    case stretch
    case zoom

    var id: String { rawValue }
}

enum PSMetalRenderPreset: String, CaseIterable, Identifiable, Codable, Sendable {
    case fast
    case balanced
    case highQuality
    case metalFX

    var id: String { rawValue }
}

enum PSHDRToneMappingMode: String, CaseIterable, Identifiable, Codable, Sendable {
    case automatic
    case sdr

    var id: String { rawValue }

    var localizationKey: String {
        switch self {
        case .automatic: return "video.hdr_tone_mapping.automatic"
        case .sdr: return "video.hdr_tone_mapping.sdr"
        }
    }
}

