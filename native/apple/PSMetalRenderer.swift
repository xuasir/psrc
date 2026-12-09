import CoreGraphics
import CoreVideo
import Foundation
@preconcurrency import Metal
#if canImport(MetalFX)
@preconcurrency import MetalFX
#endif
@preconcurrency import QuartzCore
import simd

final class PSMetalRenderer: @unchecked Sendable {
    struct Settings: Sendable, Equatable {
        var aspect: PSVideoAspectMode = .fit
        var preset: PSMetalRenderPreset = .balanced
        var displayP3 = true
        var sharpening: Double = 0.3
        var toneMapping: PSHDRToneMappingMode = .automatic
        var headroom: Float = 1
        var deband: PSVideoDebandMode = .off
    }
    /// 主线程配置表面后，将同一份参数快照交给渲染队列。
    private struct DrawState: @unchecked Sendable {
        let layer: CAMetalLayer
        let frame: PSDecodedVideoFrame?
        let settings: Settings
        let generation: UInt64
        let renderEpoch: UInt64
        let isCandidate: Bool
    }
    private final class Resources: @unchecked Sendable {
        let frame: PSDecodedVideoFrame
        let y: CVMetalTexture
        let uv: CVMetalTexture
        var luma: any MTLTexture
        var chroma: any MTLTexture
        var processingTextures: [any MTLTexture] = []
        init(frame: PSDecodedVideoFrame, y: CVMetalTexture, uv: CVMetalTexture, luma: any MTLTexture, chroma: any MTLTexture) {
            self.frame = frame; self.y = y; self.uv = uv; self.luma = luma; self.chroma = chroma
        }
    }
#if canImport(MetalFX)
    private struct Scaling {
        let source: SIMD2<Int>
        let target: SIMD2<Int>
        let hdr: Bool
        let scaler: any MTLFXSpatialScaler
        let input: any MTLTexture
        let output: any MTLTexture
    }
#endif
    let device: any MTLDevice
    private struct Debanding {
        let size: SIMD4<Int>
        let luma: any MTLTexture
        let chroma: any MTLTexture
    }
    private var debanding: Debanding?
    private let commands: any MTLCommandQueue
    private let debandPipeline: any MTLComputePipelineState
    private let videoPipeline: any MTLRenderPipelineState
    private let texturePipeline: any MTLRenderPipelineState
    private let linearSampler: any MTLSamplerState
    private let nearestSampler: any MTLSamplerState
    private let cache: CVMetalTextureCache
    private let queue = DispatchQueue(label: "com.xuasir.psrc.video.render", qos: .userInteractive)
    private let lock = NSLock()
    private var layer: CAMetalLayer?
    private var candidate: PSDecodedVideoFrame?
    private var retainedFrame: PSDecodedVideoFrame?
    private var generation: UInt64 = 0
    private var newestSequence: UInt64 = 0
    private var settings = Settings()
    private var scheduled = false
    private var gpuBusy = false
    private var stopped = false
    private var acceptsFrames = true
    private var needsRedraw = true
    private var renderEpoch: UInt64 = 0
    private var failedRenderEpoch: UInt64?
    private var lastPresentedSequence: UInt64?
    private var lastPresentedGeneration: UInt64?
    private var lastSubmitNs: UInt64 = 0
#if canImport(MetalFX)
    private var scaling: Scaling?
#endif
    private let statistics: PSMediaStatistics
    private let failure: @Sendable (UInt64, Error) -> Void
    private let presented: @Sendable (UInt64) -> Void

