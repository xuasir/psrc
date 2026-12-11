import CoreVideo
import Foundation
@preconcurrency import Metal
import QuartzCore
import simd

struct PSFrameGenerationTiming: Sendable {
    let gpuTotalMs: Double?
    let cpuEncodeMs: Double
    let gpuQueueMs: Double
    let reusedPyramid: Bool
    let sceneCut: Bool
}

/// 候选与呈现票据共同持有 lease，最后一个引用释放时归还私密纹理池槽位。
final class PSGeneratedTextureLease: @unchecked Sendable {
    let texture: any MTLTexture
    let width: Int
    let height: Int
    private let lock = NSLock()
    private var release: (@Sendable () -> Void)?

    init(texture: any MTLTexture, release: @escaping @Sendable () -> Void) {
        self.texture = texture
        width = texture.width
        height = texture.height
        self.release = release
    }

    /// 切镜或失败路径在触发 completion 前主动归还槽位，避免下一帧立刻申请时因闭包尚未销毁而耗尽纹理池。
    func releaseNow() {
        let action = lock.withLock {
            let current = release
            release = nil
            return current
        }
        action?()
    }

    deinit { releaseNow() }
}

final class PSGeneratedTexturePool: @unchecked Sendable {
    private let lock = NSLock()
    private let textures: [any MTLTexture]
    private var occupied: UInt8 = 0

    init(textures: [any MTLTexture]) {
        precondition(textures.count <= 8)
        self.textures = textures
    }

    func acquire() -> PSGeneratedTextureLease? {
        lock.withLock {
            for index in textures.indices {
                let bit: UInt8 = 1 << index
                guard occupied & bit == 0 else { continue }
                occupied |= bit
                return PSGeneratedTextureLease(texture: textures[index]) { [self] in
                    lock.withLock { occupied &= ~bit }
                }
            }
            return nil
        }
    }
}

struct PSFrameGenerationOutput: Sendable {
    let lease: PSGeneratedTextureLease?
    let timing: PSFrameGenerationTiming
    let hdr: Bool
}

/// iOS 纯 Metal 轻量双向光流插帧处理器。
/// 直接消费 8-bit NV12 或 10-bit P010 硬件解码缓冲，输出扩展线性 rgba16Float 中间帧。
final class PSOpticalFlowFrameProcessor: @unchecked Sendable {
    enum Failure: Int, Error {
        case library = 1
        case commandQueue
        case textureAllocation
        case textureCache
        case unsupportedFormat
        case textureImport
        case commandBuffer
        case encoder
        case outputPoolExhausted
        case busy
        case gpuFailed
    }

    private struct PyramidParams {
        var yRange: SIMD2<Float>
        var padding: SIMD2<Float> = .zero
    }

    private struct OpticalFlowParams {
        var coarseToFineScale: SIMD2<Float>
        var radius: Int32
        var hasCoarse: Int32
    }

    private struct SceneCutState {
        var meanAbsDiff: Float
        var changedRatio: Float
        var isSceneCut: UInt32
        var padding: UInt32
    }

    private struct WarpUniforms {
        var range: SIMD4<Float>
        var coefficients: SIMD4<Float>
        var processing: SIMD4<Float>
        var primary0: SIMD4<Float>
        var primary1: SIMD4<Float>
        var primary2: SIMD4<Float>
        var flowToUvScale: SIMD2<Float>
        var padding: SIMD2<Float> = .zero
    }

    private struct ImportedSource: @unchecked Sendable {
        let frame: PSDecodedVideoFrame
        var luma: any MTLTexture
        var chroma: any MTLTexture
        let yRef: CVMetalTexture
        let uvRef: CVMetalTexture
        let yRange: SIMD2<Float>
    }

