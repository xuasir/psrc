import SwiftUI
import UIKit

// MARK: - PlayStation 5 / DualSense 色值事实源（xbxrc 同系列骨架 × PS5 柔和流线质感）

/// 暴露原始十六进制色值供运行时调色与 `UIDesignContractTests` WCAG 2.1 AA 对比度校验复用。
enum PSThemePaletteHex: Sendable {
    static let brandDark: UInt32 = 0x00439C
    static let brandLight: UInt32 = 0x00439C
    static let brandPressedDark: UInt32 = 0x0052BD
    static let brandPressedLight: UInt32 = 0x0052BD
    static let onBrandDark: UInt32 = 0xFFFFFF
    static let onBrandLight: UInt32 = 0xFFFFFF

    static let brandAccentDark: UInt32 = 0x4DA6FF
    static let brandAccentLight: UInt32 = 0x0050B8

    static let canvasDark: UInt32 = 0x060911
    static let canvasLight: UInt32 = 0xF4F7FC

    static let textPrimaryDark: UInt32 = 0xFFFFFF
    static let textPrimaryLight: UInt32 = 0x161B26
    static let textSecondaryDark: UInt32 = 0xB1BDD0
    static let textSecondaryLight: UInt32 = 0x4B5565
    static let iconDark: UInt32 = 0xD4DCE8
    static let iconLight: UInt32 = 0x4B5565

    static let panelDark: UInt32 = 0x121928
    static let panelLight: UInt32 = 0xFFFFFF
    static let filterTrackDark: UInt32 = 0x111826
    static let filterTrackLight: UInt32 = 0xE6EDF7
    static let filterSelectionDark: UInt32 = 0x22304A
    static let filterSelectionLight: UInt32 = 0xFFFFFF

    static let borderDark: UInt32 = 0x9BB4D8
    static let borderLight: UInt32 = 0x0F2A56
    static let surfaceEdgeDark: UInt32 = 0xFFFFFF
    static let surfaceEdgeLight: UInt32 = 0xFFFFFF

    static let lightbarStartDark: UInt32 = 0x0070D1
    static let lightbarEndDark: UInt32 = 0x4DA6FF
    static let lightbarStartLight: UInt32 = 0x00439C
    static let lightbarEndLight: UInt32 = 0x0070D1

    /// 三层 PlayStation 极光环境色（延续 xbxrc 顶部居中 + 左右双极空间光算法）。
    static let ambient: UInt32 = 0x163570
    static let ambientAccent: UInt32 = 0x0070D1
    static let ambientEdge: UInt32 = 0x38BDF8

    static let successDark: UInt32 = 0x5EEAD4
    static let successLight: UInt32 = 0x046C4E
    static let warningDark: UInt32 = 0xFBBF24
    static let warningLight: UInt32 = 0x9A4D00
    static let dangerDark: UInt32 = 0xFF7082
    static let dangerLight: UInt32 = 0xC81E3A
    static let infoDark: UInt32 = 0x60A5FA
    static let infoLight: UInt32 = 0x0050B8

    static let glassTopDark: UInt32 = 0x182236
    static let glassBottomDark: UInt32 = 0x0D1321
    static let glassTopLight: UInt32 = 0xFFFFFF
    static let glassBottomLight: UInt32 = 0xF9FBFF
    static let streamSurfaceTop: UInt32 = 0x0D1422
    static let streamSurfaceBottom: UInt32 = 0x070B14
    static let lightShadowTint: UInt32 = 0x0B1E42
}

// MARK: - 语义调色板

enum PSThemePalette {
    static let brand = dynamic(dark: PSThemePaletteHex.brandDark, light: PSThemePaletteHex.brandLight)
    static let brandPressed = dynamic(dark: PSThemePaletteHex.brandPressedDark, light: PSThemePaletteHex.brandPressedLight)
    static let onBrand = dynamic(dark: PSThemePaletteHex.onBrandDark, light: PSThemePaletteHex.onBrandLight)
    static let brandAccent = dynamic(dark: PSThemePaletteHex.brandAccentDark, light: PSThemePaletteHex.brandAccentLight)

