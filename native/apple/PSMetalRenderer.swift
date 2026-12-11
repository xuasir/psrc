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
#if os(iOS)
        var frameGeneration = PSFrameInterpolator.Options()
#endif
        var usesEDR: Bool { toneMapping == .automatic && headroom > 1 }
    }
    private enum DrawRequest: @unchecked Sendable {
        case configureLayer
        case draw(CAMetalLayer, epoch: UInt64)
    }
    fileprivate final class Resources: @unchecked Sendable {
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
    private var debanding: PSVideoDebandPlanes?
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
    // 从调度、取得 drawable 到 GPU 完成共用一个位置。
    private var drawing = false
    private var needsLayerConfiguration = false
    private var stopped = false
    private var acceptsFrames = true
    private var needsRedraw = true
    private var renderEpoch: UInt64 = 0
    private var failedRenderEpoch: UInt64?
    private var lastPresentedSequence: UInt64?
    private var lastPresentedGeneration: UInt64?
    private var lastSubmitNs: UInt64 = 0
#if canImport(MetalFX)
    private(set) var scalerCreations = 0
    private var scalers: [Scaling] = []
#endif
#if os(iOS)
    private var interpolator: PSFrameInterpolator?
    private var displayClock = PSFrameDisplayClock()
    private var unavailableSource: PSFrameInterpolator.Source?
    private var decodedFPS: Int?
    private var cadenceLimited = false
    private var unsupportedCadenceTicks = 0
    private var requestedGenerationDisplayFPS: Int? {
        let fps = decodedFPS ?? settings.frameGeneration.requestedFPS
        return settings.frameGeneration.enabled && unavailableSource == nil && (fps == 30 || fps == 60) && displayClock.maximumFPS >= fps * 2 ? fps * 2 : nil
    }
    private var activeGenerationDisplayFPS: Int? {
        cadenceLimited ? nil : requestedGenerationDisplayFPS
    }
    var preferredDisplayFPS: Int? { lock.withLock { requestedGenerationDisplayFPS } }
    var preferredViewportFrameRateRange: CAFrameRateRange {
        lock.withLock {
            if let generationFPS = requestedGenerationDisplayFPS {
                let hz = Float(generationFPS)
                return CAFrameRateRange(minimum: hz, maximum: hz, preferred: hz)
            }
            let maxFPS = max(30, displayClock.maximumFPS > 0 ? displayClock.maximumFPS : 60)
            let sourceFPS = decodedFPS ?? settings.frameGeneration.requestedFPS
            let target = min(maxFPS, max(30, sourceFPS > 0 ? sourceFPS : 60))
            // 60 FPS 源关闭帧生成时下限锁在 60 Hz，避免 ProMotion 跌回 30 Hz 或双缓冲错拍对半掉帧。
            let minimum = Float(target)
            let maximum = Float(max(target, min(120, maxFPS)))
            return CAFrameRateRange(minimum: minimum, maximum: maximum, preferred: minimum)
        }
    }
    func updateDisplayClock(_ clock: PSFrameDisplayClock) {
        lock.withLock {
            let previousActive = activeGenerationDisplayFPS
            displayClock = clock
            // ProMotion 切频过渡允许数帧缓冲；低电量或温控持续限频时自动回退最新原帧直通，恢复后重新激活。
            if let target = requestedGenerationDisplayFPS, clock.interval > 0 {
                if clock.supportsCadence(target) {
                    unsupportedCadenceTicks = 0
                    cadenceLimited = false
                } else {
                    unsupportedCadenceTicks += 1
                    if unsupportedCadenceTicks >= 12 { cadenceLimited = true }
                }
            } else {
                unsupportedCadenceTicks = 0
                cadenceLimited = false
            }
            if previousActive != activeGenerationDisplayFPS {
                candidate = interpolator?.latest ?? candidate
                advanceRenderEpoch()
                if cadenceLimited {
                    statistics.update { $0.generationLastSkip = PSFrameInterpolator.Skip.displayRate.rawValue }
                }
                needsLayerConfiguration = true
                needsRedraw = true
            }
        }
    }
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
#if os(iOS)
        layer.maximumDrawableCount = 3
#else
        layer.maximumDrawableCount = 2
#endif
        layer.allowsNextDrawableTimeout = true; layer.presentsWithTransaction = false
        lock.withLock {
            self.layer = layer; stopped = false; needsLayerConfiguration = true
            needsRedraw = true; advanceRenderEpoch()
        }
        requestDraw()
    }
    @MainActor func configure(_ settings: Settings) {
        let changed = lock.withLock {
            guard self.settings != settings else { return false }
            let old = self.settings
            if old.displayP3 != settings.displayP3 || old.usesEDR != settings.usesEDR {
                needsLayerConfiguration = true
            }
#if os(iOS)
            let oldActiveFPS = activeGenerationDisplayFPS
            let fgStructural = old.frameGeneration.enabled != settings.frameGeneration.enabled
                || (settings.frameGeneration.enabled && old.frameGeneration.pacing != settings.frameGeneration.pacing)
            self.settings = settings
            if fgStructural {
                candidate = interpolator?.latest ?? candidate
                cadenceLimited = false; unsupportedCadenceTicks = 0
                advanceRenderEpoch()
            } else if old.frameGeneration != settings.frameGeneration {
                interpolator?.updateOptions(settings.frameGeneration)
                statistics.update {
                    $0.generationPreference = settings.frameGeneration.enabled ? settings.frameGeneration.resolution.rawValue : nil
                }
            }
            if oldActiveFPS != activeGenerationDisplayFPS || old.frameGeneration.enabled != settings.frameGeneration.enabled {
                needsLayerConfiguration = true
            }
#else
            self.settings = settings
#endif
            needsRedraw = true
            return true
        }
        if changed { requestDraw() }
    }
    @MainActor private func configureLayer() {
        let (layer, settings, maxDrawables) = lock.withLock { () -> (CAMetalLayer?, Settings, Int) in
            needsLayerConfiguration = false
#if os(iOS)
            // iOS 全屏实时呈现始终保持三缓冲，防止关闭帧生成后双缓冲跨 VSync 边界锁死半帧率。
            let count = 3
#else
            let count = 2
#endif
            return (self.layer, self.settings, count)
        }
        if let layer {
#if os(iOS)
            layer.maximumDrawableCount = maxDrawables
#endif
            layer.colorspace = CGColorSpace(name: settings.displayP3 ? CGColorSpace.extendedLinearDisplayP3 : CGColorSpace.extendedLinearSRGB)
            layer.wantsExtendedDynamicRangeContent = settings.usesEDR
        }
        lock.withLock { drawing = false }
        requestDraw()
    }
    func enqueue(_ frame: PSDecodedVideoFrame) {
        lock.withLock {
            guard !stopped, acceptsFrames, frame.generation >= generation else { return }
            if frame.generation != generation {
                generation = frame.generation; candidate = nil; retainedFrame = nil; newestSequence = 0
                advanceRenderEpoch()
            }
            guard frame.sequence >= newestSequence else { return }
            newestSequence = frame.sequence
#if os(iOS)
            let frameFPS = frame.duration > 0 ? Int((1.0 / frame.duration).rounded()) : 0
            if frameFPS == 30 || frameFPS == 60 { decodedFPS = frameFPS }
            if enqueueForInterpolation(frame) { return }
#endif
            if candidate != nil { statistics.update { $0.candidateReplaced += 1 } }
            candidate = frame
            needsRedraw = true
        }
        requestDraw()
    }
