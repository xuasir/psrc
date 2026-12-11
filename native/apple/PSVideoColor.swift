import CoreMedia
import CoreVideo
import Foundation
@preconcurrency import Metal
import simd

struct PSVideoUniforms: Sendable {
    var geometry = SIMD4<Float>(1, 1, 0, 0)
    var range = SIMD4<Float>(16 / 255, 219 / 255, 128 / 255, 224 / 255)
    var coefficients = SIMD4<Float>(0.2126, 0.0722, 0, 0)
    var processing = SIMD4<Float>(0, 1, 0, 0)
    var primary0 = SIMD4<Float>(1, 0, 0, 0)
    var primary1 = SIMD4<Float>(0, 1, 0, 0)
    var primary2 = SIMD4<Float>(0, 0, 1, 0)
    var deband = SIMD4<Float>(repeating: 0)
}

enum PSVideoColor {
    static func uniforms(frame: PSDecodedVideoFrame, displayP3: Bool, headroom: Float, sharpening: Double, quality: Bool, deband: PSVideoDebandMode = .off) -> PSVideoUniforms {
        let buffer = frame.pixelBuffer
        let format = CVPixelBufferGetPixelFormatType(buffer)
        let tenBit = [kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange].contains(format)
        let fullRange = [kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange].contains(format)
        let primaries = attachment(buffer, key: kCVImageBufferColorPrimariesKey, fallback: frame.format)
        let transfer = attachment(buffer, key: kCVImageBufferTransferFunctionKey, fallback: frame.format)
        let matrix = attachment(buffer, key: kCVImageBufferYCbCrMatrixKey, fallback: frame.format)
        let hdr = frame.codec == "hevcHdr" || transfer == kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ as String || transfer == kCVImageBufferTransferFunction_ITU_R_2100_HLG as String
        let bt2020 = primaries == kCVImageBufferColorPrimaries_ITU_R_2020 as String || hdr && primaries == nil
        var result = PSVideoUniforms()
        if tenBit {
            // P010 的十位码值位于 16 位平面的高位，按实际纹理归一化精度计算。
            result.range = fullRange ? SIMD4(0, 65472 / 65535, 32768 / 65535, 65472 / 65535) : SIMD4(4096 / 65535, 56064 / 65535, 32768 / 65535, 57344 / 65535)
        } else if fullRange { result.range = SIMD4(0, 1, 128 / 255, 1) }
        if matrix == kCVImageBufferYCbCrMatrix_ITU_R_601_4 as String { result.coefficients = SIMD4(0.299, 0.114, 0, 0) }
        else if matrix == kCVImageBufferYCbCrMatrix_ITU_R_2020 as String || bt2020 { result.coefficients = SIMD4(0.2627, 0.0593, 0, 0) }
        let transferCode: Float = transfer == kCVImageBufferTransferFunction_ITU_R_2100_HLG as String ? 2 : hdr ? 1 : 0
        result.processing = SIMD4(transferCode, max(1, headroom), Float(sharpening.clamped(to: 0...1)), quality ? 1 : 0)
        result.deband = SIMD4(deband.threshold, deband.radius, deband.grain, 0)
        let conversion: simd_float3x3
        if bt2020 {
            conversion = displayP3
                ? simd_float3x3(rows: [SIMD3(1.34358, -0.28218, -0.06140), SIMD3(-0.06530, 1.07579, -0.01049), SIMD3(0.00282, -0.01960, 1.01678)])
                : simd_float3x3(rows: [SIMD3(1.66049, -0.58764, -0.07285), SIMD3(-0.12455, 1.13290, -0.00835), SIMD3(-0.01815, -0.10058, 1.11873)])
        } else if primaries == kCVImageBufferColorPrimaries_P3_D65 as String {
            conversion = displayP3 ? matrix_identity_float3x3 : simd_float3x3(rows: [SIMD3(1.22494, -0.22494, 0), SIMD3(-0.04206, 1.04206, 0), SIMD3(-0.01964, -0.07864, 1.09828)])
        } else {
            conversion = displayP3 ? simd_float3x3(rows: [SIMD3(0.82246, 0.17754, 0), SIMD3(0.03319, 0.96681, 0), SIMD3(0.01708, 0.07240, 0.91052)]) : matrix_identity_float3x3
        }
        result.primary0 = SIMD4(conversion.columns.0, 0)
        result.primary1 = SIMD4(conversion.columns.1, 0)
        result.primary2 = SIMD4(conversion.columns.2, 0)
        return result
    }
    private static func attachment(_ buffer: CVPixelBuffer, key: CFString, fallback: CMVideoFormatDescription) -> String? {
        if let value = CVBufferCopyAttachment(buffer, key, nil) as? String { return value }
        return CMFormatDescriptionGetExtension(fallback, extensionKey: key) as? String
    }
}
private extension Double {
    func clamped(to range: ClosedRange<Double>) -> Double { min(range.upperBound, max(range.lowerBound, self)) }
}

/// 原帧与光流各自持有队列私有的缓存，共用同一源平面滤波内核与阈值。
struct PSVideoDebandPlanes {
    let luma: any MTLTexture
    let chroma: any MTLTexture

    static func encode(device: any MTLDevice, pipeline: any MTLComputePipelineState,
                       command: any MTLCommandBuffer, luma: any MTLTexture, chroma: any MTLTexture,
                       uniforms: PSVideoUniforms, cached: inout Self?) throws -> Self {
        func texture(_ source: any MTLTexture, _ format: MTLPixelFormat) throws -> any MTLTexture {
            let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: format, width: source.width,
                                                               height: source.height, mipmapped: false)
            desc.usage = [.shaderRead, .shaderWrite]; desc.storageMode = .private
            guard let output = device.makeTexture(descriptor: desc) else { throw PSMediaError.metalUnavailable }
            return output
        }
        if cached?.luma.width != luma.width || cached?.luma.height != luma.height
            || cached?.chroma.width != chroma.width || cached?.chroma.height != chroma.height {
            cached = try Self(luma: texture(luma, .r16Float), chroma: texture(chroma, .rg16Float))
        }
        guard let cached, let encoder = command.makeComputeCommandEncoder() else { throw PSMediaError.metalUnavailable }
        encoder.setComputePipelineState(pipeline)
        for (input, output, range) in [(luma, cached.luma, uniforms.range.y), (chroma, cached.chroma, uniforms.range.w)] {
            let scale = Float(input.width) / Float(luma.width)
            var params = SIMD4(uniforms.deband.x * range, max(1, uniforms.deband.y * scale), 0, 0)
            encoder.setBytes(&params, length: MemoryLayout<SIMD4<Float>>.stride, index: 0)
            encoder.setTexture(input, index: 0); encoder.setTexture(output, index: 1)
            let width = pipeline.threadExecutionWidth
            let height = min(8, pipeline.maxTotalThreadsPerThreadgroup / width)
            encoder.dispatchThreadgroups(MTLSize(width: (output.width + width - 1) / width,
                                                 height: (output.height + height - 1) / height, depth: 1),
                                         threadsPerThreadgroup: MTLSize(width: width, height: height, depth: 1))
        }
        encoder.endEncoding()
        return cached
    }
}
