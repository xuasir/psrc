import SwiftUI
import UIKit

/// 依据官方 DualSense 的分体方向键、凹面摇杆和触控板灯带绘制；矢量随控件尺寸缩放。
@MainActor
enum PSVirtualGamepadPainter {
    private static var ink: UIColor { UIColor(PSThemePalette.darkTextPrimary) }
    private static var muted: UIColor { UIColor(PSThemePalette.darkTextSecondary) }
    private static var accent: UIColor { UIColor(PSThemePalette.darkBrandAccent) }

    static func draw(_ control: PSVirtualGamepadGeometry.Control, snapshot: PSControllerInputSnapshot,
                     opacity: Double, outlined: Bool, context: CGContext) {
        context.saveGState()
        defer { context.restoreGState() }
        context.setAlpha(control.hidden ? 0.22 : min(1, max(0.25, opacity)))
        let frame = control.frame
        switch control.kind {
        case .button(let button):
            let active = snapshot.pressedButtons.contains(button)
            let faceKind: PSActionSymbolKind? = switch button {
            case .triangle: .triangle
            case .circle: .circle
            case .cross: .cross
            case .square: .square
            default: nil
            }
            let visible = frame.insetBy(dx: 3, dy: 3)
            let radius = faceKind != nil ? visible.width / 2 : min(14, visible.height * 0.32)
            cap(UIBezierPath(roundedRect: visible, cornerRadius: radius), active: active, outlined: outlined, context: context)
            if let faceKind {
                let symbol = visible.insetBy(dx: visible.width * 0.29, dy: visible.height * 0.29)
                context.addPath(PSActionSymbolGlyph.path(kind: faceKind, in: symbol).cgPath)
                context.setStrokeColor(ink.cgColor); context.setLineWidth(max(1.8, visible.width * 0.047))
                context.setLineCap(.round); context.setLineJoin(.round); context.strokePath()
            } else if [.ps, .create, .options].contains(button) {
                systemGlyph(button, in: visible, outlined: outlined, context: context)
            } else {
                label(button.symbolLabel, in: visible, size: min(15, visible.height * 0.34))
            }
        case .dpad:
            let unit = frame.width / 3
            // 四枚向中心收窄的独立键帽，中心保留凹槽。
            for (button, angle): (PSDualSenseButton, CGFloat) in [(.dpadUp, 0), (.dpadRight, .pi / 2), (.dpadDown, .pi), (.dpadLeft, -.pi / 2)] {
                context.saveGState()
                context.translateBy(x: frame.midX, y: frame.midY); context.rotate(by: angle)
                let path = UIBezierPath()
                path.move(to: CGPoint(x: -unit * 0.40, y: -unit * 1.42))
                path.addQuadCurve(to: CGPoint(x: unit * 0.40, y: -unit * 1.42), controlPoint: CGPoint(x: 0, y: -unit * 1.52))
                path.addLine(to: CGPoint(x: unit * 0.40, y: -unit * 0.60))
                path.addLine(to: CGPoint(x: 0, y: -unit * 0.18))
                path.addLine(to: CGPoint(x: -unit * 0.40, y: -unit * 0.60)); path.close()
                cap(path, active: snapshot.pressedButtons.contains(button), outlined: outlined, context: context)
                let arrow = UIBezierPath()
                arrow.move(to: CGPoint(x: 0, y: -unit * 1.19))
                arrow.addLine(to: CGPoint(x: unit * 0.12, y: -unit * 0.99))
                arrow.addLine(to: CGPoint(x: -unit * 0.12, y: -unit * 0.99)); arrow.close()
                muted.setFill(); arrow.fill(); context.restoreGState()
            }
        case .stick(let left):
            let value = CGPoint(x: left ? snapshot.leftStickX : snapshot.rightStickX,
                                y: left ? snapshot.leftStickY : snapshot.rightStickY)
            let active = value != .zero
            let outer = frame.insetBy(dx: 4, dy: 4)
            cap(UIBezierPath(ovalIn: outer), active: false, context: context)
            let track = UIBezierPath(ovalIn: outer.insetBy(dx: 5, dy: 5))
            muted.withAlphaComponent(0.18).setStroke(); track.lineWidth = 1; track.stroke()
            let diameter = frame.width * 0.56
            let knob = CGRect(x: frame.midX + value.x * frame.width * 0.22 - diameter / 2,
                              y: frame.midY - value.y * frame.height * 0.22 - diameter / 2,
                              width: diameter, height: diameter)
            cap(UIBezierPath(ovalIn: knob), active: active, context: context)
            let ring = UIBezierPath(ovalIn: knob.insetBy(dx: 5, dy: 5))
            muted.withAlphaComponent(0.32).setStroke(); ring.lineWidth = 0.75; ring.stroke()
            for index in 0..<32 {
                let angle = CGFloat(index) * .pi / 16
                let radius = diameter * 0.38
                let dot = CGRect(x: knob.midX + cos(angle) * radius - 0.6,
                                 y: knob.midY + sin(angle) * radius - 0.6, width: 1.2, height: 1.2)
                muted.withAlphaComponent(0.3).setFill(); UIBezierPath(ovalIn: dot).fill()
            }
            icon("plus", in: knob, size: 10, alpha: 0.28)
        case .touchpad:
            let pad = frame.insetBy(dx: 3, dy: 3)
            let path = UIBezierPath(roundedRect: pad, cornerRadius: min(12, pad.height * 0.22))
            cap(path, active: snapshot.touchpadActive, context: context)
            context.saveGState(); path.addClip()
            muted.withAlphaComponent(0.14).setFill()
            for y in stride(from: pad.minY + 10, to: pad.maxY - 5, by: 7) {
                for x in stride(from: pad.minX + 7, to: pad.maxX - 5, by: 7) {
                    UIBezierPath(ovalIn: CGRect(x: x, y: y, width: 1, height: 1)).fill()
                }
            }
            accent.withAlphaComponent(0.9).setFill()
            UIBezierPath(roundedRect: CGRect(x: pad.minX + 12, y: pad.minY + 2, width: max(8, pad.width - 24), height: 2), cornerRadius: 1).fill()
            icon("rectangle.and.hand.point.up.left", in: pad, size: min(19, pad.height * 0.35), alpha: 0.6)
            for touch in snapshot.touches {
                accent.setFill()
                UIBezierPath(ovalIn: CGRect(x: frame.minX + touch.x * frame.width - 5,
                                           y: frame.minY + touch.y * frame.height - 5, width: 10, height: 10)).fill()
            }
            context.restoreGState()
        case .touchpadPoint:
            let point = frame.insetBy(dx: 6, dy: 6)
            let active = snapshot.touchpadActive || snapshot.pressedButtons.contains(.touchpadClick)
            cap(UIBezierPath(ovalIn: point), active: active, outlined: true, context: context)
            icon("hand.tap", in: point, size: 15)
        }
    }