    init(statistics: PSMediaStatistics, libraryData: Data? = nil, failure: @escaping @Sendable (UInt64, Error) -> Void, presented: @escaping @Sendable (UInt64) -> Void) throws {
        guard let device = MTLCreateSystemDefaultDevice(), let commands = device.makeCommandQueue() else { throw PSMediaError.metalUnavailable }
        // iOS 使用应用 Metal 库；桌面宿主传入随 Cargo 构建的同源库。
        let library: (any MTLLibrary)?
        if let libraryData {
            library = try libraryData.withUnsafeBytes { try device.makeLibrary(data: DispatchData(bytes: $0)) }
        } else { library = device.makeDefaultLibrary() }
        guard let library,
              let vertex = library.makeFunction(name: "psVideoVertex"), let videoFragment = library.makeFunction(name: "psVideoFragment"), let textureFragment = library.makeFunction(name: "psVideoTextureFragment"), let debandFunction = library.makeFunction(name: "psVideoDeband") else { throw PSMediaError.metalUnavailable }
        self.device = device; self.commands = commands; self.statistics = statistics; self.failure = failure; self.presented = presented
        debandPipeline = try device.makeComputePipelineState(function: debandFunction)
        let descriptor = MTLRenderPipelineDescriptor()
        descriptor.vertexFunction = vertex; descriptor.fragmentFunction = videoFragment; descriptor.colorAttachments[0].pixelFormat = .rgba16Float
        videoPipeline = try device.makeRenderPipelineState(descriptor: descriptor)
        descriptor.fragmentFunction = textureFragment
        texturePipeline = try device.makeRenderPipelineState(descriptor: descriptor)
        let sampler = MTLSamplerDescriptor()
        sampler.minFilter = .linear; sampler.magFilter = .linear; sampler.sAddressMode = .clampToEdge; sampler.tAddressMode = .clampToEdge
        guard let linear = device.makeSamplerState(descriptor: sampler) else { throw PSMediaError.metalUnavailable }
        linearSampler = linear
        sampler.minFilter = .nearest; sampler.magFilter = .nearest
        guard let nearest = device.makeSamplerState(descriptor: sampler) else { throw PSMediaError.metalUnavailable }
        nearestSampler = nearest
        var cache: CVMetalTextureCache?
        guard CVMetalTextureCacheCreate(kCFAllocatorDefault, nil, device, nil, &cache) == kCVReturnSuccess, let cache else { throw PSMediaError.metalUnavailable }
        self.cache = cache
#if targetEnvironment(simulator)
        statistics.update { $0.presentationSource = "gpuCompleted" }
#endif
    }
    @MainActor func attach(_ layer: CAMetalLayer) {
        layer.device = device; layer.pixelFormat = .rgba16Float; layer.framebufferOnly = true
        layer.maximumDrawableCount = 2; layer.allowsNextDrawableTimeout = true; layer.presentsWithTransaction = false
        lock.withLock { self.layer = layer; stopped = false; needsRedraw = true; renderEpoch &+= 1 }
        configureLayer(layer, settings: lock.withLock { settings })
    }
    @MainActor func configure(_ settings: Settings) {
        lock.withLock {
            if self.settings != settings { self.settings = settings; renderEpoch &+= 1 }
        }
        // 表面色域与着色参数在下一次 GPU 提交一起生效，等待当前在途帧完成。
        requestDraw(force: true)
    }
    @MainActor private func configureLayer(_ layer: CAMetalLayer, settings: Settings) {
        dispatchPrecondition(condition: .onQueue(.main))
        layer.colorspace = CGColorSpace(name: settings.displayP3 ? CGColorSpace.extendedLinearDisplayP3 : CGColorSpace.extendedLinearSRGB)
        layer.wantsExtendedDynamicRangeContent = settings.toneMapping == .automatic && settings.headroom > 1
    }
    func enqueue(_ frame: PSDecodedVideoFrame) {
        lock.withLock {
            guard !stopped, acceptsFrames, frame.generation >= generation else { return }
            if frame.generation != generation {
                generation = frame.generation; candidate = nil; retainedFrame = nil; newestSequence = 0
                renderEpoch &+= 1
            }
            guard frame.sequence >= newestSequence else { return }
            newestSequence = frame.sequence
            if candidate != nil { statistics.update { $0.candidateReplaced += 1 } }
            candidate = frame
            needsRedraw = true
        }
        requestDraw()
    }
    func reset(generation: UInt64) {
        lock.withLock { self.generation = generation; candidate = nil; retainedFrame = nil; newestSequence = 0; needsRedraw = true; renderEpoch &+= 1 }
        queue.async { [weak self] in
            guard let self else { return }
            self.clearProcessing()
            CVMetalTextureCacheFlush(self.cache, 0)
        }
        requestDraw()
    }
    func setAcceptsFrames(_ enabled: Bool) { lock.withLock { acceptsFrames = enabled } }
    var scopeSnapshot: (generation: UInt64, renderEpoch: UInt64) { lock.withLock { (generation, renderEpoch) } }
    /// 迟到的 GPU/纹理失败携带提交代次；同一呈现代次只终结一次。
    func reportFailure(_ error: Error, generation: UInt64, renderEpoch: UInt64) {
        let current = lock.withLock {
            guard generation > 0, generation == self.generation, renderEpoch == self.renderEpoch,
                  !stopped, acceptsFrames, failedRenderEpoch != renderEpoch else { return false }
            failedRenderEpoch = renderEpoch
            return true
        }
        if current { failure(generation, error) }
    }
    func displayTick() { statistics.update { $0.displayTicks += 1 }; requestDraw() }
    func setCadenceSource(_ source: String) { statistics.update { $0.cadenceSource = source } }
    func detach() {
        lock.withLock { layer = nil; candidate = nil; retainedFrame = nil; stopped = true; renderEpoch &+= 1 }
        queue.async { [weak self] in self?.clearProcessing() }
    }
    func requestDraw(force: Bool = false) {
        let schedule = lock.withLock {
            if force { needsRedraw = true }
            let now = psrc_media_clock_ns()
            let expired = retainedFrame.map { frame in
                Double(now - min(now, frame.firstReceiveNs)) / 1_000_000_000 > 1
            } ?? false
            // 缩放期间 drawable 可能被系统替换，首个显示反馈到达前按源节拍重绘保留帧。
            let awaitingPresentation = retainedFrame.map { frame in
                lastPresentedGeneration != generation && now - min(now, lastSubmitNs) >= UInt64(max(1.0 / 120, frame.duration) * 1_000_000_000)
            } ?? false
            guard needsRedraw || candidate != nil || expired || awaitingPresentation else { return false }
            guard !scheduled, !gpuBusy, !stopped, failedRenderEpoch != renderEpoch, layer != nil else { return false }
            scheduled = true
            return true
        }
        if schedule { Task { @MainActor [weak self] in self?.prepareDraw() } }
    }
    @MainActor private func prepareDraw() {
        let state = lock.withLock { () -> DrawState? in
            guard let layer, !stopped, !gpuBusy, failedRenderEpoch != renderEpoch else { return nil }
            return DrawState(layer: layer, frame: candidate ?? retainedFrame, settings: settings,
                             generation: generation, renderEpoch: renderEpoch, isCandidate: candidate != nil)
        }
        guard let state else { lock.withLock { scheduled = false }; return }
        // UIView/NSView 所属图层由主线程配置；纹理与 GPU 提交继续沿渲染队列执行。
        configureLayer(state.layer, settings: state.settings)
        queue.async { [weak self] in self?.draw(state) }
    }
    private func draw(_ state: DrawState) {
        defer { lock.withLock { scheduled = false } }
        let layer = state.layer, possibleFrame = state.frame, settings = state.settings
        let generation = state.generation, renderEpoch = state.renderEpoch, isCandidate = state.isCandidate
        guard layer.drawableSize.width > 0, layer.drawableSize.height > 0 else { return }
        guard let drawable = layer.nextDrawable() else { statistics.update { $0.drawableUnavailable += 1 }; return }
        guard let command = commands.makeCommandBuffer() else { return }
        let now = psrc_media_clock_ns()
        let frame = possibleFrame.flatMap { frame -> PSDecodedVideoFrame? in
            // 冷启动允许首个有效帧经过解码器预热，稳定播放约束最新候选延迟。
            let firstFrame = lock.withLock { lastPresentedGeneration != generation }
            let budget: UInt64 = isCandidate && !firstFrame ? 100_000_000 : 1_000_000_000
            if now - min(now, frame.firstReceiveNs) > budget { statistics.update { $0.staleFrames += 1 }; return nil }
            return frame
        }
        do {
            var resource: Resources?
            var passes: UInt64 = 1
            if let frame {
                resource = try importFrame(frame)
                var uniforms = PSVideoColor.uniforms(frame: frame, displayP3: settings.displayP3, headroom: settings.toneMapping == .sdr ? 1 : settings.headroom, sharpening: settings.sharpening, quality: settings.preset == .highQuality, deband: settings.deband)
                if settings.deband != .off {
                    try encodeDeband(command, resources: resource!, uniforms: uniforms)
                    passes += 1
                }
                let source = SIMD2(CVPixelBufferGetWidth(frame.pixelBuffer), CVPixelBufferGetHeight(frame.pixelBuffer))
                let target = SIMD2(drawable.texture.width, drawable.texture.height)
                var usedScaler = false
#if canImport(MetalFX)
                if settings.preset == .metalFX, MTLFXSpatialScalerDescriptor.supportsDevice(device), let scaled = try scaling(source: source, target: target, hdr: frame.codec == "hevcHdr") {
                    // 超分输入保留平滑后的颜色；锐化与抖动只在最终显示分辨率执行。
                    var inputUniforms = uniforms
                    inputUniforms.processing.z = 0; inputUniforms.deband.z = 0
                    try encodeVideo(command, output: scaled.input, resources: resource!, uniforms: inputUniforms, sampler: linearSampler)
                    scaled.scaler.colorTexture = scaled.input; scaled.scaler.outputTexture = scaled.output
                    scaled.scaler.inputContentWidth = source.x; scaled.scaler.inputContentHeight = source.y
                    scaled.scaler.encode(commandBuffer: command)
                    uniforms.geometry = geometry(source: source, target: target, mode: settings.aspect)
                    try encodeTexture(command, output: drawable.texture, input: scaled.output, uniforms: uniforms)
                    resource?.processingTextures += [scaled.input, scaled.output]
                    passes += 2
                    usedScaler = true
                }
#endif
                if !usedScaler {
                    uniforms.geometry = geometry(source: source, target: target, mode: settings.aspect)
                    try encodeVideo(command, output: drawable.texture, resources: resource!, uniforms: uniforms, sampler: settings.preset == .fast ? nearestSampler : linearSampler)
                }
            } else {
                let descriptor = renderPass(drawable.texture)
                guard let encoder = command.makeRenderCommandEncoder(descriptor: descriptor) else { throw PSMediaError.metalUnavailable }
                encoder.endEncoding()
            }
            let accepted = lock.withLock { () -> Bool in
                guard !stopped, generation == self.generation, renderEpoch == self.renderEpoch else { return false }
                if candidate?.sequence == possibleFrame?.sequence { candidate = nil }
                needsRedraw = candidate != nil
                gpuBusy = true; retainedFrame = frame
                lastSubmitNs = now
                return true
            }
            guard accepted else { return }
            statistics.update { $0.inFlight = 1 }
            if let frame { statistics.submitted(frame, at: now, passes: passes) }
            let lease = resource
            command.addCompletedHandler { [weak self, lease] command in
                withExtendedLifetime(lease) {}
                guard let self else { return }
                self.lock.withLock {
                    self.statistics.update { $0.inFlight = 0 }
                    self.gpuBusy = false
                }
                if command.status == .error { self.reportFailure(command.error ?? PSMediaError.metalUnavailable, generation: generation, renderEpoch: renderEpoch) }
#if targetEnvironment(simulator)
                if command.status == .completed, let frame {
                    self.recordPresentation(frame, generation: generation, renderEpoch: renderEpoch, submittedNs: now)
                }
#endif
                self.requestDraw()
            }
#if !targetEnvironment(simulator)
            if frame != nil {
                drawable.addPresentedHandler { [weak self, lease] _ in
                    withExtendedLifetime(lease) {}
                    guard let self, let frame else { return }
                    self.recordPresentation(frame, generation: generation, renderEpoch: renderEpoch, submittedNs: now)
                }
            }
#endif
            command.present(drawable)
            command.commit()
        } catch { reportFailure(error, generation: generation, renderEpoch: renderEpoch) }
    }
    private func recordPresentation(_ frame: PSDecodedVideoFrame, generation: UInt64, renderEpoch: UInt64, submittedNs: UInt64) {
        let result = lock.withLock { () -> (unique: Bool, first: Bool) in
            guard generation == self.generation, renderEpoch == self.renderEpoch, !stopped,
                  lastPresentedSequence != frame.sequence || lastPresentedGeneration != generation else { return (false, false) }
            let first = lastPresentedGeneration != generation
            lastPresentedSequence = frame.sequence; lastPresentedGeneration = generation
            return (true, first)
        }
        guard result.unique else { return }
        statistics.presented(submittedNs: submittedNs, at: psrc_media_clock_ns())
        if result.first { presented(generation) }
    }
    private func importFrame(_ frame: PSDecodedVideoFrame) throws -> Resources {
        let buffer = frame.pixelBuffer
        guard CVPixelBufferGetPlaneCount(buffer) == 2 else { throw PSMediaError.formatUnavailable }
        let type = CVPixelBufferGetPixelFormatType(buffer)
        let tenBit = [kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange].contains(type)
        guard tenBit || [kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange].contains(type) else { throw PSMediaError.formatUnavailable }
        var y: CVMetalTexture?, uv: CVMetalTexture?
        let first = CVMetalTextureCacheCreateTextureFromImage(kCFAllocatorDefault, cache, buffer, nil, tenBit ? .r16Unorm : .r8Unorm, CVPixelBufferGetWidthOfPlane(buffer, 0), CVPixelBufferGetHeightOfPlane(buffer, 0), 0, &y)
        let second = CVMetalTextureCacheCreateTextureFromImage(kCFAllocatorDefault, cache, buffer, nil, tenBit ? .rg16Unorm : .rg8Unorm, CVPixelBufferGetWidthOfPlane(buffer, 1), CVPixelBufferGetHeightOfPlane(buffer, 1), 1, &uv)
        guard first == kCVReturnSuccess, second == kCVReturnSuccess, let y, let uv, let luma = CVMetalTextureGetTexture(y), let chroma = CVMetalTextureGetTexture(uv) else { throw PSMediaError.metalUnavailable }
        return Resources(frame: frame, y: y, uv: uv, luma: luma, chroma: chroma)
    }
    private func clearProcessing() {
        debanding = nil
#if canImport(MetalFX)
        scaling = nil
#endif
    }
    private func encodeDeband(_ command: any MTLCommandBuffer, resources: Resources, uniforms: PSVideoUniforms) throws {
        let size = SIMD4(resources.luma.width, resources.luma.height, resources.chroma.width, resources.chroma.height)
        if debanding?.size != size {
            func texture(_ format: MTLPixelFormat, _ width: Int, _ height: Int) throws -> any MTLTexture {
                let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: format, width: width, height: height, mipmapped: false)
                descriptor.usage = [.shaderRead, .shaderWrite]; descriptor.storageMode = .private
                guard let result = device.makeTexture(descriptor: descriptor) else { throw PSMediaError.metalUnavailable }
                return result
            }
            debanding = try Debanding(size: size, luma: texture(.r16Float, size.x, size.y), chroma: texture(.rg16Float, size.z, size.w))
        }
        guard let target = debanding, let encoder = command.makeComputeCommandEncoder() else { throw PSMediaError.metalUnavailable }
        encoder.setComputePipelineState(debandPipeline)
        for (input, output, range) in [(resources.luma, target.luma, uniforms.range.y), (resources.chroma, target.chroma, uniforms.range.w)] {
            let scale = Float(input.width) / Float(size.x)
            var parameters = SIMD4(uniforms.deband.x * range, max(1, uniforms.deband.y * scale), 0, 0)
            encoder.setBytes(&parameters, length: MemoryLayout<SIMD4<Float>>.stride, index: 0)
            encoder.setTexture(input, index: 0); encoder.setTexture(output, index: 1)
            let width = debandPipeline.threadExecutionWidth
            let height = min(8, debandPipeline.maxTotalThreadsPerThreadgroup / width)
            encoder.dispatchThreads(MTLSize(width: output.width, height: output.height, depth: 1), threadsPerThreadgroup: MTLSize(width: width, height: height, depth: 1))
        }
        encoder.endEncoding()
        resources.luma = target.luma; resources.chroma = target.chroma
        resources.processingTextures += [target.luma, target.chroma]
    }
