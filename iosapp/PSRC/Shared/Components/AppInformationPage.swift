import os
import SwiftUI

// MARK: - 线程安全的双语本地化辅助（支持应用内语言切换）

final class PSLocalizationRuntime: Sendable {
    static let shared = PSLocalizationRuntime()

    private let lock = OSAllocatedUnfairLock<String?>(initialState: nil)

    func setLanguageCode(_ code: String?) {
        lock.withLock { $0 = code }
    }

    func locale() -> Locale {
        let overrideCode = lock.withLock { $0 }
        if let overrideCode { return Locale(identifier: overrideCode) }
        return .autoupdatingCurrent
    }

    func bundle() -> Bundle {
        let overrideCode = lock.withLock { $0 }
        if let overrideCode,
           let path = Bundle.main.path(forResource: overrideCode, ofType: "lproj"),
           let localizedBundle = Bundle(path: path) {
            return localizedBundle
        }
        return .main
    }
}

func psLocalizedString(_ key: String) -> String {
    NSLocalizedString(key, bundle: PSLocalizationRuntime.shared.bundle(), comment: "")
}

func psLocalizedFormat(_ key: String, _ arguments: CVarArg...) -> String {
    let format = psLocalizedString(key)
    return String(format: format, locale: PSLocalizationRuntime.shared.locale(), arguments: arguments)
}

// MARK: - 滚动页面容器与悬浮底栏留白

extension View {
    func psFloatingNavigationClearance(_ extra: CGFloat = 0) -> some View {
        padding(.bottom, PSLayoutPolicy.floatingNavigationClearance + extra)
    }
}

struct PSPageScroll<Content: View>: View {
    @Environment(\.psShowsPrimaryNavigation) private var showsPrimaryNavigation
    var spacing: CGFloat = PSLayoutPolicy.sectionSpacing
    var maxWidth: CGFloat = PSLayoutPolicy.contentMaximumWidth
    var includesBottomClearance: Bool = true
    var usesLazyLayout: Bool = true
    var scrollResetTrigger: Int? = nil
    var refreshAction: (@MainActor () async -> Void)? = nil
    @ViewBuilder var content: () -> Content

    @State private var isPullRefreshing = false
    @State private var scrollPosition = ScrollPosition(edge: .top)
    var body: some View {
        Group {
            if let refreshAction {
                scrollBody
                    .refreshable {
                        isPullRefreshing = true
                        defer { isPullRefreshing = false }
                        await refreshAction()
                    }
            } else {
                scrollBody
            }
        }
        .environment(\.psIsPullRefreshing, isPullRefreshing)
        .scrollDismissesKeyboard(.interactively)
        .scrollContentBackground(.hidden)
        .scrollIndicators(.hidden)
        .contentMargins(
            .bottom,
            includesBottomClearance && showsPrimaryNavigation ? PSLayoutPolicy.floatingNavigationClearance : 0,
            for: .scrollContent
        )
    }

    private var scrollBody: some View {
        ScrollView {
            contentStack
            .padding(.horizontal, PSLayoutPolicy.pageInset)
            .padding(.top, 16)
            .padding(.bottom, PSLayoutPolicy.pageInset)
            .frame(maxWidth: maxWidth, alignment: .leading)
            .frame(maxWidth: .infinity)
        }
        .scrollPosition($scrollPosition)
        .onChange(of: scrollResetTrigger) { _, _ in
            // 切步骤或切筛选时显式回到顶部边缘，避免复用 UIScrollView 残留旧滚动偏移。
            scrollPosition.scrollTo(edge: .top)
        }
    }

    @ViewBuilder
    private var contentStack: some View {
        if usesLazyLayout {
            LazyVStack(alignment: .leading, spacing: spacing) { content() }
        } else {
            VStack(alignment: .leading, spacing: spacing) { content() }
        }
    }
}

// MARK: - 自适应流式折行布局（对齐 xbxrc AppWrappingLayout）

struct PSWrappingLayout: Layout {
    var spacing: CGFloat = 10
    var lineSpacing: CGFloat = 10

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var currentX: CGFloat = 0
        var currentY: CGFloat = 0
        var rowHeight: CGFloat = 0
        var usedWidth: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > 0 && currentX + size.width > maxWidth {
                currentX = 0
                currentY += rowHeight + lineSpacing
                rowHeight = 0
            }
            currentX += size.width
            usedWidth = max(usedWidth, currentX)
            currentX += spacing
            rowHeight = max(rowHeight, size.height)
        }

        return CGSize(width: proposal.width ?? usedWidth, height: currentY + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var currentX = bounds.minX
        var currentY = bounds.minY
        var rowHeight: CGFloat = 0

        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if currentX > bounds.minX && currentX + size.width > bounds.maxX {
                currentX = bounds.minX
                currentY += rowHeight + lineSpacing
                rowHeight = 0
            }
            subview.place(
                at: CGPoint(x: currentX, y: currentY),
                proposal: ProposedViewSize(width: min(size.width, bounds.width), height: size.height)
            )
            currentX += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}