    static let canvas = dynamic(dark: PSThemePaletteHex.canvasDark, light: PSThemePaletteHex.canvasLight)
    static let textPrimary = dynamic(dark: PSThemePaletteHex.textPrimaryDark, light: PSThemePaletteHex.textPrimaryLight)
    static let textSecondary = dynamic(dark: PSThemePaletteHex.textSecondaryDark, light: PSThemePaletteHex.textSecondaryLight)
    static let icon = dynamic(dark: PSThemePaletteHex.iconDark, light: PSThemePaletteHex.iconLight)

    static let panel = dynamic(dark: PSThemePaletteHex.panelDark, light: PSThemePaletteHex.panelLight)
    static let filterTrack = dynamic(dark: PSThemePaletteHex.filterTrackDark, light: PSThemePaletteHex.filterTrackLight)
    static let filterSelection = dynamic(dark: PSThemePaletteHex.filterSelectionDark, light: PSThemePaletteHex.filterSelectionLight)

    /// 极克制的发丝分隔与微光边界：暗色确保清晰区分内容与背景，浅色保持轻盈瓷感。
    static let border = dynamic(
        dark: PSThemePaletteHex.borderDark,
        light: PSThemePaletteHex.borderLight,
        alphaDark: 0.16,
        alphaLight: 0.06
    )
    static let surfaceEdge = dynamic(
        dark: PSThemePaletteHex.surfaceEdgeDark,
        light: PSThemePaletteHex.surfaceEdgeLight,
        alphaDark: 0.09,
        alphaLight: 0.90
    )

    static let lightbarStart = dynamic(dark: PSThemePaletteHex.lightbarStartDark, light: PSThemePaletteHex.lightbarStartLight)
    static let lightbarEnd = dynamic(dark: PSThemePaletteHex.lightbarEndDark, light: PSThemePaletteHex.lightbarEndLight)

    static let ambient = color(hex: PSThemePaletteHex.ambient)
    static let ambientAccent = color(hex: PSThemePaletteHex.ambientAccent)
    static let ambientEdge = color(hex: PSThemePaletteHex.ambientEdge)

    static let success = dynamic(dark: PSThemePaletteHex.successDark, light: PSThemePaletteHex.successLight)
    static let warning = dynamic(dark: PSThemePaletteHex.warningDark, light: PSThemePaletteHex.warningLight)
    static let danger = dynamic(dark: PSThemePaletteHex.dangerDark, light: PSThemePaletteHex.dangerLight)
    static let info = dynamic(dark: PSThemePaletteHex.infoDark, light: PSThemePaletteHex.infoLight)

    /// 供全屏暗色串流壳使用的固定深色前景色，避免浅色模式下文字对比度退化。
    static let darkCanvas = color(hex: PSThemePaletteHex.canvasDark)
    static let darkTextPrimary = color(hex: PSThemePaletteHex.textPrimaryDark)
    static let darkTextSecondary = color(hex: PSThemePaletteHex.textSecondaryDark)
    static let darkBrandAccent = color(hex: PSThemePaletteHex.brandAccentDark)
    static let darkSuccess = color(hex: PSThemePaletteHex.successDark)
    static let darkWarning = color(hex: PSThemePaletteHex.warningDark)
    static let darkDanger = color(hex: PSThemePaletteHex.dangerDark)

    static func color(hex: UInt32, alpha: Double = 1.0) -> Color {
        Color(uiColor: uiColor(hex: hex, alpha: alpha))
    }

    static func dynamic(
        dark: UInt32,
        light: UInt32,
        alphaDark: Double = 1.0,
        alphaLight: Double = 1.0
    ) -> Color {
        Color(uiColor: UIColor { traits in
            if traits.userInterfaceStyle == .dark {
                return uiColor(hex: dark, alpha: alphaDark)
            }
            return uiColor(hex: light, alpha: alphaLight)
        })
    }