#if canImport(MetalFX)
    private func scaling(source: SIMD2<Int>, target: SIMD2<Int>, hdr: Bool) throws -> Scaling? {
        if let scaling, scaling.source == source, scaling.target == target, scaling.hdr == hdr { return scaling }
        let descriptor = MTLFXSpatialScalerDescriptor()
        descriptor.inputWidth = source.x; descriptor.inputHeight = source.y; descriptor.outputWidth = target.x; descriptor.outputHeight = target.y
        descriptor.colorTextureFormat = .rgba16Float; descriptor.outputTextureFormat = .rgba16Float; descriptor.colorProcessingMode = hdr ? .hdr : .linear
        guard let scaler = descriptor.makeSpatialScaler(device: device) else { return nil }
        let inputDescriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: source.x, height: source.y, mipmapped: false)
        // MetalFX 在不同 GPU 上可使用渲染或计算通道，纹理用途以实际 scaler 要求为准。
        inputDescriptor.usage = scaler.colorTextureUsage.union([.renderTarget, .shaderRead]); inputDescriptor.storageMode = .private
        let outputDescriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: target.x, height: target.y, mipmapped: false)
        outputDescriptor.usage = scaler.outputTextureUsage.union(.shaderRead); outputDescriptor.storageMode = .private
        guard let input = device.makeTexture(descriptor: inputDescriptor), let output = device.makeTexture(descriptor: outputDescriptor) else { throw PSMediaError.metalUnavailable }
        let result = Scaling(source: source, target: target, hdr: hdr, scaler: scaler, input: input, output: output)
        scaling = result
        return result
    }