    let workWidth: Int
    let workHeight: Int
    private let commandQueue: any MTLCommandQueue
    private let textureCache: CVMetalTextureCache
    private let debandPipeline: any MTLComputePipelineState
    private var prevDeband: PSVideoDebandPlanes?
    private var currDeband: PSVideoDebandPlanes?
    private let pyramidFromY: any MTLComputePipelineState
    private let pyramidDownsample: any MTLComputePipelineState
    private let sceneCutReduce: any MTLComputePipelineState
    private let flowCoarse: any MTLComputePipelineState
    private let flowRefineLK: any MTLComputePipelineState
    private let flowSmooth: any MTLComputePipelineState
    private let warpPipeline: any MTLComputePipelineState
    private var prevPyramid: [any MTLTexture]
    private var currPyramid: [any MTLTexture]
    private let flowFwd: [any MTLTexture]
    private let flowBwd: [any MTLTexture]
    private let flowFwdSmooth: any MTLTexture
    private let flowBwdSmooth: any MTLTexture
    private let sceneCutBuffer: any MTLBuffer
    private let outputPool: PSGeneratedTexturePool
    private let lock = NSLock()
    private var busy = false
    private var historyEpoch: UInt64 = 0
    private var cachedDeband: SIMD4<Float>?
    private var cachedRange: SIMD4<Float>?
    private var cachedInputSize: SIMD2<Int>?
    private var cachedGeneration: UInt64?
    private var cachedSequence: UInt64?
    private var cachedSource: ImportedSource?

    init(device: any MTLDevice, workWidth: Int, workHeight: Int, library customLibrary: (any MTLLibrary)? = nil) throws {
        self.workWidth = max(16, (workWidth / 2) * 2)
        self.workHeight = max(16, (workHeight / 2) * 2)
        guard let library = customLibrary ?? device.makeDefaultLibrary() else { throw Failure.library }
        guard let commandQueue = device.makeCommandQueue() else { throw Failure.commandQueue }
        self.commandQueue = commandQueue

        func compute(_ name: String) throws -> any MTLComputePipelineState {
            guard let fn = library.makeFunction(name: name) else { throw Failure.library }
            return try device.makeComputePipelineState(function: fn)
        }
        debandPipeline = try compute("psVideoDeband")
        pyramidFromY = try compute("psFGPyramidFromY")
        pyramidDownsample = try compute("psFGPyramidDownsample")
        sceneCutReduce = try compute("psFGSceneCutReduce")
        flowCoarse = try compute("psFGOpticalFlowCoarse")
        flowRefineLK = try compute("psFGOpticalFlowRefineLK")
        flowSmooth = try compute("psFGOpticalFlowSmooth")
        warpPipeline = try compute("psFGOpticalFlowWarp")

        var cache: CVMetalTextureCache?
        guard CVMetalTextureCacheCreate(kCFAllocatorDefault, nil, device, nil, &cache) == kCVReturnSuccess,
              let cache
        else { throw Failure.textureCache }
        textureCache = cache

        func makeTexture(format: MTLPixelFormat, width: Int, height: Int, usage: MTLTextureUsage) throws -> any MTLTexture {
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(
                pixelFormat: format, width: max(1, width), height: max(1, height), mipmapped: false)
            descriptor.storageMode = .private
            descriptor.usage = usage
            guard let texture = device.makeTexture(descriptor: descriptor) else {
                throw Failure.textureAllocation
            }
            return texture
        }

        // 4 级亮度与流场金字塔（1/4、1/8、1/16、1/32 工作尺寸），与原帧分辨率解耦。
        let divisors = [4, 8, 16, 32]
        let w = self.workWidth
        let h = self.workHeight
        func makePyramid(_ format: MTLPixelFormat) throws -> [any MTLTexture] {
            try divisors.map { div in
                try makeTexture(
                    format: format,
                    width: max(8, w / div),
                    height: max(8, h / div),
                    usage: [.shaderRead, .shaderWrite])
            }
        }
        prevPyramid = try makePyramid(.r16Float)
        currPyramid = try makePyramid(.r16Float)
        flowFwd = try makePyramid(.rg16Float)
        flowBwd = try makePyramid(.rg16Float)
        flowFwdSmooth = try makeTexture(
            format: .rg16Float, width: flowFwd[0].width, height: flowFwd[0].height,
            usage: [.shaderRead, .shaderWrite])
        flowBwdSmooth = try makeTexture(
            format: .rg16Float, width: flowBwd[0].width, height: flowBwd[0].height,
            usage: [.shaderRead, .shaderWrite])

        guard let sceneCutBuffer = device.makeBuffer(
            length: MemoryLayout<SceneCutState>.stride,
            options: .storageModeShared)
        else { throw Failure.textureAllocation }
        self.sceneCutBuffer = sceneCutBuffer

        // 3 槽扩展线性 rgba16Float 私密输出池，兼容 SDR 与 10-bit HDR/EDR 管线。
        let outputs = try (0..<3).map { _ in
            try makeTexture(
                format: .rgba16Float, width: w, height: h,
                usage: [.shaderRead, .shaderWrite])
        }
        outputPool = PSGeneratedTexturePool(textures: outputs)
    }