#if os(iOS)
    // 调用者持有渲染锁。CPU/GPU 故障仅撤销当前源的生成管线，保留最近原帧。
    private func enqueueForInterpolation(_ frame: PSDecodedVideoFrame) -> Bool {
        guard settings.frameGeneration.enabled, layer != nil else { return false }
        let source = PSFrameInterpolator.Source(frame)
        let priorFPS = activeGenerationDisplayFPS
        if let unavailableSource, unavailableSource != source { self.unavailableSource = nil }
        decodedFPS = source.fps
        if priorFPS != activeGenerationDisplayFPS { needsLayerConfiguration = true }
        if let interpolator, interpolator.source != source { advanceRenderEpoch() }
        guard unavailableSource == nil else { return false }
        guard activeGenerationDisplayFPS != nil else {
            statistics.update { $0.generationLastSkip = PSFrameInterpolator.Skip.displayRate.rawValue }
            return false
        }
        let engine = interpolator ?? PSFrameInterpolator(source: source, options: settings.frameGeneration,
                                                         device: device, statistics: statistics)
        interpolator = engine
        candidate = nil
        let sequence = frame.sequence
        engine.enqueue(frame, settings: settings, now: CACurrentMediaTime(), clock: displayClock) { [weak self, weak engine] result in
            guard let self, let engine else { return }
            self.lock.withLock {
                guard self.interpolator === engine else { return }
                engine.completed(sequence: sequence, result: result, now: CACurrentMediaTime(), metalFX: self.settings.preset == .metalFX)
                if engine.unavailable { self.fallBackToOriginal(engine) }
            }
            self.requestDraw()
        }
        return true
    }

    private func fallBackToOriginal(_ engine: PSFrameInterpolator) {
        candidate = engine.latest
        advanceRenderEpoch()
        unavailableSource = engine.source
        needsLayerConfiguration = true; needsRedraw = true
        statistics.update { $0.generationLastSkip = PSFrameInterpolator.Skip.failure.rawValue }
    }
