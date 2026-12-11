import Foundation
import SwiftUI
import UIKit
import XCTest
@testable import PSRC

final class UIDesignContractTests: XCTestCase {
    @MainActor
    func testStreamingControlCenterAndLoadingRenderAtAdaptiveSizes() async throws {
        let suite = "PSRC.StreamingRender.\(UUID())", defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = PSRCSettingsStore(defaults: defaults), controllers = PSRCControllerStore(defaults: defaults)
        let stream = PSRCStreamStore(bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0))
        let actions = PSStreamingControlCenterLayout.rows(allowsController: true, maximumColumns: 6)
        XCTAssertEqual(actions.map(\.count), [6, 5, 3])
        XCTAssertEqual(actions.last, [.exit, .sleep, .resume])
        XCTAssertEqual(Set(PSStreamingControlCenterLayout.rows(allowsController: true, maximumColumns: 2).flatMap { $0 }), Set(actions.flatMap { $0 }))
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let cases: [(String, CGSize, DynamicTypeSize)] = [
            ("portrait", .init(width: 393, height: 852), .large),
            ("landscape", .init(width: 852, height: 393), .large),
            ("ipad", .init(width: 1194, height: 834), .large),
            ("accessibility", .init(width: 320, height: 568), .accessibility3),
            ("loading", .init(width: 393, height: 852), .large),
            ("loading-landscape", .init(width: 852, height: 393), .large),
            ("picture", .init(width: 852, height: 393), .large),
            ("diagnostics", .init(width: 393, height: 852), .large),
            ("metrics", .init(width: 320, height: 568), .large),
            ("layouts", .init(width: 393, height: 852), .large),
            ("logs", .init(width: 852, height: 393), .large),
            ("pin", .init(width: 393, height: 852), .large),
            ("keyboard", .init(width: 852, height: 393), .large)
        ]
        for (name, size, typeSize) in cases {
            stream.keyboardText = nil
            stream.state = name.hasPrefix("loading") ? .connecting(hostName: "PlayStation 5") : .streaming(hostName: "PlayStation 5")
            stream.controlsSurface = .controlCenter
            switch name {
            case "picture": stream.controlsSurface = .picture
            case "diagnostics", "metrics":
                let host = PSConsoleHost.candidate(name: "Fixture", address: "127.0.0.1", model: .ps5)
                var audio = settings.activeProfile.audioNetwork
                audio.showStatsOverlayByDefault = name == "metrics"
                settings.updateAudioNetwork(audio)
                await stream.startSession(for: host, videoConfig: .defaults(for: .ps5), audioConfig: audio, preferredTouchMode: .hidden)
                stream.controlsSurface = name == "metrics" ? .hidden : .diagnostics
            case "layouts": stream.controlsSurface = .touchLayouts
            case "logs": stream.controlsSurface = .logs
            case "pin": stream.state = .loginPinRequired(hostName: "PlayStation 5")
            case "keyboard": stream.keyboardText = "PlayStation"
            default: break
            }
            let root = StreamingSessionView(streamStore: stream, settingsStore: settings, controllerStore: controllers)
                .dynamicTypeSize(typeSize).environment(\.colorScheme, .dark)
            let controller = UIHostingController(rootView: root)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size); window.overrideUserInterfaceStyle = .dark
            window.rootViewController = controller; window.makeKeyAndVisible()
            controller.view.frame = window.bounds; controller.view.setNeedsLayout(); controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(140))
            var rendered = false
            let image = UIGraphicsImageRenderer(size: size).image { _ in
                rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true)
            }
            XCTAssertTrue(rendered)
            let attachment = XCTAttachment(image: image); attachment.name = "streaming-\(name)"; attachment.lifetime = .keepAlways; add(attachment)
            if name == "accessibility" {
                func scrollViews(_ view: UIView) -> [UIScrollView] {
                    (view as? UIScrollView).map { [$0] } ?? view.subviews.flatMap { scrollViews($0) }
                }
                let scroll = try XCTUnwrap(scrollViews(controller.view).first { $0.contentSize.height > $0.bounds.height + 1 })
                let bottom = scroll.contentSize.height - scroll.bounds.height + scroll.adjustedContentInset.bottom
                scroll.setContentOffset(.init(x: 0, y: bottom), animated: false)
                controller.view.layoutIfNeeded()
                XCTAssertEqual(scroll.contentOffset.y, bottom, accuracy: 1)
                let bottomImage = UIGraphicsImageRenderer(size: size).image { _ in
                    controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true)
                }
                let bottomAttachment = XCTAttachment(image: bottomImage)
                bottomAttachment.name = "streaming-accessibility-bottom"; bottomAttachment.lifetime = .keepAlways; add(bottomAttachment)
            }
            window.isHidden = true
        }
    }

    @MainActor
    func testVideoDebandSettingsAndPicturePanelRender() async throws {
        let suite = "PSRC.DebandDesign.\(UUID())", defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite); PSLocalizationRuntime.shared.setLanguageCode(nil) }
        let settings = PSRCSettingsStore(defaults: defaults), controllers = PSRCControllerStore(defaults: defaults)
        let stream = PSRCStreamStore(bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0))
        stream.showsPicturePanel = true; stream.showsControlsOverlay = false; stream.deband = .light
        stream.frameGenerationEnabled = true
        var video = settings.videoConfig(for: .ps5)
        video.frameGenerationEnabled = true
        settings.updateVideoConfig(video, for: .ps5)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let cases: [(String, CGSize, UIUserInterfaceStyle, DynamicTypeSize, String)] = [
            ("compact", .init(width: 320, height: 640), .light, .accessibility3, "zh-Hans"),
            ("landscape", .init(width: 852, height: 393), .dark, .large, "zh-Hans"),
            ("ipad", .init(width: 1024, height: 768), .dark, .large, "en")
        ]
        func scrollViews(_ view: UIView) -> [UIScrollView] {
            (view as? UIScrollView).map { [$0] } ?? view.subviews.flatMap { scrollViews($0) }
        }
        for (name, size, style, typeSize, language) in cases {
            PSLocalizationRuntime.shared.setLanguageCode(language)
            for panel in [false, true] {
                let view = Group {
                    if panel {
                        PSStreamingControlsOverlay(streamStore: stream, settingsStore: settings, controllerStore: controllers)
                            .background(PSThemePalette.darkCanvas)
                    } else {
                        SettingsVideoDetailView(settingsStore: settings).psThemeCanvas()
                    }
                }
                .dynamicTypeSize(typeSize)
                .environment(\.locale, Locale(identifier: language))
                .environment(\.colorScheme, style == .dark ? .dark : .light)
                let controller = UIHostingController(rootView: view)
                let window = UIWindow(windowScene: scene)
                window.frame = CGRect(origin: .zero, size: size); window.overrideUserInterfaceStyle = style
                window.rootViewController = controller; window.makeKeyAndVisible()
                defer { window.isHidden = true }
                controller.view.frame = window.bounds; controller.view.setNeedsLayout(); controller.view.layoutIfNeeded()
                try await Task.sleep(for: .milliseconds(120))
                let scroll = try XCTUnwrap(scrollViews(controller.view).first)
                let bottom = max(-scroll.adjustedContentInset.top, scroll.contentSize.height - scroll.bounds.height + scroll.adjustedContentInset.bottom)
                scroll.setContentOffset(.init(x: 0, y: bottom), animated: false)
                controller.view.layoutIfNeeded()
                var rendered = false
                let image = UIGraphicsImageRenderer(size: size).image { _ in rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true) }
                XCTAssertTrue(rendered)
                if panel {
                    let frame = scroll.convert(scroll.bounds, to: controller.view)
                    XCTAssertTrue(controller.view.bounds.insetBy(dx: -1, dy: -1).contains(frame), "画质滚动区完整位于可见区域")
                }
                let attachment = XCTAttachment(image: image); attachment.name = "deband-\(panel ? "panel" : "settings")-\(name)"; attachment.lifetime = .keepAlways; add(attachment)
            }
        }
    }

    func testCustomVirtualLayoutsClampAndRestoreAcrossOrientations() throws {
        for size in [CGSize(width: 320, height: 640), CGSize(width: 393, height: 852), CGSize(width: 852, height: 393), CGSize(width: 1194, height: 834)] {
            let insets = UIEdgeInsets(top: 24, left: size.width > size.height ? 44 : 0, bottom: 34, right: 0)
            for preset in PSVirtualLayoutPreset.allCases {
                var layout = PSVirtualGamepadLayout(preset: preset)
                let defaults = PSVirtualGamepadGeometry.controls(size: size, insets: insets, mode: .fullGamepad, scale: 1, layout: layout)
                XCTAssertEqual(defaults.count, 17)
                layout.controls["cross"] = .init(x: -3, y: 4)
                layout.controls["touchpad"] = .init(hidden: true)
                let controls = PSVirtualGamepadGeometry.controls(size: size, insets: insets, mode: .fullGamepad, scale: 1, layout: layout)
                XCTAssertEqual(controls.count, 16)
                let safe = PSVirtualGamepadGeometry.safeBounds(size: size, insets: insets)
                for control in controls {
                    XCTAssertTrue(safe.contains(control.frame), "\(size) \(preset): \(control)")
                    XCTAssertGreaterThanOrEqual(control.frame.width, 44)
                    XCTAssertGreaterThanOrEqual(control.frame.height, 44)
                }
                let editing = PSVirtualGamepadGeometry.controls(size: size, insets: insets, mode: .fullGamepad, scale: 1, layout: layout, includesHidden: true)
                XCTAssertEqual(editing.count, 17)
                XCTAssertEqual(editing.first { $0.id == "touchpad" }?.hidden, true)
                layout.controls.removeAll()
                XCTAssertEqual(PSVirtualGamepadGeometry.controls(size: size, insets: insets, mode: .fullGamepad, scale: 1, layout: layout), defaults)
            }
        }
    }

    @MainActor
    func testDualSenseTouchSurfaceAndEditorRender() async throws {
        let suite = "PSRC.TouchRender.\(UUID())", defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = PSRCControllerStore(defaults: defaults)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let cases: [(String, CGSize, PSVirtualGamepadStyle)] = [
            ("touch-dualsense-portrait", .init(width: 393, height: 852), .dualSense),
            ("touch-dualsense-landscape", .init(width: 852, height: 393), .dualSense),
            ("touch-dualsense-ipad", .init(width: 1194, height: 834), .dualSense),
            ("touch-fusion-portrait", .init(width: 393, height: 852), .fusion),
            ("touch-fusion-landscape", .init(width: 852, height: 393), .fusion),
        ]
        for (name, size, style) in cases {
            let surface = PSVirtualGamepadSurfaceView()
            surface.frame = CGRect(origin: .zero, size: size); surface.mode = .fullGamepad; surface.controlOpacity = 1
            surface.style = style
            surface.backgroundColor = UIColor(PSThemePalette.darkCanvas)
            surface.setNeedsLayout(); surface.layoutIfNeeded()
            let image = UIGraphicsImageRenderer(size: size).image { context in surface.layer.render(in: context.cgContext) }
            let attachment = XCTAttachment(image: image); attachment.name = name; attachment.lifetime = .keepAlways; add(attachment)
        }
        let editorCases: [(CGSize, PSVirtualGamepadStyle)] = [
            (.init(width: 320, height: 640), .dualSense),
            (.init(width: 1194, height: 834), .dualSense),
            (.init(width: 393, height: 852), .fusion),
        ]
        for (size, style) in editorCases {
            store.preferences.gamepadStyle = style
            let controller = UIHostingController(rootView: PSVirtualGamepadEditor(controllerStore: store).dynamicTypeSize(.large))
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size); window.rootViewController = controller; window.makeKeyAndVisible()
            controller.view.frame = window.bounds; controller.view.setNeedsLayout(); controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(100))
            func findViewport(_ view: UIView) -> UIView? {
                if view.accessibilityIdentifier == "virtual-layout-viewport" { return view }
                return view.subviews.lazy.compactMap { findViewport($0) }.first
            }
            let viewport = try XCTUnwrap(findViewport(controller.view))
            let surface = try XCTUnwrap(viewport.subviews.compactMap { $0 as? PSVirtualGamepadSurfaceView }.first)
            XCTAssertEqual(surface.controls.count, style == .fusion ? 15 : 17)
            XCTAssertEqual(surface.controls.filter { $0.inputRegion != nil }.count, style == .fusion ? 2 : 0)
            let visible = surface.convert(surface.bounds, to: viewport)
            XCTAssertTrue(viewport.bounds.insetBy(dx: -1, dy: -1).contains(visible), "编辑画布应完整显示：\(visible) / \(viewport.bounds)")
            var rendered = false
            let image = UIGraphicsImageRenderer(size: size).image { _ in rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true) }
            XCTAssertTrue(rendered)
            let attachment = XCTAttachment(image: image); attachment.name = "touch-editor-\(Int(size.width))"; attachment.lifetime = .keepAlways; add(attachment)
            window.isHidden = true
        }
    }

    func testVirtualControlsFitPhoneAndIPadWithAccessibleHitTargets() throws {
        for size in [CGSize(width: 320, height: 640), CGSize(width: 393, height: 852), CGSize(width: 852, height: 393), CGSize(width: 1194, height: 834)] {
            for scale in [0.75, 1.0, 1.3] {
                let controls = PSVirtualGamepadGeometry.controls(size: size, insets: .zero, mode: .fullGamepad, scale: scale)
                XCTAssertEqual(controls.count, 17)
                for control in controls {
                    XCTAssertGreaterThanOrEqual(control.frame.width, 44)
                    XCTAssertGreaterThanOrEqual(control.frame.height, 44)
                    XCTAssertTrue(CGRect(origin: .zero, size: size).contains(control.frame), "\(size) \(scale): \(control)")
                }
                for (index, control) in controls.enumerated() {
                    for other in controls.dropFirst(index + 1) {
                        let intersection = control.frame.intersection(other.frame)
                        XCTAssertTrue(intersection.isNull || intersection.width < 1 || intersection.height < 1, "\(size) \(scale): \(control.kind) / \(other.kind)")
                    }
                }
            }
        }
        let dpad = CGRect(x: 0, y: 0, width: 132, height: 132)
        XCTAssertEqual(PSVirtualGamepadGeometry.directions(location: CGPoint(x: 132, y: 0), frame: dpad), [.dpadRight, .dpadUp])
        XCTAssertEqual(PSVirtualGamepadGeometry.stick(location: CGPoint(x: 66, y: 66), frame: dpad), .zero)
    }

    @MainActor
    func testFusionCirclesFollowEachFingerAndShowStickPressAtRegionCenter() throws {
        let surface = PSVirtualGamepadSurfaceView()
        surface.frame = CGRect(x: 0, y: 0, width: 852, height: 393)
        surface.mode = .fullGamepad
        surface.style = .fusion
        surface.hapticsEnabled = false
        surface.setNeedsLayout()
        surface.layoutIfNeeded()

        let centers = try [true, false].map { left in
            let region = try XCTUnwrap(surface.controls.first { $0.kind == .stick(left: left) }?.inputRegion)
            return CGPoint(x: region.midX, y: region.midY)
        }
        let starts = centers.map { CGPoint(x: $0.x, y: $0.y - 104) }
        let ends = centers.map { CGPoint(x: $0.x, y: $0.y - 50) }
        let fingers = [NSObject(), NSObject()]
        let pixel = try XCTUnwrap(CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                                            space: CGColorSpaceCreateDeviceRGB(),
                                            bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue | CGImageAlphaInfo.premultipliedLast.rawValue))
        let rgba = try XCTUnwrap(pixel.data).assumingMemoryBound(to: UInt8.self)
        func alpha(at point: CGPoint) -> UInt8 {
            pixel.clear(CGRect(x: 0, y: 0, width: 1, height: 1))
            pixel.saveGState()
            pixel.translateBy(x: -point.x, y: -point.y)
            UIGraphicsPushContext(pixel)
            surface.draw(surface.bounds)
            UIGraphicsPopContext()
            pixel.restoreGState()
            return rgba[3]
        }
        let idle = centers.map { alpha(at: $0) }
        for active in centers.indices {
            let key = ObjectIdentifier(fingers[active])
            surface.beginPointer(key, at: starts[active], timestamp: 1)
            surface.endPointer(key, timestamp: 1.05)
            for side in centers.indices {
                let finger = ObjectIdentifier(fingers[side])
                surface.beginPointer(finger, at: starts[side], timestamp: 1.15)
                surface.movePointer(finger, to: ends[side])
            }
            for side in centers.indices {
                XCTAssertGreaterThan(idle[side], 0)
                let contact = alpha(at: ends[side])
                XCTAssertGreaterThan(contact, idle[side])
                XCTAssertLessThan(contact, 255)
                XCTAssertEqual(alpha(at: starts[side]), 0)
            }
            XCTAssertGreaterThan(alpha(at: centers[active]), idle[active])
            XCTAssertEqual(alpha(at: centers[1 - active]), idle[1 - active])
            surface.endPointer(key, timestamp: 1.4)
            XCTAssertEqual(alpha(at: centers[active]), idle[active])
            XCTAssertEqual(alpha(at: ends[active]), 0)
            XCTAssertGreaterThan(alpha(at: ends[1 - active]), 0)
            surface.cancelAll()
            XCTAssertEqual(alpha(at: ends[1 - active]), 0)
        }
    }

    func testFusionGeometryKeepsButtonsReachableAndCenterFree() throws {
        let cases: [(CGSize, UIEdgeInsets)] = [
            (.init(width: 320, height: 568), .init(top: 20, left: 0, bottom: 0, right: 0)),
            (.init(width: 393, height: 852), .init(top: 59, left: 0, bottom: 34, right: 0)),
            (.init(width: 568, height: 320), .init(top: 0, left: 0, bottom: 0, right: 0)),
            (.init(width: 568, height: 300), .init(top: 22, left: 0, bottom: 34, right: 0)),
            (.init(width: 852, height: 393), .init(top: 0, left: 59, bottom: 21, right: 59)),
            (.init(width: 834, height: 1194), .init(top: 24, left: 0, bottom: 20, right: 0)),
            (.init(width: 1194, height: 834), .init(top: 24, left: 0, bottom: 20, right: 0)),
        ]
        for (size, insets) in cases {
            for scale in [0.75, 1.0, 1.3] {
                let safe = PSVirtualGamepadGeometry.safeBounds(size: size, insets: insets)
                let controls = PSVirtualGamepadGeometry.controls(size: size, insets: insets, mode: .fullGamepad, scale: scale, style: .fusion)
                let buttons = controls.filter { $0.inputRegion == nil }
                XCTAssertEqual(controls.count, 15)
                XCTAssertEqual(buttons.count, 13)
                XCTAssertFalse(buttons.contains { $0.kind == .button(.l3) || $0.kind == .button(.r3) })
                for (index, control) in controls.enumerated() {
                    XCTAssertTrue(safe.insetBy(dx: -0.01, dy: -0.01).contains(control.frame), "\(size) \(scale): \(control.id)")
                    XCTAssertGreaterThanOrEqual(control.frame.width, 44)
                    XCTAssertGreaterThanOrEqual(control.frame.height, 44)
                    if let region = control.inputRegion {
                        XCTAssertTrue(safe.contains(region))
                        XCTAssertEqual(control.frame, region)
                        XCTAssertGreaterThan(region.width, 120)
                        let insideX = control.kind == .stick(left: true) ? region.maxX - 4 : region.minX + 4
                        let point = CGPoint(x: insideX, y: region.midY)
                        XCTAssertEqual(PSVirtualGamepadGeometry.hitIndex(at: point, in: controls), index, "\(size) \(scale): \(control.id)")
                    } else {
                        let point = CGPoint(x: control.frame.midX, y: control.frame.midY)
                        XCTAssertEqual(PSVirtualGamepadGeometry.hitIndex(at: point, in: controls), index)
                    }
                }
                for (index, button) in buttons.enumerated() {
                    for other in buttons.dropFirst(index + 1) {
                        let overlap = button.frame.intersection(other.frame)
                        XCTAssertTrue(overlap.isNull || overlap.width < 1 || overlap.height < 1,
                                      "\(size) \(scale): \(button.id) / \(other.id)")
                    }
                }
                let system = buttons.filter { ["create", "options", "ps"].contains($0.id) }
                XCTAssertEqual(system.count, 3)
                XCTAssertTrue(system.allSatisfy { $0.frame.midX > safe.midX })
                let point = try XCTUnwrap(buttons.first { $0.kind == .touchpadPoint })
                let options = try XCTUnwrap(system.first { $0.kind == .button(.options) })
                XCTAssertGreaterThan(point.frame.midX, safe.midX)
                XCTAssertEqual(point.frame.midX, options.frame.midX, accuracy: 0.01)
                let clearance = point.frame.insetBy(dx: -11.5, dy: -11.5)
                XCTAssertTrue(system.allSatisfy { $0.frame.maxY < clearance.minY })
                XCTAssertFalse(buttons.contains { $0.id != point.id && $0.frame.intersects(clearance) },
                               "\(size) \(scale): 触控板触点四周应留出间距")
                let left = try XCTUnwrap(controls.first { $0.kind == .stick(left: true) })
                let region = try XCTUnwrap(left.inputRegion)
                let center = CGPoint(x: safe.midX, y: region.midY)
                XCTAssertNil(PSVirtualGamepadGeometry.hitIndex(at: center, in: controls))
                XCTAssertNil(PSVirtualGamepadGeometry.hitIndex(at: CGPoint(x: safe.minX + 22, y: safe.minY + 22), in: controls))

                let custom = PSVirtualGamepadLayout(controls: ["leftStick": .init(x: 0.4, y: 0.8)])
                let edited = PSVirtualGamepadGeometry.controls(size: size, insets: insets, mode: .fullGamepad, scale: scale,
                                                              style: .fusion, layout: custom)
                XCTAssertEqual(edited.first { $0.id == left.id }, left)
            }
        }
        let disabled = PSVirtualGamepadLayout(controls: ["leftStick": .init(hidden: true),
                                                         "l3": .init(hidden: false), "r3": .init(hidden: false)])
        let active = PSVirtualGamepadGeometry.controls(size: cases[1].0, insets: .zero, mode: .fullGamepad,
                                                       scale: 1, style: .fusion, layout: disabled)
        XCTAssertFalse(active.contains { $0.kind == .stick(left: true) })
        let editable = PSVirtualGamepadGeometry.controls(size: cases[1].0, insets: .zero, mode: .fullGamepad,
                                                         scale: 1, style: .fusion, layout: disabled, includesHidden: true)
        XCTAssertEqual(editable.first { $0.kind == .stick(left: true) }?.hidden, true)
        XCTAssertFalse(editable.contains { $0.kind == .button(.l3) || $0.kind == .button(.r3) })
        let touchpad = PSVirtualGamepadGeometry.controls(size: cases[1].0, insets: .zero, mode: .touchpadOnly, scale: 1, style: .fusion)
        XCTAssertEqual(touchpad.map(\.kind), [.touchpad])
        XCTAssertNil(touchpad.first?.inputRegion)
    }

    @MainActor
    func testBrandAndProductImagesAreBundled() throws {
        for name in ["PSRCBrand", "PS5Product", "PS5ProProduct", "PS4Product", "PS4ProProduct", "DualSenseProduct"] {
            let image = try XCTUnwrap(UIImage(named: name), "Missing image: \(name)")
            XCTAssertGreaterThan(image.size.width, 100)
            XCTAssertGreaterThan(image.size.height, 100)
        }
        XCTAssertEqual(PSLayoutPolicy.floatingTabInset, 24)
        XCTAssertEqual(PSLayoutPolicy.floatingTabMaxWidth, 460)
        XCTAssertEqual(PSLayoutPolicy.pageInset, 24)
        XCTAssertEqual(PSLayoutPolicy.sectionSpacing, 32)
        XCTAssertEqual(PSLayoutPolicy.secondarySidebarWidth, 220)
        XCTAssertEqual(PSLayoutPolicy.readableDetailMaxWidth, 760)
        XCTAssertEqual(PSControlMetrics.minimumHitTarget, 44)
    }
    /// 一次覆盖三个根页、深浅色、紧凑宽度、宽 iPad 与辅助功能字号，并保存真实 SwiftUI 渲染供验收。
    @MainActor
    func testRootPagesRenderAtRepresentativeSizes() async throws {
        let suiteName = "PSRC.DesignSmoke.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }
        defer { PSLocalizationRuntime.shared.setLanguageCode(nil) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let hosts = PSRCHostStore(bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0), accountStore: PSNAccountStore(vault: PSRCSecureVault(service: "PSRC.DesignTests.\(UUID().uuidString)")))
        let settings = PSRCSettingsStore(defaults: defaults)
        let controllers = PSRCControllerStore(defaults: defaults)
        let stream = PSRCStreamStore()
        await hosts.loadInitialIfNeeded()
        for candidate in hosts.candidates { _ = try hosts.saveCandidate(candidate) }

        let cases: [(String, AppSection, CGSize, UIUserInterfaceStyle, DynamicTypeSize, String)] = [
            ("hosts-dark", .hosts, CGSize(width: 393, height: 852), .dark, .large, "zh-Hans"),
            ("hosts-light", .hosts, CGSize(width: 393, height: 852), .light, .large, "zh-Hans"),
            ("hosts-ipad-landscape", .hosts, CGSize(width: 1024, height: 768), .dark, .large, "zh-Hans"),
            ("hosts-ipad-portrait", .hosts, CGSize(width: 834, height: 1194), .light, .large, "zh-Hans"),
            ("profile-dark", .profile, CGSize(width: 393, height: 852), .dark, .large, "zh-Hans"),
            ("profile-light", .profile, CGSize(width: 393, height: 852), .light, .large, "zh-Hans"),
            ("profile-ipad-landscape", .profile, CGSize(width: 1024, height: 768), .dark, .large, "zh-Hans"),
            ("controller-dark", .controller, CGSize(width: 393, height: 852), .dark, .large, "zh-Hans"),
            ("controller-ipad-landscape", .controller, CGSize(width: 1024, height: 768), .dark, .large, "zh-Hans"),
            ("settings-dark", .settings, CGSize(width: 393, height: 852), .dark, .large, "zh-Hans"),
            ("settings-compact-accessibility", .settings, CGSize(width: 320, height: 640), .light, .accessibility3, "zh-Hans"),
            ("settings-ipad", .settings, CGSize(width: 1024, height: 768), .dark, .large, "en"),
            ("settings-ipad-portrait", .settings, CGSize(width: 834, height: 1194), .light, .large, "zh-Hans"),
        ]
        for (name, selectedSection, size, style, typeSize, language) in cases {
            PSLocalizationRuntime.shared.setLanguageCode(language)
            var pageWidth: CGFloat?
            let root = PSNavigationShell(selectedSection: .constant(selectedSection), controllerConnected: false, hapticsEnabled: false) { section in
                Group {
                    switch section {
                    case .hosts:
                        HostListView(hostStore: hosts, settingsStore: settings, controllerStore: controllers, streamStore: stream)
                    case .profile:
                        PSNAccountView(account: hosts.accountStore, streamerMode: settings.general.streamerMode, isModal: false, pairedHostCount: hosts.registeredHosts.count, hiddenHostCount: hosts.hiddenHosts.count, onOpenConsolesManagement: {})
                    case .controller:
                        ControllerView(controllerStore: controllers)
                    case .settings:
                        SettingsRootView(settingsStore: settings, hostStore: hosts, streamStore: stream, requestedRoute: .constant(nil))
                    }
                }
                .onGeometryChange(for: CGFloat.self, of: \.size.width) { width in
                    if section == selectedSection { pageWidth = width }
                }
            }
            .environment(\.psAccountStore, hosts.accountStore)
            .environment(\.locale, Locale(identifier: language))
            .dynamicTypeSize(typeSize)
            .environment(\.colorScheme, style == .dark ? .dark : .light)
            .tint(PSThemePalette.brandAccent)
            let controller = UIHostingController(rootView: root)
            controller.overrideUserInterfaceStyle = style
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.overrideUserInterfaceStyle = style
            window.rootViewController = controller
            window.makeKeyAndVisible()
            controller.view.frame = window.bounds
            controller.view.setNeedsLayout()
            controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(180))
            let availableWidth = controller.view.bounds.inset(by: controller.view.safeAreaInsets).width
            XCTAssertEqual(try XCTUnwrap(pageWidth), availableWidth, accuracy: 1, name)
            let renderer = UIGraphicsImageRenderer(size: size)
            var rendered = false
            let image = renderer.image { _ in
                rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true)
            }
            XCTAssertTrue(rendered, "Failed to render \(name)")
            let attachment = XCTAttachment(image: image)
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
            if name == "metrics" {
                var audio = settings.activeProfile.audioNetwork
                audio.showStatsOverlayByDefault = false
                settings.updateAudioNetwork(audio)
            }
            window.isHidden = true
        }
        let subpages: [(String, AnyView, CGSize, DynamicTypeSize)] = [
            ("add-console-compact", AnyView(NavigationStack { AddHostView(hostStore: hosts, initialHostID: hosts.hosts.first?.id, onOpenHost: { _ in }) }), CGSize(width: 320, height: 640), .accessibility3),
            ("account-signed-out", AnyView(PSNAccountView(account: hosts.accountStore, streamerMode: false)), CGSize(width: 393, height: 852), .large)
        ]
        for (name, page, size, typeSize) in subpages {
            let controller = UIHostingController(rootView: page.environment(\.psAccountStore, hosts.accountStore).dynamicTypeSize(typeSize).environment(\.colorScheme, .dark))
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.rootViewController = controller
            window.makeKeyAndVisible()
            controller.view.frame = window.bounds
            controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(180))
            var rendered = false
            let image = UIGraphicsImageRenderer(size: size).image { _ in rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true) }
            XCTAssertTrue(rendered)
            let attachment = XCTAttachment(image: image)
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
            window.isHidden = true
        }
        PSLocalizationRuntime.shared.setLanguageCode(nil)
    }

    @MainActor
    func testHostDetailRendersAtFullWidth() async throws {
        let bridge = LocalPreviewPSRCBridge(simulatedLatencyMs: 0)
        let hosts = PSRCHostStore(bridge: bridge)
        let discovered = try await bridge.scanLANHosts()
        var host = try XCTUnwrap(discovered.first { $0.isRegistered && $0.powerState == .standby })
        host.psnDUID = String(repeating: "a", count: 64)
        hosts.hosts = [host]

        let suiteName = "PSRC.HostDetailSmoke.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        let settings = PSRCSettingsStore(defaults: defaults)
        let controllers = PSRCControllerStore(defaults: defaults)
        let stream = PSRCStreamStore(bridge: bridge)
        defer { defaults.removePersistentDomain(forName: suiteName) }
        PSLocalizationRuntime.shared.setLanguageCode("zh-Hans")
        defer { PSLocalizationRuntime.shared.setLanguageCode(nil) }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)

        for (name, width, typeSize) in [
            ("host-detail-narrow", 744.0, DynamicTypeSize.large),
            ("host-detail-compact-accessibility", 393.0, DynamicTypeSize.accessibility2)
        ] {
            var pageWidth: CGFloat?
            let view = PSNavigationShell(selectedSection: .constant(.hosts), controllerConnected: false, hapticsEnabled: false) { section in
                if section == .hosts {
                    NavigationStack {
                        HostDetailView(hostID: host.id, hostStore: hosts, settingsStore: settings, controllerStore: controllers, streamStore: stream, onNavigate: { _ in })
                    }
                    .onGeometryChange(for: CGFloat.self, of: \.size.width) { pageWidth = $0 }
                    .preference(key: PSRootNavigationDepthKey.self, value: [.hosts: true])
                }
            }
            .dynamicTypeSize(typeSize)
            let controller = UIHostingController(rootView: view)
            let size = CGSize(width: width, height: 852)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.rootViewController = controller
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            controller.view.frame = window.bounds
            controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(180))

            let availableWidth = controller.view.bounds.inset(by: controller.view.safeAreaInsets).width
            XCTAssertEqual(try XCTUnwrap(pageWidth), availableWidth, accuracy: 1)
            var rendered = false
            let image = UIGraphicsImageRenderer(size: size).image { _ in
                rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true)
            }
            XCTAssertTrue(rendered)
            let attachment = XCTAttachment(image: image)
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }
    }

    /// 在长发现列表底部切换为短准备表单，验证正文可见且回到当前步骤顶部。
    @MainActor
    func testAddHostStepTransitionResetsScrollAndRendersBody() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let vault = PSRCSecureVault(service: "PSRC.BlankPageTests.\(UUID().uuidString)")
        let hosts = PSRCHostStore(bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0), accountStore: PSNAccountStore(vault: vault))
        await hosts.refreshLANDiscovery()
        PSLocalizationRuntime.shared.setLanguageCode("zh-Hans")
        defer { PSLocalizationRuntime.shared.setLanguageCode(nil) }
        for size in [CGSize(width: 393, height: 700), CGSize(width: 850, height: 1000)] {
            let progress = PSAddHostProgress()
            // 使用正式导航壳的全局画布，覆盖子页底部操作栏与正文叠层。
            let view = PSNavigationShell(selectedSection: .constant(.hosts), controllerConnected: false, hapticsEnabled: false) { section in
                if section == .hosts {
                    NavigationStack(path: .constant([HostRoute.add(nil)])) {
                        Color.clear
                            .navigationDestination(for: HostRoute.self) { _ in
                                AddHostView(hostStore: hosts, initialHostID: nil, progress: progress, onOpenHost: { _ in })
                            }
                    }
                    .preference(key: PSRootNavigationDepthKey.self, value: [.hosts: true])
                } else {
                    Color.clear
                }
            }.environment(\.psAccountStore, hosts.accountStore).environment(\.colorScheme, .dark).dynamicTypeSize(.accessibility2)
            let controller = UIHostingController(rootView: view)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.rootViewController = controller
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            controller.view.frame = window.bounds
            controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(180))
            let list = try XCTUnwrap(findScrollView(in: controller.view))
            let bottom = max(-list.adjustedContentInset.top, list.contentSize.height - list.bounds.height + list.adjustedContentInset.bottom)
            list.setContentOffset(CGPoint(x: 0, y: bottom), animated: false)
            controller.view.layoutIfNeeded()
            XCTAssertGreaterThan(list.contentOffset.y + list.adjustedContentInset.top, 100)
            var remote = PSConsoleHost.candidate(name: "PSN Console", address: "", model: .ps5)
            remote.psnDUID = String(repeating: "ab", count: 32)
            remote.discoverySource = .psnRemote
            progress.select(remote, in: hosts)
            try await Task.sleep(for: .milliseconds(250))
            controller.view.layoutIfNeeded()
            let form = try XCTUnwrap(findScrollView(in: controller.view))
            XCTAssertEqual(form.contentOffset.y + form.adjustedContentInset.top, 0, accuracy: 2)
            XCTAssertGreaterThan(form.contentSize.height, 100)
            XCTAssertEqual(progress.target?.id, remote.id)
            XCTAssertEqual(hosts.registrationDraft.targetHostID, remote.id)
            let image = UIGraphicsImageRenderer(size: size).image { _ in
                controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true)
            }
            let attachment = XCTAttachment(image: image)
            attachment.name = "add-host-after-scroll-\(Int(size.width))"
            attachment.lifetime = .keepAlways
            add(attachment)
            XCTAssertGreaterThan(try brightBodyPixelCount(image, rect: CGRect(x: 24, y: 130, width: size.width - 48, height: size.height - 340)), 30)
        }
    }

    @MainActor
    func testSignedInProfileAndRemotePairingPagesRender() async throws {
        let vault = PSRCSecureVault(service: "PSRC.RemoteDesign.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account"); PSLocalizationRuntime.shared.setLanguageCode(nil) }
        let account = PSNAccountStore(port: TestPSNAuthorization(deviceFailure: false), vault: vault)
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)
        account.receiveCallback(URL(string: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture")!, request: request)
        await account.waitForCurrentTask()
        let hosts = PSRCHostStore(accountStore: account, vault: vault)
        await hosts.refreshPSNRemoteHosts()
        let target = try XCTUnwrap(hosts.psnDiscoveryCandidates.first)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        PSLocalizationRuntime.shared.setLanguageCode("zh-Hans")
        for (name, size, style, typeSize) in [
            ("profile-signed-in", CGSize(width: 393, height: 852), ColorScheme.dark, DynamicTypeSize.large),
            ("remote-pairing-compact", CGSize(width: 320, height: 760), ColorScheme.light, DynamicTypeSize.accessibility1),
            ("remote-pairing-wide", CGSize(width: 1024, height: 768), ColorScheme.dark, DynamicTypeSize.large)
        ] {
            let progress = PSAddHostProgress()
            progress.select(target, in: hosts)
            let view = PSNavigationShell(selectedSection: .constant(name.hasPrefix("profile") ? .profile : .hosts), controllerConnected: false, hapticsEnabled: false) { _ in
                if name.hasPrefix("profile") {
                    PSNAccountView(account: account, streamerMode: false, isModal: false, onOpenConsolesManagement: {})
                } else {
                    NavigationStack { AddHostView(hostStore: hosts, initialHostID: nil, progress: progress, onOpenHost: { _ in }) }
                        .preference(key: PSRootNavigationDepthKey.self, value: [.hosts: true])
                }
            }.environment(\.psAccountStore, account).environment(\.colorScheme, style).dynamicTypeSize(typeSize)
            let controller = UIHostingController(rootView: view)
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.rootViewController = controller
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            controller.view.frame = window.bounds
            controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(200))
            var rendered = false
            let image = UIGraphicsImageRenderer(size: size).image { _ in rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true) }
            XCTAssertTrue(rendered)
            XCTAssertGreaterThan(try brightBodyPixelCount(image, rect: CGRect(x: 24, y: 130, width: size.width - 48, height: size.height - 340)), style == .dark ? 30 : 0)
            let attachment = XCTAttachment(image: image)
            attachment.name = name; attachment.lifetime = .keepAlways; add(attachment)
        }
    }

    /// 使用正式导航壳命中并激活真实控件，验证逐层返回、退出守卫和弹窗关闭。
    @MainActor
    func testSubpageBackButtonsPopGuardAndCloseModal() async throws {
        struct NavigationProbe: View {
            @Bindable var state: PSBackNavigationTestState
            var body: some View {
                PSNavigationShell(selectedSection: .constant(.hosts), controllerConnected: false, hapticsEnabled: false) { section in
                    if section == .hosts {
                        NavigationStack(path: $state.path) {
                            Color.clear
                                .psPageToolbar(title: "Root", showsBrand: true)
                                .navigationDestination(for: Int.self) { route in
                                    Color.clear
                                        .psPageToolbar(title: "Page \(route)", showsBack: true, onDismiss: state.guarded ? { state.requestExit() } : nil)
                                        .environment(\.psNavigationExitGuard, {
                                            if state.guarded && !state.permitsExit {
                                                state.exitAttempts += 1
                                                return false
                                            }
                                            return true
                                        })
                                }
                        }
                        .preference(key: PSRootNavigationDepthKey.self, value: [.hosts: !state.path.isEmpty])
                        .fullScreenCover(isPresented: $state.showsModal) {
                            NavigationStack {
                                Color.clear.psPageToolbar(title: "Modal", showsBack: true, presentation: .modal)
                            }
                        }
                    } else { Color.clear }
                }
            }
        }
        func findNavigation(in controller: UIViewController) -> UINavigationController? {
            if let navigation = controller as? UINavigationController { return navigation }
            return controller.children.lazy.compactMap { findNavigation(in: $0) }.first
        }
        func findButtons(in view: UIView, identifier: String) -> [UIButton] {
            let current = (view as? UIButton).flatMap { $0.accessibilityIdentifier == identifier ? $0 : nil }
            return (current.map { [$0] } ?? []) + view.subviews.flatMap { findButtons(in: $0, identifier: identifier) }
        }
        func activateButton(in view: UIView, identifier: String, window: UIWindow) throws {
            // 转场期间新旧工具栏会共存，通过实际命中结果选择当前可见控件。
            let candidates = findButtons(in: view, identifier: identifier)
            let button = try XCTUnwrap(candidates.first { button in
                let center = button.convert(CGPoint(x: button.bounds.midX, y: button.bounds.midY), to: window)
                guard let hit = window.hitTest(center, with: nil) else { return false }
                return hit === button || hit.isDescendant(of: button)
            }, "返回控件应承接实际触摸 \(identifier): " + candidates.map { button in
                let center = button.convert(CGPoint(x: button.bounds.midX, y: button.bounds.midY), to: window)
                return "\(button.convert(button.bounds, to: window)) hit=\(String(describing: window.hitTest(center, with: nil)))"
            }.joined(separator: "; "))
            XCTAssertTrue(button.isEnabled)
            XCTAssertGreaterThanOrEqual(button.bounds.width, PSControlMetrics.minimumHitTarget)
            XCTAssertGreaterThanOrEqual(button.bounds.height, PSControlMetrics.minimumHitTarget)
            button.sendActions(for: .touchUpInside)
        }

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let previousWindow = scene.windows.first(where: \.isKeyWindow)
        let state = PSBackNavigationTestState()
        let controller = UIHostingController(rootView: NavigationProbe(state: state))
        let window = UIWindow(windowScene: scene)
        window.frame = scene.coordinateSpace.bounds
        window.rootViewController = controller
        window.makeKeyAndVisible()
        defer { window.isHidden = true; previousWindow?.makeKeyAndVisible() }
        controller.view.frame = window.bounds
        controller.view.layoutIfNeeded()
        try await Task.sleep(for: .milliseconds(600))
        let navigation = try XCTUnwrap(findNavigation(in: controller))
        XCTAssertEqual(navigation.viewControllers.count, 3)
        let gesture = try XCTUnwrap(navigation.interactivePopGestureRecognizer)
        XCTAssertTrue(gesture.isEnabled)
        XCTAssertEqual(gesture.delegate?.gestureRecognizerShouldBegin?(gesture), true)

        for expectedDepth in [1, 0] {
            try activateButton(in: navigation.navigationBar, identifier: "page-back-button", window: window)
            try await Task.sleep(for: .milliseconds(600))
            XCTAssertEqual(state.path.count, expectedDepth)
            XCTAssertEqual(navigation.viewControllers.count, expectedDepth + 1)
        }

        state.guarded = true
        state.path = [1]
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(gesture.delegate?.gestureRecognizerShouldBegin?(gesture), false)
        XCTAssertEqual(state.exitAttempts, 1, "\(String(describing: gesture.delegate))")
        try activateButton(in: navigation.navigationBar, identifier: "page-back-button", window: window)
        XCTAssertEqual(state.path, [1])
        XCTAssertEqual(state.exitAttempts, 2)
        state.permitsExit = true
        try activateButton(in: navigation.navigationBar, identifier: "page-back-button", window: window)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(state.path.isEmpty)
        XCTAssertEqual(state.exitAttempts, 3)

        state.showsModal = true
        try await Task.sleep(for: .milliseconds(600))
        let modal = try XCTUnwrap(controller.presentedViewController ?? navigation.presentedViewController)
        modal.view.layoutIfNeeded()
        try activateButton(in: modal.view, identifier: "page-close-button", window: window)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertFalse(state.showsModal)
    }

    @MainActor
    private func findScrollView(in view: UIView) -> UIScrollView? {
        if let scroll = view as? UIScrollView { return scroll }
        return view.subviews.lazy.compactMap { self.findScrollView(in: $0) }.first
    }
    private func brightBodyPixelCount(_ image: UIImage, rect: CGRect) throws -> Int {
        let cg = try XCTUnwrap(image.cgImage)
        let width = cg.width, height = cg.height
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        let context = try XCTUnwrap(CGContext(data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.draw(cg, in: CGRect(x: 0, y: 0, width: width, height: height))
        let scale = image.scale
        var count = 0
        for y in stride(from: Int(rect.minY * scale), to: min(height, Int(rect.maxY * scale)), by: 4) {
            for x in stride(from: Int(rect.minX * scale), to: min(width, Int(rect.maxX * scale)), by: 4) {
                let offset = (y * width + x) * 4
                if pixels[offset] > 180 && pixels[offset + 1] > 180 && pixels[offset + 2] > 180 { count += 1 }
            }
        }
        return count
    }

    // MARK: - WCAG 2.1 AA / AAA 对比度矩阵（12 组深色 + 12 组浅色）

    func testPlayStationDarkPaletteMeetsWCAG21AA() {
        let pairs: [(String, UInt32, UInt32, Double)] = [
            ("onBrand on brand", PSThemePaletteHex.onBrandDark, PSThemePaletteHex.brandDark, 9.0),
            ("onBrand on brandPressed", PSThemePaletteHex.onBrandDark, PSThemePaletteHex.brandPressedDark, 7.0),
            ("brandAccent on canvas", PSThemePaletteHex.brandAccentDark, PSThemePaletteHex.canvasDark, 4.5),
            ("brandAccent on filterTrack", PSThemePaletteHex.brandAccentDark, PSThemePaletteHex.filterTrackDark, 4.5),
            ("brandAccent on panel", PSThemePaletteHex.brandAccentDark, PSThemePaletteHex.panelDark, 4.5),
            ("textPrimary on canvas", PSThemePaletteHex.textPrimaryDark, PSThemePaletteHex.canvasDark, 4.5),
            ("textPrimary on filterSelection", PSThemePaletteHex.textPrimaryDark, PSThemePaletteHex.filterSelectionDark, 4.5),
            ("textSecondary on canvas", PSThemePaletteHex.textSecondaryDark, PSThemePaletteHex.canvasDark, 4.5),
            ("success on canvas", PSThemePaletteHex.successDark, PSThemePaletteHex.canvasDark, 4.5),
            ("warning on canvas", PSThemePaletteHex.warningDark, PSThemePaletteHex.canvasDark, 4.5),
            ("danger on canvas", PSThemePaletteHex.dangerDark, PSThemePaletteHex.canvasDark, 4.5),
            ("info on canvas", PSThemePaletteHex.infoDark, PSThemePaletteHex.canvasDark, 4.5)
        ]

        XCTAssertEqual(pairs.count, 12)
        for (name, fg, bg, minimum) in pairs {
            let ratio = Self.contrastRatio(foreground: fg, background: bg)
            XCTAssertGreaterThanOrEqual(
                ratio,
                minimum,
                "Dark pair '\(name)' contrast \(String(format: "%.2f", ratio)):1 is below \(minimum):1"
            )
        }
    }

    func testPlayStationLightPaletteMeetsWCAG21AA() {
        let pairs: [(String, UInt32, UInt32, Double)] = [
            ("onBrand on brand", PSThemePaletteHex.onBrandLight, PSThemePaletteHex.brandLight, 9.0),
            ("onBrand on brandPressed", PSThemePaletteHex.onBrandLight, PSThemePaletteHex.brandPressedLight, 7.0),
            ("brandAccent on canvas", PSThemePaletteHex.brandAccentLight, PSThemePaletteHex.canvasLight, 4.5),
            ("brandAccent on filterTrack", PSThemePaletteHex.brandAccentLight, PSThemePaletteHex.filterTrackLight, 4.5),
            ("brandAccent on panel", PSThemePaletteHex.brandAccentLight, PSThemePaletteHex.panelLight, 4.5),
            ("textPrimary on canvas", PSThemePaletteHex.textPrimaryLight, PSThemePaletteHex.canvasLight, 4.5),
            ("textPrimary on filterSelection", PSThemePaletteHex.textPrimaryLight, PSThemePaletteHex.filterSelectionLight, 4.5),
            ("textSecondary on canvas", PSThemePaletteHex.textSecondaryLight, PSThemePaletteHex.canvasLight, 4.5),
            ("success on canvas", PSThemePaletteHex.successLight, PSThemePaletteHex.canvasLight, 4.5),
            ("warning on canvas", PSThemePaletteHex.warningLight, PSThemePaletteHex.canvasLight, 4.5),
            ("danger on canvas", PSThemePaletteHex.dangerLight, PSThemePaletteHex.canvasLight, 4.5),
            ("info on canvas", PSThemePaletteHex.infoLight, PSThemePaletteHex.canvasLight, 4.5)
        ]

        XCTAssertEqual(pairs.count, 12)
        for (name, fg, bg, minimum) in pairs {
            let ratio = Self.contrastRatio(foreground: fg, background: bg)
            XCTAssertGreaterThanOrEqual(
                ratio,
                minimum,
                "Light pair '\(name)' contrast \(String(format: "%.2f", ratio)):1 is below \(minimum):1"
            )
        }
    }

    func testBrandTokensExcludeForbiddenXboxHexes() {
        let forbidden: Set<UInt32> = [0x007738, 0x2BC24A]
        let used: [UInt32] = [
            PSThemePaletteHex.brandDark,
            PSThemePaletteHex.brandLight,
            PSThemePaletteHex.brandAccentDark,
            PSThemePaletteHex.brandAccentLight,
            PSThemePaletteHex.successDark,
            PSThemePaletteHex.successLight
        ]
        for hex in used {
            XCTAssertFalse(forbidden.contains(hex), "Forbidden Xbox green hex detected: 0x\(String(hex, radix: 16))")
        }
    }

    // MARK: - PlayStation 5 柔和连续曲率递增契约（10 / 14 / 18 / 24pt + 全胶囊操作）

    func testPS5SculpturalRadiusProgression() {
        XCTAssertEqual(PSLayoutPolicy.badgeRadius, 10)
        XCTAssertEqual(PSLayoutPolicy.rowRadius, 14)
        XCTAssertEqual(PSLayoutPolicy.cardRadius, 18)
        XCTAssertEqual(PSLayoutPolicy.heroRadius, 24)

        XCTAssertLessThan(PSLayoutPolicy.badgeRadius, PSLayoutPolicy.rowRadius)
        XCTAssertLessThan(PSLayoutPolicy.rowRadius, PSLayoutPolicy.cardRadius)
        XCTAssertLessThan(PSLayoutPolicy.cardRadius, PSLayoutPolicy.heroRadius)
    }

    // MARK: - 单一加载归属规划器契约（冷启动 / 增量刷新零 CLS / 部分失败独立重试）

    func testGroupedRequestPlannerGovernance() {
        // 1. 静默冷加载：交由骨架屏，不发射行内 spinner
        let silentCold = AppGroupedRequestPlanner.plan(for: [
            AppRequestSourceItem(id: "lan", title: "LAN", status: .loading(hasSnapshot: false), silentLoading: true),
            AppRequestSourceItem(id: "psn", title: "PSN", status: .loading(hasSnapshot: false), silentLoading: true)
        ])
        XCTAssertFalse(silentCold.showsColdInlineLoading)
        XCTAssertTrue(silentCold.isHealthyEmpty)

        // 2. 非静默冷加载：仅聚合为单一 inline loading
        let explicitCold = AppGroupedRequestPlanner.plan(for: [
            AppRequestSourceItem(id: "lan", title: "LAN", status: .loading(hasSnapshot: false), silentLoading: false),
            AppRequestSourceItem(id: "psn", title: "PSN", status: .loading(hasSnapshot: false), silentLoading: false)
        ])
        XCTAssertTrue(explicitCold.showsColdInlineLoading)
        XCTAssertEqual(explicitCold.activeLoadingSourceIDs, ["lan", "psn"])

        // 3. 已有快照的增量刷新：无论 silentLoading 真假都严禁插入行内 loading（零 CLS）
        let incrementalRefresh = AppGroupedRequestPlanner.plan(for: [
            AppRequestSourceItem(id: "lan", title: "LAN", status: .loading(hasSnapshot: true), silentLoading: false),
            AppRequestSourceItem(id: "psn", title: "PSN", status: .loaded, silentLoading: false)
        ])
        XCTAssertFalse(incrementalRefresh.showsColdInlineLoading)
        XCTAssertTrue(incrementalRefresh.isHealthyEmpty)

        // 4. 部分失败：仅失败源暴露恢复行，健康源不受遮挡
        let partialFailure = AppGroupedRequestPlanner.plan(for: [
            AppRequestSourceItem(id: "lan", title: "LAN", status: .loaded),
            AppRequestSourceItem(
                id: "psn",
                title: "PSN",
                status: .failed(SectionRequestFailure(title: "Auth", detail: "Expired", isAuthenticationFailure: true), hasSnapshot: true)
            )
        ])
        XCTAssertFalse(partialFailure.showsColdInlineLoading)
        XCTAssertEqual(partialFailure.failedSourceIDs, ["psn"])

        XCTAssertEqual(mergedRequestFailureTitle(sourceTitle: "局域网", failureTitle: "局域网扫描失败"), "局域网扫描失败")
        XCTAssertEqual(mergedRequestFailureTitle(sourceTitle: "LAN", failureTitle: "Discovery Unavailable"), "LAN · Discovery Unavailable")
        XCTAssertEqual(mergedRequestFailureTitle(sourceTitle: "PSN", failureTitle: "需要重新授权 PSN"), "需要重新授权 PSN")
    }

    @MainActor
    func testHostDiscoveryFailureRowsOnlyShowPSN() {
        let vault = PSRCSecureVault(service: "PSRC.HostHomeLANFilter.\(UUID().uuidString)")
        let store = PSRCHostStore(
            bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0),
            accountStore: PSNAccountStore(vault: vault),
            vault: vault
        )
        store.lanDiscoveryStatus = .failed(
            SectionRequestFailure(title: "LAN", detail: "Unavailable"),
            hasSnapshot: true
        )

        let lanFailurePlan = AppGroupedRequestPlanner.plan(for: [hostPSNRequestItem(store)])
        XCTAssertTrue(lanFailurePlan.isHealthyEmpty)

        store.psnSyncStatus = .failed(
            SectionRequestFailure(title: "PSN", detail: "Unavailable"),
            hasSnapshot: false
        )
        let combinedFailurePlan = AppGroupedRequestPlanner.plan(for: [hostPSNRequestItem(store)])
        XCTAssertEqual(combinedFailurePlan.failedSourceIDs, ["psn"])
    }

    /// 复核局域网不可用时的渠道摘要和 PSN 候选主机列表。
    @MainActor
    func testAddHostDiscoveryRendersLANStatusAndPSNCandidates() async throws {
        let vault = PSRCSecureVault(service: "PSRC.AddHostCompact.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account"); PSLocalizationRuntime.shared.setLanguageCode(nil) }
        let account = PSNAccountStore(port: TestPSNAuthorization(deviceFailure: false), vault: vault)
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)
        account.receiveCallback(URL(string: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture")!, request: request)
        await account.waitForCurrentTask()

        let hosts = PSRCHostStore(bridge: FailingLANPreviewBridge(), accountStore: account, vault: vault)
        await hosts.refreshPSNRemoteHosts()
        PSLocalizationRuntime.shared.setLanguageCode("zh-Hans")
        await hosts.refreshLANDiscovery()
        XCTAssertNotNil(hosts.lanDiscoveryStatus.failure)
        XCTAssertFalse(hosts.psnDiscoveryCandidates.isEmpty)

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let cases: [(String, CGSize, ColorScheme, DynamicTypeSize)] = [
            ("add-host-compact-dark", CGSize(width: 393, height: 852), .dark, .large),
            ("add-host-compact-light", CGSize(width: 393, height: 852), .light, .large),
            ("add-host-compact-a11y", CGSize(width: 320, height: 640), .dark, .accessibility3)
        ]
        for (name, size, scheme, typeSize) in cases {
            let view = NavigationStack {
                AddHostView(hostStore: hosts, initialHostID: nil, onOpenHost: { _ in })
            }
            .environment(\.psAccountStore, account)
            .environment(\.colorScheme, scheme)
            .dynamicTypeSize(typeSize)
            .tint(PSThemePalette.brandAccent)

            let controller = UIHostingController(rootView: view)
            controller.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
            window.rootViewController = controller
            window.makeKeyAndVisible()
            defer { window.isHidden = true }
            controller.view.frame = window.bounds
            controller.view.layoutIfNeeded()
            try await Task.sleep(for: .milliseconds(200))
            var rendered = false
            let image = UIGraphicsImageRenderer(size: size).image { _ in
                rendered = controller.view.drawHierarchy(in: controller.view.bounds, afterScreenUpdates: true)
            }
            XCTAssertTrue(rendered, "Failed to render \(name)")
            let attachment = XCTAttachment(image: image)
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }
    }
    // MARK: - Localizable.xcstrings 100% 中英双语完整度校验

    func testLocalizableCatalogIsCompleteAndBilingual() throws {
        let testFileURL = URL(fileURLWithPath: #filePath)
        let iosappRoot = testFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let catalogURL = iosappRoot.appendingPathComponent("PSRC/Resources/Localizable.xcstrings")
        let data = try Data(contentsOf: catalogURL)

        let rawObject = try JSONSerialization.jsonObject(with: data)
        let root = try XCTUnwrap(rawObject as? [String: Any])
        let strings = try XCTUnwrap(root["strings"] as? [String: [String: Any]])
        XCTAssertGreaterThan(strings.count, 100, "Expected full bilingual string catalog")

        var catalogKeys = Set<String>()
        for (key, entry) in strings {
            catalogKeys.insert(key)
            let localizations = try XCTUnwrap(
                entry["localizations"] as? [String: [String: Any]],
                "Missing localizations for key '\(key)'"
            )
            for lang in ["zh-Hans", "en"] {
                let langDict = try XCTUnwrap(
                    localizations[lang],
                    "Missing '\(lang)' translation for key '\(key)'"
                )
                let unit = try XCTUnwrap(
                    langDict["stringUnit"] as? [String: Any],
                    "Missing stringUnit in '\(lang)' for key '\(key)'"
                )
                let value = try XCTUnwrap(unit["value"] as? String)
                XCTAssertFalse(
                    value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                    "Empty '\(lang)' translation for key '\(key)'"
                )
            }
        }

        // 扫描 PSRC Swift 源码中的 psLocalizedString / psLocalizedFormat 调用，确保零遗漏词条
        let sourceRoot = iosappRoot.appendingPathComponent("PSRC")
        let regex = try NSRegularExpression(pattern: #"psLocalized(?:String|Format)\("([^"]+)""#)
        var missingKeys: [String] = []

        if let enumerator = FileManager.default.enumerator(at: sourceRoot, includingPropertiesForKeys: nil) {
            for case let fileURL as URL in enumerator where fileURL.pathExtension == "swift" {
                let text = try String(contentsOf: fileURL, encoding: .utf8)
                let nsRange = NSRange(text.startIndex..<text.endIndex, in: text)
                for match in regex.matches(in: text, range: nsRange) {
                    if let keyRange = Range(match.range(at: 1), in: text) {
                        let key = String(text[keyRange])
                        if !catalogKeys.contains(key) {
                            missingKeys.append("\(fileURL.lastPathComponent): \(key)")
                        }
                    }
                }
            }
        }

        XCTAssertTrue(missingKeys.isEmpty, "Missing localization keys: \(missingKeys.joined(separator: ", "))")
    }

    // MARK: - WCAG 2.1 相对亮度计算

    private static func contrastRatio(foreground: UInt32, background: UInt32) -> Double {
        let l1 = relativeLuminance(hex: foreground)
        let l2 = relativeLuminance(hex: background)
        let lighter = max(l1, l2)
        let darker = min(l1, l2)
        return (lighter + 0.05) / (darker + 0.05)
    }

    private static func relativeLuminance(hex: UInt32) -> Double {
        let r = linearize(Double((hex >> 16) & 0xFF) / 255.0)
        let g = linearize(Double((hex >> 8) & 0xFF) / 255.0)
        let b = linearize(Double(hex & 0xFF) / 255.0)
        return 0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    private static func linearize(_ channel: Double) -> Double {
        channel <= 0.03928 ? (channel / 12.92) : pow((channel + 0.055) / 1.055, 2.4)
    }
}

@MainActor
@Observable
private final class PSBackNavigationTestState {
    var path = [1, 2]
    var guarded = false
    var permitsExit = false
    var exitAttempts = 0
    var showsModal = false

    func requestExit() {
        exitAttempts += 1
        if permitsExit { path.removeLast() }
    }
}

private struct FailingLANPreviewBridge: PSRCRustBridge {
    private let base = LocalPreviewPSRCBridge(simulatedLatencyMs: 0)
    var runtimeModeLabel: String { base.runtimeModeLabel }
    var supportsStreaming: Bool { base.supportsStreaming }
    func scanLANHosts() async throws -> [PSConsoleHost] { throw PSRCBridgeError.discoveryUnavailable("local_network_denied") }
    func syncPSNRemoteHosts(account: PSNAccountProfile) async throws -> [PSConsoleHost] { try await base.syncPSNRemoteHosts(account: account) }
    func sendWakePacket(host: PSConsoleHost) async throws -> PSHostPowerState { try await base.sendWakePacket(host: host) }
    func prepareRegistration(draft: PSRegistrationDraft) async throws { try await base.prepareRegistration(draft: draft) }
    func submitRegistrationCredentials(draft: PSRegistrationDraft) async throws { try await base.submitRegistrationCredentials(draft: draft) }
    func finalizeRegistration(draft: PSRegistrationDraft) async throws -> PSConsoleHost { try await base.finalizeRegistration(draft: draft) }
    func openSession(host: PSConsoleHost, video: PSVideoTargetConfig) async throws -> PSStreamTelemetry { try await base.openSession(host: host, video: video) }
    func verifyConsoleLoginPin(_ pin: String, host: PSConsoleHost) async throws -> Bool { try await base.verifyConsoleLoginPin(pin, host: host) }
    func disconnectSession(host: PSConsoleHost, putToSleep: Bool) async { await base.disconnectSession(host: host, putToSleep: putToSleep) }
}