    static func drawFusionContact(at point: CGPoint, opacity: Double, context: CGContext) {
        drawFusionCircle(at: point, radius: 21, color: ink, fillAlpha: 0.34, strokeAlpha: 0.64,
                         opacity: opacity, context: context)
    }

    static func drawFusionStickCenter(in region: CGRect, pressed: Bool, opacity: Double, context: CGContext) {
        let center = CGPoint(x: region.midX, y: region.midY)
        drawFusionCircle(at: center, radius: 25, color: pressed ? accent : ink,
                         fillAlpha: pressed ? 0.22 : 0.06, strokeAlpha: pressed ? 0.50 : 0.16,
                         opacity: opacity, context: context)
    }

    private static func drawFusionCircle(at point: CGPoint, radius: CGFloat, color: UIColor,
                                         fillAlpha: CGFloat, strokeAlpha: CGFloat, opacity: Double, context: CGContext) {
        context.saveGState()
        defer { context.restoreGState() }
        context.setAlpha(min(1, max(0.25, opacity)))
        let frame = CGRect(x: point.x - radius, y: point.y - radius, width: radius * 2, height: radius * 2)
        if UIAccessibility.isReduceTransparencyEnabled {
            context.setFillColor(UIColor(PSThemePalette.darkCanvas).cgColor)
            context.fillEllipse(in: frame)
        }
        let highContrast = UIAccessibility.isDarkerSystemColorsEnabled
        context.setFillColor(color.withAlphaComponent(fillAlpha).cgColor)
        context.setStrokeColor(color.withAlphaComponent(highContrast ? max(0.55, strokeAlpha) : strokeAlpha).cgColor)
        context.setLineWidth(highContrast ? 1.5 : 1)
        context.addEllipse(in: frame)
        context.drawPath(using: .fillStroke)
    }