    private static func uiColor(hex: UInt32, alpha: Double) -> UIColor {
        let r = CGFloat((hex >> 16) & 0xFF) / 255.0
        let g = CGFloat((hex >> 8) & 0xFF) / 255.0
        let b = CGFloat(hex & 0xFF) / 255.0
        return UIColor(red: r, green: g, blue: b, alpha: CGFloat(alpha))
    }
}

// MARK: - PlayStation 5 柔和连续曲率与 xbxrc 同系列空间节奏

enum PSLayoutPolicy: Sendable {
    /// PS5 硬件与系统控制中心的柔和连续曲率：10 / 14 / 18 / 24pt（主次按钮与标签使用全胶囊 Capsule）。
    static let badgeRadius: CGFloat = 10
    static let rowRadius: CGFloat = 14
    static let cardRadius: CGFloat = 18
    static let heroRadius: CGFloat = 24

    static let contentMaximumWidth: CGFloat = 1_040
    static let settingsMaximumWidth: CGFloat = 760
    static let pageInset: CGFloat = 24
    static let rowInset: CGFloat = 16
    static let sectionSpacing: CGFloat = 32
    static let groupSpacing: CGFloat = 12
    static let itemSpacing: CGFloat = 10
    static let settingsRowSpacing: CGFloat = 10
    static let settingsHintSpacing: CGFloat = 6
    static let settingsHintRowSpacing: CGFloat = 16

    static let compactWidthThreshold: CGFloat = 360
    static let secondarySidebarThreshold: CGFloat = 900
    static let secondarySidebarWidth: CGFloat = 220
    static let sideRailThreshold: CGFloat = 820
    static let sideRailWidth: CGFloat = 76
    static let readableDetailMaxWidth: CGFloat = 760

    static let floatingTabInset: CGFloat = 24
    static let floatingTabMaxWidth: CGFloat = 460
    static let floatingNavigationClearance: CGFloat = 88
    static func navigationBottomPadding(safeAreaInset: CGFloat) -> CGFloat {
        if safeAreaInset > 48 { return pageInset }
        return max(8, pageInset - max(0, safeAreaInset))
    }
}

enum PSControlMetrics: Sendable {
    static let minimumHitTarget: CGFloat = 44
    static let primaryButtonMinHeight: CGFloat = 44
    static let secondaryButtonMinHeight: CGFloat = 44
    static let consoleCardMinHeight: CGFloat = 74
    static let brandEmblemSize: CGFloat = 28
    static let brandEmblemSlotWidth: CGFloat = 40
    static let brandEmblemGap: CGFloat = 12
    static let lightbarWidth: CGFloat = 16
    static let lightbarHeight: CGFloat = 2.5
    static let connectedDotSize: CGFloat = 6
}

// MARK: - 紧凑统一排版体系（保持与 xbxrc 相同的视觉密度与比例）

enum PSTextStyle: Sendable {
    case hero
    case pageTitle
    case sectionTitle
    case headline
    case body
    case subheadline
    case caption

    func baseSize(compact: Bool) -> CGFloat {
        switch self {
        case .hero: return compact ? 22 : 24
        case .pageTitle: return compact ? 22 : 24
        case .sectionTitle: return compact ? 16 : 18
        case .headline: return compact ? 15 : 16
        case .body: return compact ? 13 : 14
        case .subheadline: return compact ? 12 : 13
        case .caption: return compact ? 11 : 12
        }
    }

    var relativeTextStyle: Font.TextStyle {
        switch self {
        case .hero: return .title
        case .pageTitle: return .title3
        case .sectionTitle: return .headline
        case .headline: return .headline
        case .body: return .body
        case .subheadline: return .subheadline
        case .caption: return .footnote
        }
    }
}