#endif
    private func renderPass(_ texture: any MTLTexture) -> MTLRenderPassDescriptor {
        let result = MTLRenderPassDescriptor()
        result.colorAttachments[0].texture = texture; result.colorAttachments[0].loadAction = .clear; result.colorAttachments[0].storeAction = .store
        result.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 1)
        return result
    }
    private func encodeVideo(_ command: any MTLCommandBuffer, output: any MTLTexture, resources: Resources, uniforms: PSVideoUniforms, sampler: any MTLSamplerState) throws {
        guard let encoder = command.makeRenderCommandEncoder(descriptor: renderPass(output)) else { throw PSMediaError.metalUnavailable }
        var uniforms = uniforms
        encoder.setRenderPipelineState(videoPipeline); encoder.setVertexBytes(&uniforms, length: MemoryLayout<PSVideoUniforms>.stride, index: 0)
        encoder.setFragmentBytes(&uniforms, length: MemoryLayout<PSVideoUniforms>.stride, index: 0)
        encoder.setFragmentTexture(resources.luma, index: 0); encoder.setFragmentTexture(resources.chroma, index: 1); encoder.setFragmentSamplerState(sampler, index: 0)
        encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4); encoder.endEncoding()
    }
    private func encodeTexture(_ command: any MTLCommandBuffer, output: any MTLTexture, input: any MTLTexture, uniforms: PSVideoUniforms) throws {
        guard let encoder = command.makeRenderCommandEncoder(descriptor: renderPass(output)) else { throw PSMediaError.metalUnavailable }
        var uniforms = uniforms
        encoder.setRenderPipelineState(texturePipeline); encoder.setVertexBytes(&uniforms, length: MemoryLayout<PSVideoUniforms>.stride, index: 0)
        encoder.setFragmentBytes(&uniforms, length: MemoryLayout<PSVideoUniforms>.stride, index: 0)
        encoder.setFragmentTexture(input, index: 0); encoder.setFragmentSamplerState(linearSampler, index: 0)
        encoder.drawPrimitives(type: .triangleStrip, vertexStart: 0, vertexCount: 4); encoder.endEncoding()
    }
    private func geometry(source: SIMD2<Int>, target: SIMD2<Int>, mode: PSVideoAspectMode) -> SIMD4<Float> {
        let ratio = Float(source.x) / Float(source.y) / (Float(target.x) / Float(target.y))
        switch mode {
        case .fit: return ratio > 1 ? SIMD4(1, 1 / ratio, 0, 0) : SIMD4(ratio, 1, 0, 0)
        case .stretch: return SIMD4(1, 1, 0, 0)
        case .fill: return ratio > 1 ? SIMD4(ratio, 1, 0, 0) : SIMD4(1, 1 / ratio, 0, 0)
        case .zoom: return ratio > 1 ? SIMD4(ratio * 1.15, 1.15, 0, 0) : SIMD4(1.15, 1.15 / ratio, 0, 0)
        }
    }
}