    private static func cap(_ path: UIBezierPath, active: Bool, outlined: Bool = false, context: CGContext) {
        if outlined {
            if UIAccessibility.isReduceTransparencyEnabled {
                UIColor(PSThemePalette.color(hex: PSThemePaletteHex.streamSurfaceBottom)).setFill()
                path.fill()
            }
            let contrast = UIAccessibility.isDarkerSystemColorsEnabled ? 0.85 : 0.54
            (active ? accent : ink.withAlphaComponent(contrast)).setStroke()
            path.lineWidth = active ? 1.65 : 0.95
            path.stroke()
            return
        }
        context.saveGState()
        context.setShadow(offset: CGSize(width: 0, height: active ? 0 : 2), blur: active ? 7 : 4,
                          color: (active ? accent.withAlphaComponent(0.3) : UIColor(PSThemePalette.darkCanvas).withAlphaComponent(0.6)).cgColor)
        UIColor(PSThemePalette.color(hex: PSThemePaletteHex.streamSurfaceBottom)).setFill(); path.fill()
        context.restoreGState()
        context.saveGState(); path.addClip()
        let top = UIColor(PSThemePalette.color(hex: PSThemePaletteHex.filterSelectionDark))
        let bottom = UIColor(PSThemePalette.color(hex: PSThemePaletteHex.streamSurfaceTop))
        let colors = [top.cgColor, bottom.cgColor] as CFArray
        if let gradient = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: [0, 1]) {
            context.drawLinearGradient(gradient, start: CGPoint(x: path.bounds.midX, y: path.bounds.minY),
                                       end: CGPoint(x: path.bounds.midX, y: path.bounds.maxY), options: [])
        }
        if active { accent.withAlphaComponent(0.26).setFill(); path.fill() }
        context.restoreGState()
        ink.withAlphaComponent(active ? 0.5 : 0.18).setStroke(); path.lineWidth = 0.65; path.stroke()
    }

    private static func systemGlyph(_ button: PSDualSenseButton, in frame: CGRect, outlined: Bool, context: CGContext) {
        if button == .ps {
            icon("playstation.logo", in: frame, size: 21)
            return
        }
        if !outlined {
            icon(button == .create ? "line.3.horizontal.decrease" : "line.3.horizontal", in: frame, size: 16)
            return
        }
        // 采用 DualSense 顶部的 Create 三束短划与 Options 三条等长横线。
        context.saveGState()
        context.translateBy(x: frame.midX, y: frame.midY)
        context.setStrokeColor(ink.cgColor)
        context.setLineWidth(1.6)
        context.setLineCap(.round)
        func line(_ x: CGFloat, _ y: CGFloat, to endX: CGFloat, _ endY: CGFloat) {
            context.move(to: CGPoint(x: x, y: y))
            context.addLine(to: CGPoint(x: endX, y: endY))
        }
        if button == .create {
            line(-6.5, -2.5, to: -3.2, 3.6)
            line(0, -5.5, to: 0, 1.4)
            line(6.5, -2.5, to: 3.2, 3.6)
        } else {
            for y: CGFloat in [-4, 0, 4] { line(-6, y, to: 6, y) }
        }
        context.strokePath()
        context.restoreGState()
    }

    private static func icon(_ name: String, in frame: CGRect, size: CGFloat, alpha: CGFloat = 1) {
        guard let image = UIImage(systemName: name, withConfiguration: UIImage.SymbolConfiguration(pointSize: size, weight: .medium))?.withTintColor(ink.withAlphaComponent(alpha), renderingMode: .alwaysOriginal) else { return }
        image.draw(in: CGRect(x: frame.midX - image.size.width / 2, y: frame.midY - image.size.height / 2,
                              width: image.size.width, height: image.size.height))
    }

    private static func label(_ text: String, in frame: CGRect, size: CGFloat) {
        let font = UIFont.systemFont(ofSize: size, weight: .semibold)
        let style = NSMutableParagraphStyle(); style.alignment = .center
        (text as NSString).draw(in: CGRect(x: frame.minX, y: frame.midY - font.lineHeight / 2, width: frame.width, height: font.lineHeight),
                               withAttributes: [.font: font, .foregroundColor: ink, .paragraphStyle: style])
    }
}
