import CoreMedia
import CoreVideo
import Foundation
@preconcurrency import Metal
#if canImport(MetalFX)
import MetalFX
#endif
#if !PSRC_FRAME_GENERATION_PROBE
@testable import PSRC
#endif

/// 数值验收用合成 YUV 平面与 GPU 读回，生产输出纹理始终保留在私有显存。
enum PSFrameGenerationGPUProbe {
    struct Failure: Error, CustomStringConvertible { let description: String }
    enum Transfer: String { case sdr, pq, hlg }

    static func frame(_ sequence: UInt64, width: Int, height: Int, shift: Int, transfer: Transfer,
                      cut: Bool = false, fps: Int = 30) throws -> PSDecodedVideoFrame {
        let tenBit = transfer != .sdr
        let type = tenBit ? kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange : kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        let attributes = [kCVPixelBufferMetalCompatibilityKey: true, kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary
        var image: CVPixelBuffer?
        guard CVPixelBufferCreate(nil, width, height, type, attributes, &image) == kCVReturnSuccess, let image,
              CVPixelBufferLockBaseAddress(image, []) == kCVReturnSuccess else { throw Failure(description: "CVPixelBuffer") }
        for plane in 0..<2 {
            let base = CVPixelBufferGetBaseAddressOfPlane(image, plane)!
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, plane)
            for y in 0..<CVPixelBufferGetHeightOfPlane(image, plane) {
                let row = base.advanced(by: y * stride)
                for x in 0..<width {
                    let code = plane == 1 ? 128 : cut ? 16 : luma(x, y, width, height, shift)
                    if tenBit { row.assumingMemoryBound(to: UInt16.self)[x] = UInt16(code) << 8 }
                    else { row.assumingMemoryBound(to: UInt8.self)[x] = UInt8(code) }
                }
            }
        }
        CVPixelBufferUnlockBaseAddress(image, [])
        if tenBit {
            CVBufferSetAttachment(image, kCVImageBufferTransferFunctionKey,
                transfer == .hlg ? kCVImageBufferTransferFunction_ITU_R_2100_HLG : kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, .shouldPropagate)
            CVBufferSetAttachment(image, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_2020, .shouldPropagate)
        }
        var description: CMVideoFormatDescription?
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: image, formatDescriptionOut: &description) == noErr,
              let description else { throw Failure(description: "format description") }
        let now = psrc_media_clock_ns()
        return .init(pixelBuffer: image, format: description, generation: 1, frame: UInt16(truncatingIfNeeded: sequence),
                     sequence: sequence, measuredFirstReceiveNs: now, decodeSubmittedNs: now, decodeCompletedNs: now,
                     codec: tenBit ? "hevcHdr" : "h264", duration: 1 / Double(fps))
    }

    private static func luma(_ x: Int, _ y: Int, _ width: Int, _ height: Int, _ shift: Int) -> Int {
        if (width / 8..<width / 4).contains(x), (height / 8..<height / 6).contains(y) { return 196 }
        let u = x - shift + 1024
        return 35 + abs((u + y / 3) % 92 - 46) * 2 + abs((u / 2 + y) % 108 - 54)
    }

    // 用独立的中性灰参考值检出 HLG/PQ 亮度单位错误。
    private static func linear(_ code: Int, _ transfer: Transfer) -> Double {
        let y = Double(code - 16) / 219
        let value: Double
        switch transfer {
        case .sdr: return y < 0.081 ? y / 4.5 : pow((y + 0.099) / 1.099, 1 / 0.45)
        case .pq:
            let p = pow(y, 32 / 2523.0)
            value = pow(max(0, p - 3424 / 4096.0) / (2413 / 128.0 - 2392 / 128.0 * p), 16384 / 2610.0) * 10000 / 203
        case .hlg:
            let v = y <= 0.5 ? y * y / 3 : (exp((y - 0.55991073) / 0.17883277) + 0.28466892) / 12
            value = pow(v, 1.2) * 1000 / 203
        }
        return value > 3 ? 4 - exp(-(value - 3)) : value
    }

    private struct Pixels {
        let storage: any MTLBuffer
        let stride: Int
        func red(_ x: Int, _ y: Int) -> Double {
            let channel = storage.contents().advanced(by: y * stride + x * 8).load(as: UInt16.self)
            return Double(Float16(bitPattern: channel))
        }
    }
    private static func read(_ texture: any MTLTexture, queue: any MTLCommandQueue) throws -> Pixels {
        let stride = (texture.width * 8 + 255) / 256 * 256
        guard let storage = queue.device.makeBuffer(length: stride * texture.height, options: .storageModeShared),
              let cmd = queue.makeCommandBuffer(), let blit = cmd.makeBlitCommandEncoder() else { throw Failure(description: "readback") }
        blit.copy(from: texture, sourceSlice: 0, sourceLevel: 0, sourceOrigin: .init(x: 0, y: 0, z: 0),
                  sourceSize: .init(width: texture.width, height: texture.height, depth: 1), to: storage,
                  destinationOffset: 0, destinationBytesPerRow: stride, destinationBytesPerImage: stride * texture.height)
        blit.endEncoding(); cmd.commit(); cmd.waitUntilCompleted()
        guard cmd.status == .completed else { throw cmd.error ?? Failure(description: "readback GPU") }
        return Pixels(storage: storage, stride: stride)
    }

    private static func postprocess(_ frame: PSDecodedVideoFrame, texture: any MTLTexture, renderer: PSMetalRenderer,
                                    queue: any MTLCommandQueue) throws {
        let desc = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: 2048, height: 1152, mipmapped: false)
        desc.storageMode = .private; desc.usage = [.renderTarget, .shaderRead]
        guard let target = queue.device.makeTexture(descriptor: desc) else { throw Failure(description: "output texture") }
