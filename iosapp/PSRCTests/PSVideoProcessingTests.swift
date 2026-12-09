import Metal
import XCTest
@testable import PSRC

final class PSVideoProcessingTests: XCTestCase {
    func testDebandSmoothsEightBitAndP010StepsInFloatTextures() throws {
        let width = 64, height = 16
        let eightBit = (0..<width * height).map { UInt8(64 + ($0 % width) / 8) }
        let tenBit = eightBit.map { UInt16($0) * 256 }
        let cases: [(MTLPixelFormat, Data, Int, Float, [Float])] = [
            (.r8Unorm, Data(eightBit), 1, 219 / 255, eightBit.map { Float($0) / 255 }),
            (.r16Unorm, tenBit.withUnsafeBytes { Data($0) }, 2, 56064 / 65535, tenBit.map { Float($0) / 65535 })
        ]
        func energy(_ values: [Float]) -> Float {
            (0..<height).reduce(0) { total, y in
                total + (8..<width - 8).reduce(0) { sum, x in
                    let difference = values[y * width + x] - values[y * width + x - 1]
                    return sum + difference * difference
                }
            }
        }
        for (format, bytes, stride, range, original) in cases {
            let output = try filter(bytes, input: format, output: .r16Float, width: width, height: height, bytesPerPixel: stride, channels: 1, range: range)
            XCTAssertLessThan(energy(output), energy(original) * 0.85, "\(format): 量化台阶应平滑")
            XCTAssertTrue(output.allSatisfy { $0.isFinite && $0 >= original.min()! - 0.001 && $0 <= original.max()! + 0.001 })
        }
    }

    func testDebandPreservesHardEdgesAndConstantChroma() throws {
        let width = 32, height = 16
        let edge = (0..<width * height).map { UInt8($0 % width < width / 2 ? 32 : 224) }
        let output = try filter(Data(edge), input: .r8Unorm, output: .r16Float, width: width, height: height, bytesPerPixel: 1, channels: 1)
        for (value, code) in zip(output, edge) { XCTAssertEqual(value, Float(code) / 255, accuracy: 0.0005) }
        let chroma = (0..<width * height * 2).map { UInt16($0 % 2 == 0 ? 32768 : 28672) }
        let uv = try filter(chroma.withUnsafeBytes { Data($0) }, input: .rg16Unorm, output: .rg16Float, width: width, height: height, bytesPerPixel: 4, channels: 2)
        for (value, code) in zip(uv, chroma) { XCTAssertEqual(value, Float(code) / 65535, accuracy: 0.0005) }
    }

    // 测试读回真实 GPU 输出；生产链路的中间纹理仍留在 GPU 私有存储。
    private func filter(_ bytes: Data, input: MTLPixelFormat, output: MTLPixelFormat, width: Int, height: Int, bytesPerPixel: Int, channels: Int, range: Float = 1) throws -> [Float] {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        let library = try XCTUnwrap(device.makeDefaultLibrary())
        let pipeline = try device.makeComputePipelineState(function: XCTUnwrap(library.makeFunction(name: "psVideoDeband")))
        func texture(_ format: MTLPixelFormat) throws -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: format, width: width, height: height, mipmapped: false)
            descriptor.storageMode = .shared; descriptor.usage = [.shaderRead, .shaderWrite]
            return try XCTUnwrap(device.makeTexture(descriptor: descriptor))
        }
        let source = try texture(input), target = try texture(output)
        let region = MTLRegionMake2D(0, 0, width, height)
        bytes.withUnsafeBytes { source.replace(region: region, mipmapLevel: 0, withBytes: $0.baseAddress!, bytesPerRow: width * bytesPerPixel) }
        let queue = try XCTUnwrap(device.makeCommandQueue()), command = try XCTUnwrap(queue.makeCommandBuffer())
        let encoder = try XCTUnwrap(command.makeComputeCommandEncoder())
        encoder.setComputePipelineState(pipeline)
        encoder.setTexture(source, index: 0); encoder.setTexture(target, index: 1)
        var parameters = SIMD4<Float>(PSVideoDebandMode.standard.threshold * range, PSVideoDebandMode.standard.radius, 0, 0)
        encoder.setBytes(&parameters, length: MemoryLayout<SIMD4<Float>>.stride, index: 0)
        encoder.dispatchThreads(MTLSize(width: width, height: height, depth: 1), threadsPerThreadgroup: MTLSize(width: pipeline.threadExecutionWidth, height: 1, depth: 1))
        encoder.endEncoding(); command.commit(); command.waitUntilCompleted()
        XCTAssertEqual(command.status, .completed, command.error?.localizedDescription ?? "GPU 完成")
        var result = [UInt16](repeating: 0, count: width * height * channels)
        result.withUnsafeMutableBytes { target.getBytes($0.baseAddress!, bytesPerRow: width * channels * 2, from: region, mipmapLevel: 0) }
        return result.map { Float(Float16(bitPattern: $0)) }
    }
}