private struct PSCompactWidthKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PSShellOwnsCanvasKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PSIsPullRefreshingKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PSCanvasBoundsKey: EnvironmentKey {
    static let defaultValue: CGRect? = nil
}

private struct PSInGroupedSurfaceKey: EnvironmentKey {
    static let defaultValue = false
}

private struct PSUsesSideNavigationKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var psIsCompactWidth: Bool {
        get { self[PSCompactWidthKey.self] }
        set { self[PSCompactWidthKey.self] = newValue }
    }

    var psShellOwnsCanvas: Bool {
        get { self[PSShellOwnsCanvasKey.self] }
        set { self[PSShellOwnsCanvasKey.self] = newValue }
    }

    var psIsPullRefreshing: Bool {
        get { self[PSIsPullRefreshingKey.self] }
        set { self[PSIsPullRefreshingKey.self] = newValue }
    }

    var psCanvasBounds: CGRect? {
        get { self[PSCanvasBoundsKey.self] }
        set { self[PSCanvasBoundsKey.self] = newValue }
    }

    /// 位于 `PSSettingsGroup` 分组容器内时，单行控件自动隐藏自身外框与阴影，转为透明无框行。
    var psInGroupedSurface: Bool {
        get { self[PSInGroupedSurfaceKey.self] }
        set { self[PSInGroupedSurfaceKey.self] = newValue }
    }

    /// 宽屏 iPad 切换至左侧竖向主导航胶囊时置为 true，内容滚动区不再预留底部悬浮栏留白。
    var psUsesSideNavigation: Bool {
        get { self[PSUsesSideNavigationKey.self] }
        set { self[PSUsesSideNavigationKey.self] = newValue }
    }
}

private struct PSFontModifier: ViewModifier {
    @Environment(\.psIsCompactWidth) private var isCompact
    @ScaledMetric private var scaledSize: CGFloat

    let style: PSTextStyle
    let weight: Font.Weight
    let design: Font.Design
    let monospacedDigits: Bool

    init(
        style: PSTextStyle,
        weight: Font.Weight,
        design: Font.Design,
        monospacedDigits: Bool
    ) {
        self.style = style
        self.weight = weight
        self.design = design
        self.monospacedDigits = monospacedDigits
        _scaledSize = ScaledMetric(
            wrappedValue: style.baseSize(compact: false),
            relativeTo: style.relativeTextStyle
        )
    }

    func body(content: Content) -> some View {
        let ratio = isCompact ? (style.baseSize(compact: true) / style.baseSize(compact: false)) : 1.0
        let finalSize = max(10, scaledSize * ratio)
        let font = Font.system(size: finalSize, weight: weight, design: design)
        if monospacedDigits {
            content.font(font).monospacedDigit()
        } else {
            content.font(font)
        }
    }
}

extension View {
    func psFont(
        _ style: PSTextStyle,
        weight: Font.Weight = .regular,
        design: Font.Design = .default,
        monospacedDigits: Bool = false
    ) -> some View {
        modifier(
            PSFontModifier(
                style: style,
                weight: weight,
                design: design,
                monospacedDigits: monospacedDigits
            )
        )
    }
}

// MARK: - 连续三层 PlayStation 深蓝空间极光画布