    func invalidateHistory() {
        lock.withLock {
            historyEpoch &+= 1
            cachedGeneration = nil
            cachedSequence = nil
            cachedSource = nil
            cachedDeband = nil
            cachedRange = nil
            cachedInputSize = nil
            prevDeband = nil
            currDeband = nil
            CVMetalTextureCacheFlush(textureCache, 0)
        }
    }

    /// 异步编码并在单一专用 Metal 队列提交，零阻塞渲染主线。
    func generateAsync(
        previous: PSDecodedVideoFrame,
        current: PSDecodedVideoFrame,
        uniforms videoUniforms: PSVideoUniforms,
        isHighFrameRate: Bool,
        phase: Float = 0.5,
        completion: @escaping @Sendable (Result<PSFrameGenerationOutput, Error>) -> Void
    ) {
        let encodeStartedAt = CACurrentMediaTime() * 1_000
        // 场景归约缓冲与金字塔属于同一次交接。并发请求直接交还原帧调度。
        let available = lock.withLock {
            if busy { return false }
            busy = true
            return true
        }
        guard available else { completion(.failure(Failure.busy)); return }
        guard let output = outputPool.acquire() else {
            lock.withLock { busy = false }
            completion(.failure(Failure.outputPoolExhausted))
            return
        }

        let prevInputSize = SIMD2(CVPixelBufferGetWidth(previous.pixelBuffer), CVPixelBufferGetHeight(previous.pixelBuffer))
        let currInputSize = SIMD2(CVPixelBufferGetWidth(current.pixelBuffer), CVPixelBufferGetHeight(current.pixelBuffer))
        let (epoch, reused, prevCached, prevDebandState, currDebandState): (UInt64, Bool, ImportedSource?, PSVideoDebandPlanes?, PSVideoDebandPlanes?) = lock.withLock {
            let canReuse = cachedGeneration == previous.generation
                && cachedSequence == previous.sequence
                && cachedDeband == videoUniforms.deband
                && cachedRange == videoUniforms.range
                && cachedInputSize == prevInputSize
                && cachedSource != nil
            if canReuse {
                swap(&prevPyramid, &currPyramid)
                swap(&prevDeband, &currDeband)
                return (historyEpoch, true, cachedSource, prevDeband, currDeband)
            }
            return (historyEpoch, false, nil, prevDeband, currDeband)
        }

        do {
            let yRange = SIMD2(videoUniforms.range.x, videoUniforms.range.y)
            var prevImported = try prevCached ?? importPlanes(previous, yRange: yRange)
            var currImported = try importPlanes(current, yRange: yRange)
            guard let commandBuffer = commandQueue.makeCommandBuffer() else {
                throw Failure.commandBuffer
            }
            var nextPrevDeband = prevDebandState
            var nextCurrDeband = currDebandState
            if videoUniforms.deband.x > 0 {
                func filter(_ source: inout ImportedSource, using planes: inout PSVideoDebandPlanes?) throws {
                    let filtered = try PSVideoDebandPlanes.encode(device: commandQueue.device, pipeline: debandPipeline,
                        command: commandBuffer, luma: source.luma, chroma: source.chroma, uniforms: videoUniforms, cached: &planes)
                    source.luma = filtered.luma
                    source.chroma = filtered.chroma
                }
                if !reused { try filter(&prevImported, using: &nextPrevDeband) }
                try filter(&currImported, using: &nextCurrDeband)
            }
            guard let encoder = commandBuffer.makeComputeCommandEncoder() else {
                throw Failure.encoder
            }

            // 1. 构建归一化亮度金字塔（连续帧对复用前帧金字塔）
            let (prevPyr, currPyr) = lock.withLock { (prevPyramid, currPyramid) }
            if !reused {
                encodePyramid(encoder: encoder, sourceY: prevImported.luma, yRange: prevImported.yRange, levels: prevPyr)
            }
            encodePyramid(encoder: encoder, sourceY: currImported.luma, yRange: currImported.yRange, levels: currPyr)

            // 在 L3 上归约检测场景切换
            encoder.setComputePipelineState(sceneCutReduce)
            encoder.setTexture(prevPyr[3], index: 0)
            encoder.setTexture(currPyr[3], index: 1)
            encoder.setBuffer(sceneCutBuffer, offset: 0, index: 0)
            encoder.dispatchThreadgroups(
                MTLSize(width: 1, height: 1, depth: 1),
                threadsPerThreadgroup: MTLSize(width: 8, height: 8, depth: 1))

            // 2. 双向粗到细光流 + 亚像素 LK 精化 + 边缘保持平滑
            let coarseRadii: [Int32] = isHighFrameRate ? [0, 1, 1, 2] : [0, 1, 2, 3]
            encodeFlowDirection(
                encoder: encoder, sourceLevels: currPyr, targetLevels: prevPyr,
                flowLevels: flowFwd, smoothOutput: flowFwdSmooth, coarseRadii: coarseRadii)
            encodeFlowDirection(
                encoder: encoder, sourceLevels: prevPyr, targetLevels: currPyr,
                flowLevels: flowBwd, smoothOutput: flowBwdSmooth, coarseRadii: coarseRadii)

            // 3. 单 Pass 双向 NV12/P010 Warp + 遮挡融合 + 静态 HUD 保护 -> 扩展线性 rgba16Float
            var warpUniforms = WarpUniforms(
                range: videoUniforms.range,
                coefficients: videoUniforms.coefficients,
                processing: SIMD4(videoUniforms.processing.x, videoUniforms.processing.y, 0, phase),
                primary0: videoUniforms.primary0,
                primary1: videoUniforms.primary1,
                primary2: videoUniforms.primary2,
                flowToUvScale: SIMD2(1.0 / Float(flowFwdSmooth.width), 1.0 / Float(flowFwdSmooth.height)))
            encoder.setComputePipelineState(warpPipeline)
            encoder.setTexture(prevImported.luma, index: 0)
            encoder.setTexture(prevImported.chroma, index: 1)
            encoder.setTexture(currImported.luma, index: 2)
            encoder.setTexture(currImported.chroma, index: 3)
            encoder.setTexture(flowFwdSmooth, index: 4)
            encoder.setTexture(flowBwdSmooth, index: 5)
            encoder.setTexture(output.texture, index: 6)
            encoder.setBytes(&warpUniforms, length: MemoryLayout<WarpUniforms>.stride, index: 0)
            encoder.setBuffer(sceneCutBuffer, offset: 0, index: 1)
            dispatch2D(encoder: encoder, width: workWidth, height: workHeight)
            encoder.endEncoding()

            lock.withLock {
                guard historyEpoch == epoch else { return }
                prevDeband = nextPrevDeband
                currDeband = nextCurrDeband
                cachedGeneration = current.generation
                cachedSequence = current.sequence
                cachedSource = currImported
                cachedDeband = videoUniforms.deband
                cachedRange = videoUniforms.range
                cachedInputSize = currInputSize
            }
            let retainedRefs = (prevImported, currImported)
            let isHDR = videoUniforms.processing.x > 0
            let submittedAt = CACurrentMediaTime() * 1_000
            let encodeMs = max(0, submittedAt - encodeStartedAt)

            commandBuffer.addCompletedHandler { [self] buffer in
                withExtendedLifetime(retainedRefs) {}
                guard buffer.status == .completed else {
                    output.releaseNow()
                    invalidateHistory()
                    lock.withLock { busy = false }
                    completion(.failure(buffer.error ?? Failure.gpuFailed))
                    return
                }
                let isSceneCut = sceneCutBuffer.contents()
                    .assumingMemoryBound(to: SceneCutState.self).pointee.isSceneCut != 0
                let gpuMs = Self.gpuDurationMs(buffer)
                let queueMs = buffer.gpuStartTime > 0 ? max(0, buffer.gpuStartTime * 1_000 - submittedAt) : 0
                let timing = PSFrameGenerationTiming(
                    gpuTotalMs: gpuMs,
                    cpuEncodeMs: encodeMs,
                    gpuQueueMs: queueMs,
                    reusedPyramid: reused,
                    sceneCut: isSceneCut)
                if isSceneCut { output.releaseNow() }
                lock.withLock { busy = false }
                completion(.success(.init(lease: isSceneCut ? nil : output, timing: timing, hdr: isHDR)))
            }
            commandBuffer.commit()
        } catch {
            output.releaseNow()
            invalidateHistory()
            lock.withLock { busy = false }
            completion(.failure(error))
        }
    }

