@preconcurrency import AppKit
import CoreVideo
@preconcurrency import QuartzCore

/// Tauri 提供窗口，视图负责 drawable 尺寸、屏幕 EDR 与显示节拍。
@MainActor
final class PSAppleViewport: NSView {
    private final class LinkOwner: @unchecked Sendable {
        let renderer: PSMetalRenderer
        @MainActor weak var view: PSAppleViewport?
        private let lock = NSLock()
        private var pending = false
        @MainActor init(renderer: PSMetalRenderer, view: PSAppleViewport) { self.renderer = renderer; self.view = view }
        func tick() {
            renderer.displayTick()
            let refresh = lock.withLock { if pending { return false }; pending = true; return true }
            if refresh {
                DispatchQueue.main.async { [weak self] in
                    guard let self else { return }
                    self.lock.withLock { self.pending = false }
                    self.view?.refreshHeadroom()
                }
            }
        }
    }
    private let renderer: PSMetalRenderer
    private var displayLink: CVDisplayLink?
    private var linkOwner: UnsafeMutableRawPointer?
    private var sourceClock: DispatchSourceTimer?
    private weak var attachedSurface: CAMetalLayer?
    private let warning: @Sendable (String) -> Void
    private var settings: PSMetalRenderer.Settings
    private var headroom: Float = -1

    init(renderer: PSMetalRenderer, settings: PSMetalRenderer.Settings, frame: NSRect, warning: @escaping @Sendable (String) -> Void) {
        self.renderer = renderer; self.settings = settings
        self.warning = warning
        super.init(frame: frame)
        autoresizingMask = [.width, .height]
        wantsLayer = true
    }
    required init?(coder: NSCoder) { fatalError("init(coder:)") }
    override var isOpaque: Bool { true }
    override var wantsUpdateLayer: Bool { true }
    override func makeBackingLayer() -> CALayer { CAMetalLayer() }
    override func updateLayer() { updateSurface() }

    func start() throws {
        guard let surface = layer as? CAMetalLayer else { throw NSError(domain: "PSRCNativeSurface", code: -1, userInfo: [NSLocalizedDescriptionKey: "原生视图缺少 Metal backing layer"]) }
        renderer.attach(surface)
        attachedSurface = surface
        updateSurface()
        var link: CVDisplayLink?
        let created = CVDisplayLinkCreateWithActiveCGDisplays(&link)
        guard created == kCVReturnSuccess, let link else { startSourceClock(reason: created); return }
        let owner = Unmanaged.passRetained(LinkOwner(renderer: renderer, view: self)).toOpaque()
        linkOwner = owner; displayLink = link
        let callback = CVDisplayLinkSetOutputCallback(link, { _, _, _, _, _, context in
            if let context { Unmanaged<LinkOwner>.fromOpaque(context).takeUnretainedValue().tick() }
            return kCVReturnSuccess
        }, owner)
        let started = callback == kCVReturnSuccess ? CVDisplayLinkStart(link) : callback
        guard started == kCVReturnSuccess else {
            CVDisplayLinkStop(link); displayLink = nil
            Unmanaged<LinkOwner>.fromOpaque(owner).release(); linkOwner = nil
            startSourceClock(reason: started)
            return
        }
        renderer.setCadenceSource("CVDisplayLink")
    }
    private func startSourceClock(reason: CVReturn) {
        let owner = LinkOwner(renderer: renderer, view: self)
        let clock = DispatchSource.makeTimerSource(queue: DispatchQueue(label: "com.xuasir.psrc.video.cadence", qos: .userInteractive))
        clock.schedule(deadline: .now(), repeating: .milliseconds(16), leeway: .milliseconds(1))
        clock.setEventHandler { @Sendable in owner.tick() }
        sourceClock = clock
        renderer.setCadenceSource("sourceTimer")
        warning("display_cadence: sourceTimer, CVDisplayLink \(reason)")
        clock.resume()
    }
    func configure(_ settings: PSMetalRenderer.Settings) { self.settings = settings; updateSurface() }
    override func layout() { super.layout(); updateSurface() }
    override func viewDidChangeBackingProperties() { super.viewDidChangeBackingProperties(); updateSurface() }
    override func viewDidMoveToWindow() { super.viewDidMoveToWindow(); updateSurface() }
    private func refreshHeadroom() {
        let current = Float(window?.screen?.maximumExtendedDynamicRangeColorComponentValue ?? 1)
        if abs(current - headroom) > 0.01 { updateSurface() }
    }

    private func updateSurface() {
        guard let surface = layer as? CAMetalLayer else { return }
        if attachedSurface !== surface {
            renderer.attach(surface)
            attachedSurface = surface
            warning("display_surface: Metal backing layer rebound")
        }
        let scale = window?.backingScaleFactor ?? 1
        surface.contentsScale = scale
        surface.drawableSize = CGSize(width: bounds.width * scale, height: bounds.height * scale)
        var renderSettings = settings
        renderSettings.headroom = Float(window?.screen?.maximumExtendedDynamicRangeColorComponentValue ?? 1)
        headroom = renderSettings.headroom
        renderer.configure(renderSettings)
        if let link = displayLink, let screen = window?.screen,
           let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber {
            CVDisplayLinkSetCurrentCGDisplay(link, number.uint32Value)
        }
        renderer.requestDraw(force: true)
    }
    func stop() {
        sourceClock?.cancel(); sourceClock = nil
        if let displayLink { CVDisplayLinkStop(displayLink) }
        displayLink = nil
        if let linkOwner { Unmanaged<LinkOwner>.fromOpaque(linkOwner).release() }
        linkOwner = nil
        renderer.detach()
        attachedSurface = nil
    }
}