struct PSThemeBackground: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.psCanvasBounds) private var canvasBounds

    var forceDark: Bool = false
    var canvasRegion: CGRect? = nil

    private var isDark: Bool {
        forceDark || colorScheme == .dark
    }

    var body: some View {
        GeometryReader { geometry in
            let localBounds = canvasRegion ?? geometry.frame(in: .global)
            let bounds = canvasBounds ?? localBounds
            ZStack {
                (forceDark ? PSThemePalette.darkCanvas : PSThemePalette.canvas)

                if !reduceTransparency {
                    // 极克制的深蓝底氛围光：保持底层画布深沉，让前景哑光内容卡片一眼分明。
                    ZStack {
                        RadialGradient(
                            colors: [
                                PSThemePalette.ambient.opacity(isDark ? 0.18 : 0.065),
                                .clear
                            ],
                            center: UnitPoint(x: 0.50, y: -0.04),
                            startRadius: 0,
                            endRadius: max(bounds.width * 0.72, bounds.height * 0.48)
                        )
                        RadialGradient(
                            colors: [
                                PSThemePalette.ambientAccent.opacity(isDark ? 0.055 : 0.032),
                                .clear
                            ],
                            center: UnitPoint(x: -0.08, y: 0.54),
                            startRadius: 0,
                            endRadius: max(bounds.width * 0.60, bounds.height * 0.46)
                        )
                        RadialGradient(
                            colors: [
                                PSThemePalette.ambientEdge.opacity(isDark ? 0.04 : 0.025),
                                .clear
                            ],
                            center: UnitPoint(x: 1.08, y: 0.66),
                            startRadius: 0,
                            endRadius: max(bounds.width * 0.58, bounds.height * 0.44)
                        )
                    }
                }
            }
            .frame(width: max(1, bounds.width), height: max(1, bounds.height))
            .offset(x: bounds.minX - localBounds.minX, y: bounds.minY - localBounds.minY)
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

struct PSThemeCanvasModifier: ViewModifier {
    @Environment(\.psShellOwnsCanvas) private var shellOwnsCanvas
    var forceDark: Bool = false

    func body(content: Content) -> some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .psFont(.body)
            .foregroundStyle(forceDark ? PSThemePalette.darkTextPrimary : PSThemePalette.textPrimary)
            .scrollContentBackground(.hidden)
            .background {
                if !shellOwnsCanvas || forceDark {
                    PSThemeBackground(forceDark: forceDark)
                }
            }
    }
}

extension View {
    func psThemeCanvas(forceDark: Bool = false) -> some View {
        modifier(PSThemeCanvasModifier(forceDark: forceDark))
    }
}

// MARK: - 去边框雾面玻璃表面 & PS5 聚光灯舞台 Hero（0.5pt 发丝微光，零硬描边）

private struct PSSurfaceModifier: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    let radius: CGFloat
    let prominent: Bool
    let forceDark: Bool

    private var isDark: Bool {
        forceDark || colorScheme == .dark
    }

    private var darkFillColors: [Color] {
        if reduceTransparency {
            return Array(repeating: PSThemePalette.color(hex: PSThemePaletteHex.glassTopDark), count: 2)
        }
        if prominent {
            return [
                PSThemePalette.color(hex: PSThemePaletteHex.glassTopDark, alpha: 0.96),
                PSThemePalette.color(hex: PSThemePaletteHex.panelDark, alpha: 0.94)
            ]
        }
        // 高可读哑光深灰蓝平面：与 #060911 深色画布拉开清晰明度阶梯，彻底避免内容与背景糊成一片。
        return [
            PSThemePalette.color(hex: PSThemePaletteHex.glassTopDark, alpha: 0.95),
            PSThemePalette.color(hex: 0x131C2E, alpha: 0.94)
        ]
    }

    private var lightFillColors: [Color] {
        if reduceTransparency {
            return Array(repeating: PSThemePalette.color(hex: PSThemePaletteHex.panelLight), count: 2)
        }
        return [
            PSThemePalette.color(hex: PSThemePaletteHex.glassTopLight, alpha: prominent ? 0.96 : 0.94),
            PSThemePalette.color(hex: PSThemePaletteHex.glassBottomLight, alpha: prominent ? 0.92 : 0.90)
        ]
    }

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background {
                shape
                    .fill(isDark && prominent && !reduceTransparency ? AnyShapeStyle(.regularMaterial) : AnyShapeStyle(.clear))
                    .environment(\.colorScheme, isDark ? .dark : .light)
                    .overlay {
                        shape.fill(
                            LinearGradient(
                                colors: isDark ? darkFillColors : lightFillColors,
                                startPoint: .topLeading,
                                endPoint: .bottomTrailing
                            )
                        )
                    }
                    .overlay {
                        // 暗色采用四周均匀 0.5pt 冷灰蓝发丝轮廓（不透明衰减消失），清晰界定卡片边界且零强反光。
                        shape.strokeBorder(
                            LinearGradient(
                                colors: isDark
                                    ? [
                                        PSThemePalette.color(hex: PSThemePaletteHex.borderDark, alpha: prominent ? 0.24 : 0.18),
                                        PSThemePalette.color(hex: PSThemePaletteHex.borderDark, alpha: prominent ? 0.16 : 0.12)
                                    ]
                                    : [
                                        Color.white.opacity(0.95),
                                        PSThemePalette.color(hex: PSThemePaletteHex.borderLight, alpha: 0.05)
                                    ],
                                startPoint: .top,
                                endPoint: .bottom
                            ),
                            lineWidth: 0.5
                        )
                    }
                    .shadow(
                        color: isDark
                            ? Color.black.opacity(prominent ? 0.30 : 0.18)
                            : PSThemePalette.color(hex: PSThemePaletteHex.lightShadowTint, alpha: prominent ? 0.07 : 0.04),
                        radius: prominent ? 14 : 8,
                        x: 0,
                        y: prominent ? 6 : 3
                    )
            }
    }
}
/// PS5 聚光灯舞台表面：不叠加第二层亮蓝框，靠右侧硬件背后的蓝宝石体积散射光与 0.5pt 顶部哑光反光塑造高端雕塑感。
private struct PSBrandHeroSurfaceModifier: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    let radius: CGFloat

    private var isDark: Bool { colorScheme == .dark }

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background {
                if !reduceTransparency {
                    ZStack {
                        // 主机舞台右侧克制蓝宝石聚光（烘托硬件主体，不过度泛光）
                        RadialGradient(
                            colors: [
                                PSThemePalette.ambientAccent.opacity(isDark ? 0.14 : 0.07),
                                PSThemePalette.ambientEdge.opacity(isDark ? 0.04 : 0.02),
                                .clear
                            ],
                            center: UnitPoint(x: 0.82, y: 0.44),
                            startRadius: 8,
                            endRadius: 260
                        )
                        // 左上极轻冷蓝环境反光
                        RadialGradient(
                            colors: [
                                PSThemePalette.ambient.opacity(isDark ? 0.12 : 0.04),
                                .clear
                            ],
                            center: UnitPoint(x: 0.08, y: 0.0),
                            startRadius: 0,
                            endRadius: 240
                        )
                    }
                    .clipShape(shape)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
            .psSurface(radius: radius)
    }
}