    private func encodePyramid(
        encoder: any MTLComputeCommandEncoder,
        sourceY: any MTLTexture,
        yRange: SIMD2<Float>,
        levels: [any MTLTexture]
    ) {
        var params = PyramidParams(yRange: yRange)
        encoder.setComputePipelineState(pyramidFromY)
        encoder.setTexture(sourceY, index: 0)
        encoder.setTexture(levels[0], index: 1)
        encoder.setBytes(&params, length: MemoryLayout<PyramidParams>.stride, index: 0)
        dispatch2D(encoder: encoder, width: levels[0].width, height: levels[0].height)

        encoder.setComputePipelineState(pyramidDownsample)
        for level in 1..<levels.count {
            encoder.setTexture(levels[level - 1], index: 0)
            encoder.setTexture(levels[level], index: 1)
            dispatch2D(encoder: encoder, width: levels[level].width, height: levels[level].height)
        }
    }

    private func encodeFlowDirection(
        encoder: any MTLComputeCommandEncoder,
        sourceLevels: [any MTLTexture],
        targetLevels: [any MTLTexture],
        flowLevels: [any MTLTexture],
        smoothOutput: any MTLTexture,
        coarseRadii: [Int32]
    ) {
        encoder.setComputePipelineState(flowCoarse)
        for level in stride(from: 3, through: 1, by: -1) {
            let hasCoarse: Int32 = level == 3 ? 0 : 1
            let coarseTex = level == 3 ? flowLevels[0] : flowLevels[level + 1]
            let scale = level == 3
                ? SIMD2<Float>(1, 1)
                : SIMD2<Float>(
                    Float(flowLevels[level].width) / Float(coarseTex.width),
                    Float(flowLevels[level].height) / Float(coarseTex.height))
            var params = OpticalFlowParams(
                coarseToFineScale: scale, radius: coarseRadii[level], hasCoarse: hasCoarse)
            encoder.setTexture(sourceLevels[level], index: 0)
            encoder.setTexture(targetLevels[level], index: 1)
            encoder.setTexture(coarseTex, index: 2)
            encoder.setTexture(flowLevels[level], index: 3)
            encoder.setBytes(&params, length: MemoryLayout<OpticalFlowParams>.stride, index: 0)
            dispatchThreadgroups2D(encoder: encoder, width: flowLevels[level].width, height: flowLevels[level].height)
        }

        let scale0 = SIMD2<Float>(
            Float(flowLevels[0].width) / Float(flowLevels[1].width),
            Float(flowLevels[0].height) / Float(flowLevels[1].height))
        var refineParams = OpticalFlowParams(coarseToFineScale: scale0, radius: 0, hasCoarse: 1)
        encoder.setComputePipelineState(flowRefineLK)
        encoder.setTexture(sourceLevels[0], index: 0)
        encoder.setTexture(targetLevels[0], index: 1)
        encoder.setTexture(flowLevels[1], index: 2)
        encoder.setTexture(flowLevels[0], index: 3)
        encoder.setBytes(&refineParams, length: MemoryLayout<OpticalFlowParams>.stride, index: 0)
        dispatchThreadgroups2D(encoder: encoder, width: flowLevels[0].width, height: flowLevels[0].height)

        encoder.setComputePipelineState(flowSmooth)
        encoder.setTexture(flowLevels[0], index: 0)
        encoder.setTexture(sourceLevels[0], index: 1)
        encoder.setTexture(smoothOutput, index: 2)
        dispatch2D(encoder: encoder, width: smoothOutput.width, height: smoothOutput.height)
    }