#if canImport(MetalFX)
        guard MTLFXSpatialScalerDescriptor.supportsDevice(queue.device) else { throw Failure(description: "MetalFX unsupported") }
        let fxSettings = PSMetalRenderer.Settings(preset: .metalFX, sharpening: 0.35, headroom: 4, deband: .standard)
        var originalHUD = 0.0
        var warmedSlots = 0
        for i in 0..<4 {
            guard let cmd = queue.makeCommandBuffer() else { throw Failure(description: "postprocess command") }
            let encoded = try renderer.encodeFrame(frame, linearInput: i.isMultiple(of: 2) ? nil : texture, settings: fxSettings,
                                                   permitsScaler: true, command: cmd, output: target)
            cmd.commit(); cmd.waitUntilCompleted()
            withExtendedLifetime(encoded) {}
            guard cmd.status == .completed, encoded.usedScaler else { throw cmd.error ?? Failure(description: "MetalFX") }
            let hud = try read(target, queue: queue).red(target.width / 6, target.height / 7)
            if i == 0 { originalHUD = hud }
            if i == 1 { warmedSlots = renderer.scalerCreations }
            guard abs(hud - originalHUD) < 0.025 else { throw Failure(description: "alternating HUD: \(originalHUD) / \(hud)") }
        }
        guard renderer.scalerCreations == warmedSlots else { throw Failure(description: "MetalFX rebuilt after warmup") }