extension View {
    func psSurface(
        radius: CGFloat = PSLayoutPolicy.rowRadius,
        prominent: Bool = false,
        forceDark: Bool = false
    ) -> some View {
        modifier(PSSurfaceModifier(radius: radius, prominent: prominent, forceDark: forceDark))
    }

    func psBrandHeroSurface(radius: CGFloat = PSLayoutPolicy.heroRadius) -> some View {
        modifier(PSBrandHeroSurfaceModifier(radius: radius))
    }
}

// MARK: - 极净中性选中态底衬（0.5pt 微光边）

struct PSSelectionBackdrop: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    var cornerRadius: CGFloat? = nil

    var body: some View {
        Group {
            if let cornerRadius {
                let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                backdropContent(shape: shape)
            } else {
                backdropContent(shape: Capsule(style: .continuous))
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    @ViewBuilder
    private func backdropContent<S: InsettableShape>(shape: S) -> some View {
        Group {
            if reduceTransparency {
                shape.fill(PSThemePalette.filterSelection)
            } else {
                shape.fill(
                    colorScheme == .dark
                        ? Color.white.opacity(0.10)
                        : Color.black.opacity(0.055)
                )
            }
        }
        .overlay {
            shape.strokeBorder(
                colorScheme == .dark
                    ? Color.white.opacity(0.08)
                    : Color.black.opacity(0.04),
                lineWidth: 0.5
            )
        }
    }
}

// MARK: - PlayStation 5 标志性全胶囊按钮家族（去边框、靠材质与柔和投影区分层级）

struct PSPrimaryButtonStyle: ButtonStyle {
    var fullWidth: Bool = true
    var compact: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        let shape = Capsule(style: .continuous)
        configuration.label
            .psFont(.body, weight: .semibold)
            .foregroundStyle(PSThemePalette.onBrand)
            .padding(.horizontal, compact ? 18 : 24)
            .padding(.vertical, 10)
            .frame(
                minWidth: fullWidth ? nil : (compact ? 104 : 124),
                maxWidth: fullWidth ? .infinity : nil,
                minHeight: PSControlMetrics.primaryButtonMinHeight
            )
            .background {
                shape
                    .fill(
                        LinearGradient(
                            colors: configuration.isPressed
                                ? [PSThemePalette.brandPressed, PSThemePalette.brand]
                                : [PSThemePalette.brandPressed, PSThemePalette.brand],
                            startPoint: .top,
                            endPoint: .bottom
                        )
                    )
                    .opacity(configuration.isPressed ? 0.90 : 1.0)
                    .shadow(
                        color: PSThemePalette.brand.opacity(configuration.isPressed ? 0.18 : 0.34),
                        radius: configuration.isPressed ? 6 : 12,
                        x: 0,
                        y: configuration.isPressed ? 2 : 5
                    )
            }
            .scaleEffect(configuration.isPressed ? 0.98 : 1)
            .animation(.easeOut(duration: 0.14), value: configuration.isPressed)
    }
}

struct PSSecondaryButtonStyle: ButtonStyle {
    @Environment(\.colorScheme) private var colorScheme
    var fullWidth: Bool = false
    var forceDark: Bool = false

    private var isDark: Bool {
        forceDark || colorScheme == .dark
    }

    func makeBody(configuration: Configuration) -> some View {
        let shape = Capsule(style: .continuous)
        configuration.label
            .psFont(.subheadline, weight: .medium)
            .foregroundStyle(forceDark ? PSThemePalette.darkTextPrimary : PSThemePalette.textPrimary)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: PSControlMetrics.secondaryButtonMinHeight)
            .background {
                // 清晰柔和的胶囊按钮：暗色补充 0.5pt 发丝轮廓，在哑光卡片上边界可辨。
                shape
                    .fill(
                        isDark
                            ? Color.white.opacity(configuration.isPressed ? 0.18 : 0.11)
                            : PSThemePalette.color(hex: PSThemePaletteHex.borderLight, alpha: configuration.isPressed ? 0.12 : 0.065)
                    )
                    .overlay {
                        if isDark {
                            shape.strokeBorder(Color.white.opacity(0.10), lineWidth: 0.5)
                        }
                    }
            }
            .scaleEffect(configuration.isPressed ? 0.98 : 1)
            .animation(.easeOut(duration: 0.14), value: configuration.isPressed)
    }
}

struct PSDestructiveButtonStyle: ButtonStyle {
    var fullWidth: Bool = false
    var forceDark: Bool = false

    func makeBody(configuration: Configuration) -> some View {
        let fg = forceDark ? PSThemePalette.darkDanger : PSThemePalette.danger
        let shape = Capsule(style: .continuous)
        return configuration.label
            .psFont(.subheadline, weight: .semibold)
            .foregroundStyle(fg)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: PSControlMetrics.secondaryButtonMinHeight)
            .background {
                shape.fill(fg.opacity(configuration.isPressed ? 0.22 : 0.12))
            }
            .scaleEffect(configuration.isPressed ? 0.98 : 1)
            .animation(.easeOut(duration: 0.14), value: configuration.isPressed)
    }
}