#endif
    func reset(generation: UInt64) {
        lock.withLock {
            self.generation = generation; candidate = nil; retainedFrame = nil; newestSequence = 0; needsRedraw = true
#if os(iOS)
            decodedFPS = nil; cadenceLimited = false; unsupportedCadenceTicks = 0
#endif
            advanceRenderEpoch()
        }
        queue.async { [weak self] in
            guard let self else { return }
            self.clearProcessing()
            CVMetalTextureCacheFlush(self.cache, 0)
        }
        requestDraw()
    }
    func setAcceptsFrames(_ enabled: Bool) {
        lock.withLock {
            acceptsFrames = enabled
#if os(iOS)
            if !enabled, interpolator != nil {
                candidate = nil; retainedFrame = nil; needsRedraw = true
                advanceRenderEpoch()
            }
#endif
        }
    }
    private func advanceRenderEpoch() {
        renderEpoch &+= 1
        statistics.beginRenderEpoch(renderEpoch)
#if os(iOS)
        interpolator = nil; unavailableSource = nil
        statistics.update {
            $0.generationLastSkip = nil
            $0.generationMode = nil
            $0.generationPreference = settings.frameGeneration.enabled ? settings.frameGeneration.resolution.rawValue : nil
            $0.generationWorkWidth = nil; $0.generationWorkHeight = nil; $0.generatedMetalFXReduced = false
        }
#endif
    }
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
        lock.withLock {
            layer = nil; candidate = nil; retainedFrame = nil; stopped = true
#if os(iOS)
            decodedFPS = nil; cadenceLimited = false; unsupportedCadenceTicks = 0
#endif
            advanceRenderEpoch()
        }
        queue.async { [weak self] in self?.clearProcessing() }
    }
    func requestDraw(force: Bool = false) {
        let request = lock.withLock { () -> DrawRequest? in
            if force { needsRedraw = true }
            guard !drawing, !stopped, failedRenderEpoch != renderEpoch, let layer else { return nil }
#if os(iOS)
            if let interpolator, interpolator.pending {
                guard needsLayerConfiguration || interpolator.isDue(now: CACurrentMediaTime()) else { return nil }
                drawing = true
                return needsLayerConfiguration ? .configureLayer : .draw(layer, epoch: renderEpoch)
            }
#endif
            let now = psrc_media_clock_ns()
            let expired = retainedFrame.map { frame in
                Double(now - min(now, frame.firstReceiveNs)) / 1_000_000_000 > 1
            } ?? false
            // 缩放期间 drawable 可能被系统替换，首个显示反馈到达前按源节拍重绘保留帧。
            let awaitingPresentation = retainedFrame.map { frame in
                lastPresentedGeneration != generation && now - min(now, lastSubmitNs) >= UInt64(max(1.0 / 120, frame.duration) * 1_000_000_000)
            } ?? false
            guard needsRedraw || candidate != nil || expired || awaitingPresentation else { return nil }
            drawing = true
            return needsLayerConfiguration ? .configureLayer : .draw(layer, epoch: renderEpoch)
        }
        switch request {
        case .configureLayer: Task { @MainActor [weak self] in self?.configureLayer() }
        case .draw:
            queue.async { [weak self] in
                if case .draw(let layer, let epoch) = request { self?.draw(layer, epoch: epoch) }
            }
        case nil: break
        }
    }
    private func draw(_ layer: CAMetalLayer, epoch renderEpoch: UInt64) {
        var committed = false
        var retryDraw = false
        defer {
            if !committed {
                let shouldRetry = lock.withLock { drawing = false; return retryDraw || self.renderEpoch != renderEpoch }
                if shouldRetry { requestDraw() }
            }
        }
        guard layer.drawableSize.width > 0, layer.drawableSize.height > 0 else { return }
        let waitStart = psrc_media_clock_ns()
        guard let drawable = layer.nextDrawable() else { statistics.update { $0.drawableUnavailable += 1 }; return }
        let drawableReady = psrc_media_clock_ns()
        guard let command = commands.makeCommandBuffer() else { return }
        // 等待缓冲期间仍接收新帧；获得缓冲后才选帧，同时校验当前表面与代次。
#if os(iOS)
        var scheduled: PSFrameInterpolator.Ticket?
#endif
        let selection = lock.withLock { () -> (PSDecodedVideoFrame?, Settings, UInt64, Bool)? in
            guard !stopped, self.renderEpoch == renderEpoch, self.layer === layer else { return nil }
#if os(iOS)
            if let interpolator, interpolator.pending {
                guard let ticket = interpolator.take(now: CACurrentMediaTime(), clock: displayClock, settings: settings) else { return nil }
                scheduled = ticket
                needsRedraw = false
                return (ticket.frame, settings, generation, false)
            }
#endif
            let steadyCandidate = candidate != nil && lastPresentedGeneration == generation
            needsRedraw = false
            return (candidate ?? retainedFrame, settings, generation, steadyCandidate)
        }
        guard let (possibleFrame, settings, generation, steadyCandidate) = selection else { return }
        let now = psrc_media_clock_ns()
        var linearInput: (any MTLTexture)?
        var permitsScaler = true
        var timed = false
#if os(iOS)
        linearInput = scheduled?.texture?.texture
        permitsScaler = scheduled?.useMetalFX ?? true
        timed = scheduled != nil
#endif
        let frame = possibleFrame.flatMap { frame -> PSDecodedVideoFrame? in
            // 冷启动允许首个有效帧经过解码器预热，稳定播放约束最新候选延迟。
            let budget: UInt64 = steadyCandidate ? 100_000_000 : 1_000_000_000
            if !timed && now - min(now, frame.firstReceiveNs) > budget { statistics.update { $0.staleFrames += 1 }; return nil }
            return frame
        }
        do {
            let encoded = try encodeFrame(frame, linearInput: linearInput, settings: settings, permitsScaler: permitsScaler,
                                          command: command, output: drawable.texture)
            let accepted = lock.withLock { () -> Bool in
                guard !stopped, generation == self.generation, renderEpoch == self.renderEpoch else { return false }
#if os(iOS)
                if var ticket = scheduled, let interpolator {
                    let clockNow = CACurrentMediaTime()
                    if ticket.texture != nil && clockNow >= ticket.request {
                        statistics.update { $0.generationExpired += 1; $0.generationLastSkip = PSFrameInterpolator.Skip.deadline.rawValue }
                        retryDraw = true
                        return false
                    }
                    let target = ticket.texture == nil
                        ? max(ticket.target, interpolator.scheduler.earliestSlot(now: clockNow, clock: displayClock))
                        : ticket.target
                    ticket.target = target
                    ticket.request = target - interpolator.scheduler.advance
                    scheduled = ticket
                    interpolator.scheduler.submitted(target: target, originalSequence: ticket.texture == nil ? ticket.frame.sequence : nil)
                }
#endif
                if candidate?.sequence == possibleFrame?.sequence { candidate = nil }
                // 编码期间的尺寸变化或新候选在下次提交消费。
                needsRedraw = needsRedraw || candidate != nil
                if linearInput == nil { retainedFrame = frame }
                lastSubmitNs = now
                return true
            }
            guard accepted else { return }
            statistics.update { $0.inFlight = 1 }
            let isGenerated = linearInput != nil
            let original = isGenerated ? nil : frame
            let submission = original.flatMap { frame in
                statistics.submitted(frame, at: now, passes: encoded.passes, epoch: renderEpoch,
                                     width: drawable.texture.width, height: drawable.texture.height, metalFX: encoded.usedScaler,
                                     drawableWaitNs: drawableReady - waitStart)
            }
            let lease = encoded
#if os(iOS)
            let ticket = scheduled
#endif
            command.addCompletedHandler { [weak self, lease] command in
                withExtendedLifetime(lease) {}
                guard let self else { return }
                if command.status == .completed, let frame = original, let submission {
                    self.statistics.gpuCompleted(start: command.gpuStartTime, end: command.gpuEndTime,
                                                 epoch: renderEpoch, frame: frame, submission: submission)
                }
#if os(iOS)
                withExtendedLifetime(ticket) {}
                if ticket != nil, command.status == .completed, command.gpuStartTime > 0, command.gpuEndTime > command.gpuStartTime {
                    self.lock.withLock {
                        if self.renderEpoch == renderEpoch {
                            self.interpolator?.rendered(ms: (command.gpuEndTime - command.gpuStartTime) * 1000)
                        }
                    }
                }
#endif
                self.statistics.update { $0.inFlight = 0 }
                if command.status == .error { self.renderFailed(command.error ?? PSMediaError.metalUnavailable, generation: generation, epoch: renderEpoch, generated: isGenerated) }
#if targetEnvironment(simulator)
                if command.status == .completed {
                    if let frame = original { self.recordPresentation(frame, generation: generation, renderEpoch: renderEpoch, submittedNs: now) }
                    else if ticket?.texture != nil { self.statistics.generatedPresented(epoch: renderEpoch) }
                }
#endif
                self.lock.withLock { self.drawing = false }
                self.requestDraw()
            }
#if !targetEnvironment(simulator)
            if frame != nil {
                drawable.addPresentedHandler { [weak self, lease] feedback in
                    withExtendedLifetime(lease) {}
                    guard let self else { return }
#if os(iOS)
                    let actual = feedback.presentedTime
                    guard actual > 0 else { return }
                    if let ticket {
                        self.lock.withLock {
                            if self.renderEpoch == renderEpoch { self.interpolator?.scheduler.presented(target: ticket.target, actual: actual) }
                        }
                    }
                    if ticket?.texture != nil { self.statistics.generatedPresented(epoch: renderEpoch); return }
                    // CA 与 Rust 各自单调，只映射回调至实际呈现的时间差。
                    let callback = psrc_media_clock_ns()
                    let lag = UInt64(min(5, max(0, CACurrentMediaTime() - actual)) * 1_000_000_000)
                    let presentedNs = callback - min(callback, lag)
#else
                    let presentedNs = psrc_media_clock_ns()
#endif
                    if let frame = original {
                        self.recordPresentation(frame, generation: generation, renderEpoch: renderEpoch, submittedNs: now, at: presentedNs)
                    }
                }
            }
#endif
#if os(iOS)
            if let ticket { command.present(drawable, atTime: ticket.request) }
            else { command.present(drawable) }
#else
            command.present(drawable)
#endif
            committed = true
            command.commit()
        } catch { renderFailed(error, generation: generation, epoch: renderEpoch, generated: linearInput != nil) }
    }

    private func renderFailed(_ error: Error, generation: UInt64, epoch: UInt64, generated: Bool) {
#if os(iOS)
        if generated {
            lock.withLock {
                guard renderEpoch == epoch, let interpolator else { return }
                statistics.update { $0.generationFailures += 1 }
                fallBackToOriginal(interpolator)
            }
            return
        }
#endif
        reportFailure(error, generation: generation, renderEpoch: epoch)
    }
    private func recordPresentation(_ frame: PSDecodedVideoFrame, generation: UInt64, renderEpoch: UInt64, submittedNs: UInt64, at presentedNs: UInt64 = psrc_media_clock_ns()) {
        let result = lock.withLock { () -> (unique: Bool, first: Bool) in
            guard generation == self.generation, renderEpoch == self.renderEpoch, !stopped,
                  lastPresentedSequence != frame.sequence || lastPresentedGeneration != generation else { return (false, false) }
            let first = lastPresentedGeneration != generation
            lastPresentedSequence = frame.sequence; lastPresentedGeneration = generation
            return (true, first)
        }
        guard result.unique else { return }
        statistics.presented(frame, submittedNs: submittedNs, at: presentedNs, epoch: renderEpoch)
        if result.first { presented(generation) }
    }
    struct EncodedFrame: @unchecked Sendable {
        fileprivate let resources: Resources?
        fileprivate let processingTextures: [any MTLTexture]
        let passes: UInt64
        let usedScaler: Bool
    }

    func encodeFrame(_ frame: PSDecodedVideoFrame?, linearInput: (any MTLTexture)?, settings: Settings,
                     permitsScaler: Bool, command: any MTLCommandBuffer, output: any MTLTexture) throws -> EncodedFrame {
        var resource: Resources?
        var processingTextures: [any MTLTexture] = []
        var passes: UInt64 = 1
        var usedScaler = false
        if let frame {
            if linearInput == nil { resource = try importFrame(frame) }
            var uniforms = PSVideoColor.uniforms(frame: frame, displayP3: settings.displayP3, headroom: settings.toneMapping == .sdr ? 1 : settings.headroom, sharpening: settings.sharpening, quality: settings.preset == .highQuality, deband: settings.deband)
            if settings.deband != .off, let resource {
                try encodeDeband(command, resources: resource, uniforms: uniforms)
                passes += 1
            }
            let source = linearInput.map { SIMD2($0.width, $0.height) } ?? SIMD2(CVPixelBufferGetWidth(frame.pixelBuffer), CVPixelBufferGetHeight(frame.pixelBuffer))
            func encodeInput(to output: any MTLTexture, uniforms: PSVideoUniforms, sampler: any MTLSamplerState) throws {
                if let linearInput { try encodeTexture(command, output: output, input: linearInput, uniforms: uniforms) }
                else if let resource { try encodeVideo(command, output: output, resources: resource, uniforms: uniforms, sampler: sampler) }
            }
            let target = SIMD2(output.width, output.height)
            let layout = PSVideoRenderLayout(source: source, drawable: target, mode: settings.aspect)
#if canImport(MetalFX)
            if permitsScaler, settings.preset == .metalFX, layout.upscales, MTLFXSpatialScalerDescriptor.supportsDevice(device),
               let scaled = try scaling(source: layout.inputPixels, target: layout.outputPixels, hdr: uniforms.processing.x > 0) {
                // 超分输入保留平滑后的颜色；锐化与抖动只在最终显示分辨率执行。
                var inputUniforms = uniforms
                inputUniforms.geometry = layout.cropGeometry
                inputUniforms.processing.z = 0; inputUniforms.deband.z = 0
                try encodeInput(to: scaled.input, uniforms: inputUniforms, sampler: linearSampler)
                scaled.scaler.colorTexture = scaled.input; scaled.scaler.outputTexture = scaled.output
                scaled.scaler.inputContentWidth = layout.inputPixels.x; scaled.scaler.inputContentHeight = layout.inputPixels.y
                scaled.scaler.encode(commandBuffer: command)
                uniforms.geometry = layout.placementGeometry
                try encodeTexture(command, output: output, input: scaled.output, uniforms: uniforms)
                processingTextures += [scaled.input, scaled.output]
                passes += 2
                usedScaler = true
            }
#endif
            if !usedScaler {
                uniforms.geometry = layout.geometry
                try encodeInput(to: output, uniforms: uniforms, sampler: settings.preset == .fast ? nearestSampler : linearSampler)
            }
        } else {
            let descriptor = renderPass(output)
            guard let encoder = command.makeRenderCommandEncoder(descriptor: descriptor) else { throw PSMediaError.metalUnavailable }
            encoder.endEncoding()
        }
        return EncodedFrame(resources: resource, processingTextures: processingTextures, passes: passes, usedScaler: usedScaler)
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
        scalers.removeAll()
#endif
    }
    private func encodeDeband(_ command: any MTLCommandBuffer, resources: Resources, uniforms: PSVideoUniforms) throws {
        let target = try PSVideoDebandPlanes.encode(device: device, pipeline: debandPipeline, command: command,
                                                    luma: resources.luma, chroma: resources.chroma,
                                                    uniforms: uniforms, cached: &debanding)
        resources.luma = target.luma; resources.chroma = target.chroma
        resources.processingTextures += [target.luma, target.chroma]
    }
#if canImport(MetalFX)
    private func scaling(source: SIMD2<Int>, target: SIMD2<Int>, hdr: Bool) throws -> Scaling? {
        if let match = scalers.first(where: { $0.source == source && $0.target == target && $0.hdr == hdr }) { return match }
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
        if scalers.count == 2 { scalers.removeFirst() }
        scalers.append(result)
        scalerCreations += 1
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
}