#endif
        // 同时核验非 MetalFX 路径下（开启锐化）原帧与中间帧在 HUD 平坦区与边缘过渡区均保持一致。
        let plainSettings = PSMetalRenderer.Settings(preset: .balanced, sharpening: 0.35, headroom: 4, deband: .standard)
        var plainSamples: [(hud: Double, edge: Double)] = []
        for i in 0..<2 {
            guard let cmd = queue.makeCommandBuffer() else { throw Failure(description: "plain postprocess command") }
            let encoded = try renderer.encodeFrame(frame, linearInput: i == 0 ? nil : texture, settings: plainSettings,
                                                   permitsScaler: false, command: cmd, output: target)
            cmd.commit(); cmd.waitUntilCompleted()
            withExtendedLifetime(encoded) {}
            guard cmd.status == .completed, !encoded.usedScaler else { throw cmd.error ?? Failure(description: "plain render") }
            let img = try read(target, queue: queue)
            plainSamples.append((img.red(target.width / 6, target.height / 7), img.red(target.width / 8 + 1, target.height / 7)))
        }
        guard abs(plainSamples[0].hud - plainSamples[1].hud) < 0.025,
              abs(plainSamples[0].edge - plainSamples[1].edge) < 0.12
        else {
            throw Failure(description: "non-MetalFX sharpening mismatch: \(plainSamples[0]) vs \(plainSamples[1])")
        }
    }

    static func run(device: any MTLDevice, library: any MTLLibrary, renderer: PSMetalRenderer?,
                    source: SIMD2<Int>, height: Int, transfer: Transfer) async throws -> String {
        let width = source.x * height / source.y
        guard let queue = device.makeCommandQueue() else { throw Failure(description: "queue") }
        let engine = try PSOpticalFlowFrameProcessor(device: device, workWidth: width, workHeight: height, library: library)
        let a = try frame(1, width: source.x, height: source.y, shift: 0, transfer: transfer)
        let still = PSDecodedVideoFrame(pixelBuffer: a.pixelBuffer, format: a.format, generation: 1, frame: 2, sequence: 2,
            measuredFirstReceiveNs: a.measuredFirstReceiveNs, decodeSubmittedNs: a.decodeSubmittedNs, decodeCompletedNs: a.decodeCompletedNs,
            codec: a.codec, duration: a.duration)
        let b = try frame(3, width: source.x, height: source.y, shift: 16, transfer: transfer)
        let cut = try frame(4, width: source.x, height: source.y, shift: 0, transfer: transfer, cut: true)
        func generate(_ previous: PSDecodedVideoFrame, _ current: PSDecodedVideoFrame) async throws -> PSFrameGenerationOutput {
            let uniforms = PSVideoColor.uniforms(frame: current, displayP3: true, headroom: 4, sharpening: 0.35, quality: false, deband: .standard)
            return try await withCheckedThrowingContinuation { continuation in
                engine.generateAsync(previous: previous, current: current, uniforms: uniforms, isHighFrameRate: transfer == .pq) {
                    continuation.resume(with: $0)
                }
            }
        }
        func pixels(_ result: PSFrameGenerationOutput) throws -> Pixels {
            guard let lease = result.lease, lease.width == width, lease.height == height, lease.texture.pixelFormat == .rgba16Float else {
                throw Failure(description: "generated texture for \(transfer.rawValue) \(height)p")
            }
            return try read(lease.texture, queue: queue)
        }
        let expectedHUD = linear(196, transfer)
        do {
            let stationary = try await generate(a, still)
            let image = try pixels(stationary)
            guard abs(image.red(width / 6, height / 7) - expectedHUD) < 0.015 else { throw Failure(description: "stationary EOTF \(transfer)") }
            if let renderer, height == 720, let lease = stationary.lease {
                try postprocess(a, texture: lease.texture, renderer: renderer, queue: queue)
            }
        }
        let warm = try await generate(still, b)
        let moved = try pixels(warm)
        guard warm.timing.reusedPyramid, abs(moved.red(width / 6, height / 7) - expectedHUD) < 0.025 else {
            throw Failure(description: "HUD / warm history")
        }
        engine.invalidateHistory()
        let cold = try await generate(still, b)
        let rebuilt = try pixels(cold)
        var error = 0.0, heldError = 0.0
        for y in stride(from: height / 3, to: height * 2 / 3, by: 9) {
            for x in stride(from: width / 4, to: width * 3 / 4, by: 13) {
                let sx = Int((Double(x) + 0.5) * Double(source.x) / Double(width))
                let sy = Int((Double(y) + 0.5) * Double(source.y) / Double(height))
                let midpoint = linear(luma(sx, sy, source.x, source.y, 8), transfer)
                let observed = moved.red(x, y)
                error += abs(observed - midpoint)
                heldError += abs(linear(luma(sx, sy, source.x, source.y, 0), transfer) - midpoint)
                guard abs(rebuilt.red(x, y) - observed) < 0.003 else { throw Failure(description: "ping-pong mismatch") }
            }
        }
        guard !cold.timing.reusedPyramid, error < heldError * 0.55 else {
            let sampleX = width / 2, sampleY = height / 2
            let sx = Int((Double(sampleX) + 0.5) * Double(source.x) / Double(width))
            let sy = Int((Double(sampleY) + 0.5) * Double(source.y) / Double(height))
            let expected = [0,8,16].map { linear(luma(sx, sy, source.x, source.y, $0), transfer) }
            throw Failure(description: "\(transfer) \(height)p midpoint / held MAE: \(error) / \(heldError), center \(moved.red(sampleX,sampleY)) reference A/M/B \(expected)")
        }
        let scene = try await generate(b, cut)
        guard scene.timing.sceneCut, scene.lease == nil else { throw Failure(description: "scene cut published") }
        // 正确性读回结束后，按连续帧对采 8 次暖机 GPU 时间，绕开 CPU 读回与 PSO 构建。
        var times: [Double] = []
        var previous = cut
        for i in 5..<14 {
            let base = i.isMultiple(of: 2) ? a : b
            let current = PSDecodedVideoFrame(pixelBuffer: base.pixelBuffer, format: base.format, generation: 1,
                frame: UInt16(i), sequence: UInt64(i), measuredFirstReceiveNs: base.measuredFirstReceiveNs,
                decodeSubmittedNs: base.decodeSubmittedNs, decodeCompletedNs: base.decodeCompletedNs, codec: base.codec, duration: base.duration)
            let output = try await generate(previous, current)
            if !output.timing.sceneCut, let time = output.timing.gpuTotalMs { times.append(time) }
            previous = current
        }
        guard times.count == 8 else { throw Failure(description: "missing GPU timing") }
        times.sort()
        let timing = String(format: "%.2f / %.2f", (times[3] + times[4]) / 2, times[7])
        return "\(transfer.rawValue) \(width)x\(height) GPU P50/P95 \(timing) ms, midpoint/hold MAE \(String(format: "%.3f", error / heldError))"
    }
}