// MARK: - 独立分组路由导航行（对齐 xbxrc AppNavigationRow，8pt 玻璃微表面）

struct PSNavigationRow: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let title: String
    var subtitle: String? = nil
    let systemImage: String
    var compact: Bool = false
    var showsSurface: Bool = true

    @ScaledMetric(relativeTo: .body) private var iconSize: CGFloat = 20

    private var displayedIconSize: CGFloat {
        min(26, max(18, iconSize))
    }

    var body: some View {
        let shouldDrawSurface = showsSurface && !inGroupedSurface
        HStack(spacing: 14) {
            Image(systemName: systemImage)
                .font(.system(size: displayedIconSize, weight: .regular))
                .foregroundStyle(PSThemePalette.icon)
                .frame(width: 24, alignment: .center)
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .psFont(.body, weight: .medium)
                    .foregroundStyle(PSThemePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Image(systemName: "chevron.right")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
                .accessibilityHidden(true)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, compact ? 10 : 12)
        .frame(maxWidth: .infinity, minHeight: compact ? 54 : 60, alignment: .leading)
        .contentShape(Rectangle())
        .background {
            if shouldDrawSurface {
                Color.clear.psSurface(radius: PSLayoutPolicy.cardRadius)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: - 顶部眉标与状态胶囊

struct PSEyebrow: View {
    let text: String
    var tint: Color = PSThemePalette.brandAccent

    var body: some View {
        Text(text.uppercased())
            .psFont(.caption, weight: .semibold)
            .tracking(0.8)
            .foregroundStyle(tint)
    }
}

enum PSStatusTone: Sendable {
    case success
    case warning
    case danger
    case info
    case neutral

    func foreground(forceDark: Bool = false) -> Color {
        switch self {
        case .success: return forceDark ? PSThemePalette.darkSuccess : PSThemePalette.success
        case .warning: return forceDark ? PSThemePalette.darkWarning : PSThemePalette.warning
        case .danger: return forceDark ? PSThemePalette.darkDanger : PSThemePalette.danger
        case .info: return forceDark ? PSThemePalette.darkBrandAccent : PSThemePalette.info
        case .neutral: return forceDark ? PSThemePalette.darkTextSecondary : PSThemePalette.textSecondary
        }
    }
}

struct PSStatusPill: View {
    let title: String
    let tone: PSStatusTone
    var icon: String? = nil
    var forceDark: Bool = false

    var body: some View {
        let fg = tone.foreground(forceDark: forceDark)
        HStack(spacing: 5) {
            if let icon {
                Image(systemName: icon)
                    .font(.system(size: 11, weight: .semibold))
            } else {
                Circle()
                    .fill(fg)
                    .frame(width: 6, height: 6)
            }
            Text(title)
                .psFont(.caption, weight: .semibold)
                .lineLimit(1)
        }
        .foregroundStyle(fg)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(fg.opacity(0.12), in: Capsule(style: .continuous))
    }
}

// MARK: - 工具栏 44×44 刷新按钮（与 .refreshable 协同去重）

struct PSRefreshButton: View {
    @Environment(\.psIsPullRefreshing) private var isPullRefreshing
    let isLoading: Bool
    var accessibilityLabelKey: String = "common.refresh"
    let action: () -> Void

    private var showsSpinner: Bool {
        isLoading && !isPullRefreshing
    }

    var body: some View {
        Button {
            guard !isLoading && !isPullRefreshing else { return }
            action()
        } label: {
            ZStack {
                if showsSpinner {
                    ProgressView()
                        .tint(PSThemePalette.brandAccent)
                        .controlSize(.small)
                } else {
                    Image(systemName: "arrow.clockwise")
                        .font(.system(size: 16, weight: .medium))
                        .foregroundStyle(PSThemePalette.textPrimary)
                }
            }
            .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isLoading || isPullRefreshing)
        .accessibilityLabel(psLocalizedString(accessibilityLabelKey))
    }
}
