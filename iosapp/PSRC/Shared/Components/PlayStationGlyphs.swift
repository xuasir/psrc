import SwiftUI

// MARK: - PSRC 品牌资源（与桌面图标共用唯一 SVG 源稿）

struct PSBrandEmblem: View {
    var size: CGFloat = PSControlMetrics.brandEmblemSize

    var body: some View {
        Image("PSRCBrand")
            .resizable()
            .interpolation(.high)
            .scaledToFit()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

/// 主机状态同时使用文案和色点，适配色觉差异与 VoiceOver。
struct PSHostStatusBadge: View {
    let powerState: PSHostPowerState
    let isRegistered: Bool

    private var tone: Color {
        if !isRegistered { return PSThemePalette.info }
        switch powerState {
        case .online: return PSThemePalette.success
        case .standby: return PSThemePalette.warning
        case .offline, .unknown: return PSThemePalette.textSecondary
        }
    }

    private var title: String {
        if !isRegistered { return psLocalizedString("hosts.status.unregistered") }
        switch powerState {
        case .online: return psLocalizedString("hosts.status.online")
        case .standby: return psLocalizedString("hosts.status.standby")
        case .offline, .unknown: return psLocalizedString("hosts.status.offline")
        }
    }

    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(tone).frame(width: 6, height: 6).accessibilityHidden(true)
            Text(title).psFont(.caption, weight: .medium).foregroundStyle(tone)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(tone.opacity(0.11), in: Capsule(style: .continuous))
        .accessibilityElement(children: .combine)
    }
}
// MARK: - △ ○ × □ 几何动作符号

enum PSActionSymbolKind: CaseIterable, Sendable {
    case triangle
    case circle
    case cross
    case square
}

struct PSActionSymbolGlyph: View {
    let kind: PSActionSymbolKind
    var size: CGFloat = 14
    var lineWidth: CGFloat = 1.8
    var tint: Color = PSThemePalette.textPrimary