#if PSRC_FRAME_GENERATION_PROBE
// 独立探针仅使用单调时钟，合成 CVPixelBuffer 无 Rust 收包租约。
@_cdecl("psrc_media_clock_ns") func probeClock() -> UInt64 { DispatchTime.now().uptimeNanoseconds }
@_cdecl("psrc_media_packet_free") func probeFree(_ pointer: UnsafeMutableRawPointer?) {}

@main enum PSFrameGenerationGPUProbeMain {
    static func main() async {
        do { try await check() }
        catch {
            FileHandle.standardError.write(Data("\(error)\n".utf8))
            exit(1)
        }
    }
    static func check() async throws {
        guard let device = MTLCreateSystemDefaultDevice() else { throw PSFrameGenerationGPUProbe.Failure(description: "Metal device unavailable") }
        let url = URL(fileURLWithPath: CommandLine.arguments[1])
        let library = try device.makeLibrary(URL: url)
        let renderer = try PSMetalRenderer(statistics: .init(), libraryData: Data(contentsOf: url), failure: { _, _ in }, presented: { _ in })
        print(device.name)
        for transfer in [PSFrameGenerationGPUProbe.Transfer.sdr, .pq, .hlg] {
            for height in transfer == .hlg ? [720] : [540, 720, 1080] {
                print(try await PSFrameGenerationGPUProbe.run(device: device, library: library, renderer: renderer,
                                                              source: SIMD2(1920, 1080), height: height, transfer: transfer))
            }
        }
    }
}
#endif
