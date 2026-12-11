import SwiftUI
import UIKit
import QuartzCore

struct PSMetalViewport: UIViewRepresentable {
    let renderer: PSMetalRenderer
    let headroomChanged: (Float) -> Void
    func makeUIView(context: Context) -> PSMetalView { PSMetalView(renderer: renderer, headroomChanged: headroomChanged) }
    func updateUIView(_ view: PSMetalView, context: Context) { view.update(renderer: renderer, headroomChanged: headroomChanged) }
    static func dismantleUIView(_ view: PSMetalView, coordinator: ()) { view.stop() }
}

@MainActor
final class PSMetalView: UIView {
    override class var layerClass: AnyClass { CAMetalLayer.self }
    private var renderer: PSMetalRenderer
    private var displayLink: CADisplayLink?
    private var preferredFrameRateRange: CAFrameRateRange?
    private var headroomChanged: (Float) -> Void
    private var lastHeadroom: Float = 0

    init(renderer: PSMetalRenderer, headroomChanged: @escaping (Float) -> Void) {
        self.renderer = renderer; self.headroomChanged = headroomChanged
        super.init(frame: .zero)
        isOpaque = true; backgroundColor = .black
        accessibilityIdentifier = "stream-metal-viewport"
    }
    required init?(coder: NSCoder) { fatalError("init(coder:)") }
    func update(renderer: PSMetalRenderer, headroomChanged: @escaping (Float) -> Void) {
        self.headroomChanged = headroomChanged
        if self.renderer !== renderer { self.renderer.detach(); self.renderer = renderer; attach() }
    }
    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil { stop() } else { attach() }
    }
    private func attach() {
        guard window != nil, let layer = layer as? CAMetalLayer else { return }
        renderer.attach(layer)
        renderer.setCadenceSource("CADisplayLink")
        layoutSurface()
        if displayLink == nil {
            let link = CADisplayLink(target: self, selector: #selector(refresh))
            preferredFrameRateRange = nil
            updateClock(link)
            link.add(to: .main, forMode: .common)
            displayLink = link
        }
    }
    override func layoutSubviews() { super.layoutSubviews(); layoutSurface() }
    private func layoutSurface() {
        guard let layer = layer as? CAMetalLayer else { return }
        let scale = window?.screen.scale ?? traitCollection.displayScale
        layer.contentsScale = scale
        layer.drawableSize = CGSize(width: bounds.width * scale, height: bounds.height * scale)
        renderer.requestDraw(force: true)
        refreshHeadroom()
    }
    @objc private func refresh(_ link: CADisplayLink) {
        updateClock(link)
        refreshHeadroom()
        renderer.displayTick()
    }
    private func updateClock(_ link: CADisplayLink) {
        guard let screen = window?.screen else { return }
        let duration = link.timestamp > 0 && link.targetTimestamp > link.timestamp ? link.targetTimestamp - link.timestamp : 0
        renderer.updateDisplayClock(.init(targetTimestamp: link.targetTimestamp, interval: duration,
                                          maximumFPS: screen.maximumFramesPerSecond))
        let range = renderer.preferredViewportFrameRateRange
        if preferredFrameRateRange != range {
            preferredFrameRateRange = range
            link.preferredFrameRateRange = range
        }
    }
    private func refreshHeadroom() {
        let value = Float(window?.screen.currentEDRHeadroom ?? 1)
        if abs(value - lastHeadroom) > 0.01 { lastHeadroom = value; headroomChanged(value) }
    }
    func stop() { displayLink?.invalidate(); displayLink = nil; renderer.setCadenceSource("none"); renderer.detach() }
}