    var body: some View {
        Canvas { context, canvasSize in
            let inset = lineWidth * 0.8 + 1
            let rect = CGRect(origin: .zero, size: canvasSize).insetBy(dx: inset, dy: inset)
            context.stroke(
                Self.path(kind: kind, in: rect),
                with: .color(tint),
                style: StrokeStyle(lineWidth: lineWidth, lineCap: .round, lineJoin: .round)
            )
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    /// 串流 UIKit 绘制复用同一套 PS 几何符号。
    static func path(kind: PSActionSymbolKind, in rect: CGRect) -> Path {
        var path = Path()
        switch kind {
        case .triangle:
            path.move(to: CGPoint(x: rect.midX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
            path.closeSubpath()
        case .circle:
            path.addEllipse(in: rect)
        case .cross:
            path.move(to: CGPoint(x: rect.minX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
            path.move(to: CGPoint(x: rect.maxX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.minX, y: rect.maxY))
        case .square:
            path.addRoundedRect(in: rect, cornerSize: CGSize(width: 1.5, height: 1.5))
        }
        return path
    }
}

struct PSPlayStationSymbolRow: View {
    var symbolSize: CGFloat = 11
    var spacing: CGFloat = 8
    var tint: Color = PSThemePalette.brandAccent

    var body: some View {
        HStack(spacing: spacing) {
            ForEach(Array(PSActionSymbolKind.allCases.enumerated()), id: \.offset) { _, kind in
                PSActionSymbolGlyph(kind: kind, size: symbolSize, lineWidth: 1.5, tint: tint)
            }
        }
        .accessibilityHidden(true)
    }
}

/// DualSense 灯带用于选中态品牌点睛，尺寸由统一控件 token 提供。
struct PSDualSenseLightbar: View {
    var width: CGFloat = PSControlMetrics.lightbarWidth
    var height: CGFloat = PSControlMetrics.lightbarHeight
    var active: Bool = true

    var body: some View {
        Capsule()
            .fill(LinearGradient(colors: [PSThemePalette.lightbarStart, PSThemePalette.lightbarEnd], startPoint: .leading, endPoint: .trailing))
            .frame(width: width, height: height)
            .opacity(active ? 1 : 0.3)
            .accessibilityHidden(true)
    }
}

// MARK: - Sony 官方主机产品图

struct PSConsoleGlyph: View {
    let model: PSConsoleModel
    var size: CGFloat = 34
    var tint: Color = PSThemePalette.brandAccent

    var body: some View {
        PSConsoleArtworkView(model: model, compact: true)
            .frame(width: size, height: size)
    }
}

struct PSConsoleArtworkView: View {
    let model: PSConsoleModel
    var powerState: PSHostPowerState = .online
    var isRegistered: Bool = true
    var compact: Bool = false
    var showsShadow: Bool = false

    private var assetName: String {
        switch model {
        case .ps5: return "PS5Product"
        case .ps5Pro: return "PS5ProProduct"
        case .ps4: return "PS4Product"
        case .ps4Pro: return "PS4ProProduct"
        }
    }

    var body: some View {
        Image(assetName)
            .resizable()
            .scaledToFit()
            .shadow(
                color: showsShadow ? Color.black.opacity(0.28) : .clear,
                radius: showsShadow ? 16 : 0,
                x: showsShadow ? 8 : 0,
                y: showsShadow ? 12 : 0
            )
            .accessibilityHidden(true)
    }
}

// MARK: - 真实 DualSense 产品图与按键反馈

struct PSDualSenseArtworkView: View {
    let snapshot: PSControllerInputSnapshot
    var onToggleSimulatedButton: ((PSDualSenseButton) -> Void)? = nil

    // 坐标对应官方正面产品图；反馈点跟随产品比例缩放。
    private let feedbackPositions: [(PSDualSenseButton, CGFloat, CGFloat)] = [
        (.triangle, 0.79, 0.17), (.circle, 0.86, 0.28),
        (.cross, 0.79, 0.40), (.square, 0.71, 0.28),
        (.dpadUp, 0.22, 0.17), (.dpadRight, 0.28, 0.28),
        (.dpadDown, 0.22, 0.39), (.dpadLeft, 0.15, 0.28),
        (.l3, 0.36, 0.46), (.r3, 0.64, 0.46),
        (.l1, 0.11, 0.05), (.r1, 0.89, 0.05),
        (.ps, 0.50, 0.47), (.touchpadClick, 0.50, 0.18),
    ]

    var body: some View {
        VStack(spacing: 12) {
            GeometryReader { proxy in
                let width = proxy.size.width
                ZStack {
                    Image("DualSenseProduct")
                        .resizable()
                        .scaledToFit()
                        .shadow(color: .black.opacity(0.24), radius: 14, x: 0, y: 8)
                    ForEach(feedbackPositions, id: \.0) { button, x, y in
                        if snapshot.pressedButtons.contains(button) {
                            Circle()
                                .fill(PSThemePalette.brandAccent.opacity(0.45))
                                .overlay { Circle().strokeBorder(PSThemePalette.brandAccent, lineWidth: 2) }
                                .frame(width: 18, height: 18)
                                .position(x: width * x, y: proxy.size.height * y)
                        }
                    }
                }
            }
            .aspectRatio(582.0 / 409.0, contentMode: .fit)
            .accessibilityHidden(true)

            if let onToggleSimulatedButton {
                PSWrappingLayout(spacing: 8, lineSpacing: 8) {
                    ForEach(PSDualSenseButton.allCases) { button in
                        Button {
                            onToggleSimulatedButton(button)
                        } label: {
                            Text(button.symbolLabel)
                                .psFont(.caption, weight: .semibold)
                                .foregroundStyle(snapshot.pressedButtons.contains(button) ? PSThemePalette.onBrand : PSThemePalette.textSecondary)
                                .frame(minWidth: PSControlMetrics.minimumHitTarget, minHeight: PSControlMetrics.minimumHitTarget)
                                .background(
                                    snapshot.pressedButtons.contains(button) ? PSThemePalette.brand : PSThemePalette.filterTrack,
                                    in: Capsule(style: .continuous)
                                )
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(snapshot.pressedButtons.contains(button) ? .isSelected : [])
                    }
                }
            }
        }
    }
}
