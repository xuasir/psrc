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

/// 用同一变换描述直绘，以及超分前的中心裁剪和超分后的黑边。
struct PSVideoRenderLayout {
    let geometry: SIMD4<Float>
    let cropGeometry: SIMD4<Float>
    let placementGeometry: SIMD4<Float>
    let inputPixels: SIMD2<Int>
    let outputPixels: SIMD2<Int>

    init(source: SIMD2<Int>, drawable: SIMD2<Int>, mode: PSVideoAspectMode) {
        let ratio = (Double(source.x) / Double(source.y)) / (Double(drawable.x) / Double(drawable.y))
        let scale: SIMD2<Double>
        switch mode {
        case .fit: scale = SIMD2(min(1, ratio), min(1, 1 / ratio))
        case .stretch: scale = SIMD2(repeating: 1)
        case .fill, .zoom:
            let zoom = mode == .zoom ? 1.15 : 1
            scale = SIMD2(max(1, ratio) * zoom, max(1, 1 / ratio) * zoom)
        }
        let crop = SIMD2(max(1, scale.x), max(1, scale.y))
        let placement = SIMD2(min(1, scale.x), min(1, scale.y))
        geometry = SIMD4(Float(scale.x), Float(scale.y), 0, 0)
        cropGeometry = SIMD4(Float(crop.x), Float(crop.y), 0, 0)
        placementGeometry = SIMD4(Float(placement.x), Float(placement.y), 0, 0)
        func pixels(_ value: Double) -> Int { max(1, Int(value.rounded())) }
        inputPixels = SIMD2(pixels(Double(source.x) / crop.x), pixels(Double(source.y) / crop.y))
        outputPixels = SIMD2(pixels(Double(drawable.x) * placement.x), pixels(Double(drawable.y) * placement.y))
    }

    var upscales: Bool {
        outputPixels.x >= inputPixels.x && outputPixels.y >= inputPixels.y && outputPixels != inputPixels
    }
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

