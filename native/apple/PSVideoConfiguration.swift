import Foundation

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