    private func importPlanes(_ frame: PSDecodedVideoFrame, yRange: SIMD2<Float>) throws -> ImportedSource {
        let buffer = frame.pixelBuffer
        guard CVPixelBufferGetPlaneCount(buffer) == 2 else { throw Failure.unsupportedFormat }
        let type = CVPixelBufferGetPixelFormatType(buffer)
        let tenBit = [kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange].contains(type)
        guard tenBit || [kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange].contains(type) else {
            throw Failure.unsupportedFormat
        }
        var yRef: CVMetalTexture?
        var uvRef: CVMetalTexture?
        let (yStatus, uvStatus) = lock.withLock { () -> (CVReturn, CVReturn) in
            let ys = CVMetalTextureCacheCreateTextureFromImage(
                kCFAllocatorDefault, textureCache, buffer, nil,
                tenBit ? .r16Unorm : .r8Unorm,
                CVPixelBufferGetWidthOfPlane(buffer, 0),
                CVPixelBufferGetHeightOfPlane(buffer, 0), 0, &yRef)
            let uvs = CVMetalTextureCacheCreateTextureFromImage(
                kCFAllocatorDefault, textureCache, buffer, nil,
                tenBit ? .rg16Unorm : .rg8Unorm,
                CVPixelBufferGetWidthOfPlane(buffer, 1),
                CVPixelBufferGetHeightOfPlane(buffer, 1), 1, &uvRef)
            return (ys, uvs)
        }
        guard yStatus == kCVReturnSuccess, uvStatus == kCVReturnSuccess,
              let yRef, let uvRef,
              let luma = CVMetalTextureGetTexture(yRef),
              let chroma = CVMetalTextureGetTexture(uvRef)
        else { throw Failure.textureImport }
        return ImportedSource(frame: frame, luma: luma, chroma: chroma, yRef: yRef, uvRef: uvRef, yRange: yRange)
    }

    private func dispatch2D(encoder: any MTLComputeCommandEncoder, width: Int, height: Int) {
        dispatchThreadgroups2D(encoder: encoder, width: width, height: height)
    }

    private func dispatchThreadgroups2D(encoder: any MTLComputeCommandEncoder, width: Int, height: Int) {
        let groups = MTLSize(width: (width + 7) / 8, height: (height + 7) / 8, depth: 1)
        encoder.dispatchThreadgroups(groups, threadsPerThreadgroup: MTLSize(width: 8, height: 8, depth: 1))
    }

    private static func gpuDurationMs(_ buffer: any MTLCommandBuffer) -> Double? {
        let start = buffer.gpuStartTime
        let end = buffer.gpuEndTime
        guard start.isFinite, end.isFinite, start > 0, end > start else { return nil }
        return (end - start) * 1_000
    }
}
