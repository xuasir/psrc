import SwiftUI
import UIKit

// MARK: - 统一页面工具栏（对齐 xbxrc：单行 24pt 大标题 + 连续画布 + 边缘右滑返回）

enum PSPagePresentation: Sendable {
    case navigation
    case modal
}

struct PSPageToolbarModifier<Trailing: View>: ViewModifier {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.psNavigationExitGuard) private var exitGuard

    let title: String
    let showsBrand: Bool
    let showsBack: Bool
    let presentation: PSPagePresentation
    let onDismiss: (() -> Void)?
    let trailing: () -> Trailing

    func body(content: Content) -> some View {
        content
            .navigationTitle("")
            .navigationBarBackButtonHidden(true)
            .navigationBarTitleDisplayMode(.inline)
            .toolbarRole(.editor)
            .toolbarBackground(.hidden, for: .navigationBar)
            .containerBackground(for: .navigation) {
                PSThemeBackground()
            }
            .background {
                if !showsBrand && showsBack && presentation == .navigation {
                    PSNavigationBackGesture(onAttempt: exitGuard).frame(width: 0, height: 0)
                }
            }
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if showsBrand {
                        HStack(spacing: PSControlMetrics.brandEmblemGap) {
                            PSBrandEmblem(size: PSControlMetrics.brandEmblemSize)
                                .frame(width: PSControlMetrics.brandEmblemSlotWidth, height: 40, alignment: .center)
                                .accessibilityIdentifier("page-brand-logo")

                            Text(title)
                                .psFont(.pageTitle, weight: .semibold)
                                .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                                .foregroundStyle(PSThemePalette.textPrimary)
                                .lineLimit(1)
                                .minimumScaleFactor(0.75)
                                .accessibilityAddTraits(.isHeader)
                                .accessibilityIdentifier("current-page-title")
                        }
                        .frame(height: 44, alignment: .leading)
                        .fixedSize(horizontal: true, vertical: false)
                    } else if showsBack {
                        PSPageDismissButton(presentation: presentation) {
                            if let onDismiss { onDismiss() } else { dismiss() }
                        }
                        .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                    } else {
                        Text(title)
                            .psFont(.sectionTitle, weight: .semibold)
                            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                            .foregroundStyle(PSThemePalette.textPrimary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("current-page-title")
                    }
                }
                .sharedBackgroundVisibility(.hidden)

                if showsBack && !showsBrand {
                    ToolbarItem(placement: .principal) {
                        Text(title)
                            .psFont(.sectionTitle, weight: .semibold)
                            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                            .foregroundStyle(PSThemePalette.textPrimary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.65)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("current-page-title")
                    }
                    .sharedBackgroundVisibility(.hidden)
                }

                ToolbarItem(placement: .topBarTrailing) {
                    trailing()
                }
                .sharedBackgroundVisibility(.hidden)
            }
    }
}

/// 原生控件直接承接导航栏触摸事件，保持 SwiftUI 的 dismiss 与页面退出确认流程。
private struct PSPageDismissButton: UIViewRepresentable {
    let presentation: PSPagePresentation
    let action: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(action: action) }

    func makeUIView(context: Context) -> UIButton {
        let button = UIButton(type: .system)
        button.addTarget(context.coordinator, action: #selector(Coordinator.activate), for: .touchUpInside)
        return button
    }

    func updateUIView(_ button: UIButton, context: Context) {
        context.coordinator.action = action
        let isModal = presentation == .modal
        let configuration = UIImage.SymbolConfiguration(pointSize: 16, weight: .semibold)
        button.setImage(UIImage(systemName: isModal ? "xmark" : "chevron.left", withConfiguration: configuration), for: .normal)
        button.tintColor = UIColor(PSThemePalette.textPrimary)
        button.accessibilityLabel = psLocalizedString(isModal ? "common.close" : "common.back")
        button.accessibilityIdentifier = isModal ? "page-close-button" : "page-back-button"
    }

    @MainActor
    final class Coordinator: NSObject {
        var action: () -> Void
        init(action: @escaping () -> Void) { self.action = action }
        @objc func activate() { action() }
    }
}

/// 隐藏系统返回按钮后继续保留 UINavigationController 原生边缘右滑返回手势（对齐 xbxrc）。
private struct PSNavigationBackGesture: UIViewControllerRepresentable {
    let onAttempt: (@MainActor @Sendable () -> Bool)?
    func makeUIViewController(context: Context) -> BackGestureController {
        let controller = BackGestureController()
        controller.onAttempt = onAttempt
        return controller
    }

    func updateUIViewController(_ controller: BackGestureController, context: Context) {
        controller.onAttempt = onAttempt
        controller.installGesture()
    }

    final class BackGestureController: UIViewController, UIGestureRecognizerDelegate {
        var onAttempt: (@MainActor @Sendable () -> Bool)?
        private weak var activeNavigation: UINavigationController?
        private weak var previousDelegate: (any UIGestureRecognizerDelegate)?

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            installGesture()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            installGesture()
        }

        override func viewDidDisappear(_ animated: Bool) {
            super.viewDidDisappear(animated)
            if let gesture = activeNavigation?.interactivePopGestureRecognizer,
               gesture.delegate === self {
                gesture.delegate = previousDelegate
            }
        }

        func installGesture() {
            guard let navigation = findNavigationController(),
                  let gesture = navigation.interactivePopGestureRecognizer,
                  let top = navigation.topViewController,
                  view.isDescendant(of: top.view) else { return }
            // 转场中的旧页面也会更新，只允许栈顶页面接管返回手势。
            activeNavigation = navigation
            if gesture.delegate !== self {
                if let previous = gesture.delegate as? BackGestureController {
                    previousDelegate = previous.previousDelegate
                } else {
                    previousDelegate = gesture.delegate
                }
                gesture.delegate = self
            }
            gesture.isEnabled = navigation.viewControllers.count > 1
        }

        private func findNavigationController() -> UINavigationController? {
            var responder: UIResponder? = view
            while let current = responder {
                if let nav = current as? UINavigationController { return nav }
                responder = current.next
            }
            return nil
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let navigation = activeNavigation else { return false }
            guard navigation.viewControllers.count > 1 && navigation.transitionCoordinator == nil else { return false }
            return onAttempt?() ?? true
        }
    }
}

extension View {
    func psPageToolbar<Trailing: View>(
        title: String,
        showsBrand: Bool = false,
        showsBack: Bool = false,
        presentation: PSPagePresentation = .navigation,
        onDismiss: (() -> Void)? = nil,
        @ViewBuilder trailing: @escaping () -> Trailing
    ) -> some View {
        modifier(
            PSPageToolbarModifier(
                title: title,
                showsBrand: showsBrand,
                showsBack: showsBack,
                presentation: presentation,
                onDismiss: onDismiss,
                trailing: trailing
            )
        )
    }

    func psPageToolbar(
        title: String,
        showsBrand: Bool = false,
        showsBack: Bool = false,
        presentation: PSPagePresentation = .navigation,
        onDismiss: (() -> Void)? = nil
    ) -> some View {
        psPageToolbar(
            title: title,
            showsBrand: showsBrand,
            showsBack: showsBack,
            presentation: presentation,
            onDismiss: onDismiss
        ) {
            EmptyView()
        }
    }
}

// MARK: - 自适应二级导航（窄屏列表 / 宽屏 220pt 侧栏）

protocol PSSecondaryRoute: Hashable, Identifiable, CaseIterable, Sendable {
    var titleKey: String { get }
    var subtitleKey: String { get }
    var systemImage: String { get }
}

struct AdaptiveSectionNavigation<Route: PSSecondaryRoute, Header: View, WideHeader: View, Detail: View>: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.psShowsPrimaryNavigation) private var showsPrimaryNavigation

    let pageTitle: String
    let routes: [Route]
    @Binding var selectedRoute: Route
    var rootSection: AppSection = .settings
    var compactRows: Bool = false
    var routeGroups: [[Route]]? = nil
    var groupTitles: [String] = []
    var showsNarrowRouteList: Bool = true
    var externalRouteRequest: Binding<Route?> = .constant(nil)
    @ViewBuilder var header: () -> Header
    @ViewBuilder var wideHeader: () -> WideHeader
    @ViewBuilder var detail: (Route, Bool) -> Detail

    @State private var pushedPath: [Route] = []

    init(
        pageTitle: String,
        routes: [Route],
        selectedRoute: Binding<Route>,
        rootSection: AppSection = .settings,
        compactRows: Bool = false,
        routeGroups: [[Route]]? = nil,
        groupTitles: [String] = [],
        showsNarrowRouteList: Bool = true,
        externalRouteRequest: Binding<Route?> = .constant(nil),
        @ViewBuilder header: @escaping () -> Header,
        @ViewBuilder wideHeader: @escaping () -> WideHeader,
        @ViewBuilder detail: @escaping (Route, Bool) -> Detail
    ) {
        self.pageTitle = pageTitle
        self.routes = routes
        self._selectedRoute = selectedRoute
        self.rootSection = rootSection
        self.compactRows = compactRows
        self.routeGroups = routeGroups
        self.groupTitles = groupTitles
        self.showsNarrowRouteList = showsNarrowRouteList
        self.externalRouteRequest = externalRouteRequest
        self.header = header
        self.wideHeader = wideHeader
        self.detail = detail
    }

    var body: some View {
        GeometryReader { proxy in
            let isWide = proxy.size.width >= PSLayoutPolicy.secondarySidebarThreshold
                && !dynamicTypeSize.isAccessibilitySize
            NavigationStack(path: $pushedPath) {
                Group {
                    if isWide {
                        wideLayout
                    } else {
                        narrowLayout
                    }
                }
                .psPageToolbar(title: pageTitle, showsBrand: true)
                .psThemeCanvas()
                .navigationDestination(for: Route.self) { route in
                    detail(route, false)
                        .psPageToolbar(
                            title: psLocalizedString(route.titleKey),
                            showsBack: true,
                            presentation: .navigation
                        )
                        .psThemeCanvas()
                }
            }
            .preference(key: PSRootNavigationDepthKey.self, value: [rootSection: !pushedPath.isEmpty])
            .onChange(of: isWide) { _, nowWide in
                if nowWide, let top = pushedPath.last {
                    selectedRoute = top
                    pushedPath.removeAll()
                }
            }
            .onChange(of: externalRouteRequest.wrappedValue) { _, target in
                guard let target else { return }
                selectedRoute = target
                if !isWide {
                    pushedPath = [target]
                }
                externalRouteRequest.wrappedValue = nil
            }
        }
    }

    private var narrowLayout: some View {
        PSPageScroll(spacing: 22, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            header()

            if showsNarrowRouteList {
                if let routeGroups, routeGroups.count > 1 {
                    ForEach(Array(routeGroups.enumerated()), id: \.offset) { groupIndex, group in
                        VStack(alignment: .leading, spacing: 8) {
                            if groupTitles.indices.contains(groupIndex) {
                                Text(groupTitles[groupIndex])
                                    .psFont(.subheadline, weight: .semibold)
                                    .foregroundStyle(PSThemePalette.textSecondary)
                                    .padding(.horizontal, 4)
                                    .accessibilityAddTraits(.isHeader)
                            }
                            PSSettingsGroup {
                                ForEach(group) { route in
                                    routeRowButton(route)
                                }
                            }
                        }
                    }
                } else {
                    PSSettingsGroup {
                        ForEach(routes) { route in
                            routeRowButton(route)
                        }
                    }
                }
            }
        }
    }

    private func routeRowButton(_ route: Route) -> some View {
        Button {
            selectedRoute = route
            pushedPath = [route]
        } label: {
            PSNavigationRow(
                title: psLocalizedString(route.titleKey),
                subtitle: psLocalizedString(route.subtitleKey),
                systemImage: route.systemImage,
                compact: compactRows,
                showsSurface: false
            )
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("section-\(route.id)")
    }

    private var wideLayout: some View {
        HStack(alignment: .top, spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    wideHeader()

                    if let routeGroups, routeGroups.count > 1 {
                        VStack(alignment: .leading, spacing: 18) {
                            ForEach(Array(routeGroups.enumerated()), id: \.offset) { groupIndex, group in
                                VStack(alignment: .leading, spacing: 3) {
                                    if groupTitles.indices.contains(groupIndex) {
                                        Text(groupTitles[groupIndex])
                                            .psFont(.caption, weight: .semibold)
                                            .foregroundStyle(PSThemePalette.textSecondary.opacity(0.85))
                                            .padding(.horizontal, 12)
                                            .padding(.bottom, 3)
                                    }
                                    ForEach(group) { route in
                                        wideSidebarRow(route)
                                    }
                                }
                            }
                        }
                    } else {
                        VStack(spacing: 3) {
                            ForEach(routes) { route in
                                wideSidebarRow(route)
                            }
                        }
                    }
                }
                .padding(.horizontal, 14)
                .padding(.top, 16)
                .padding(.bottom, PSLayoutPolicy.pageInset)
            }
            .scrollIndicators(.hidden)
            .contentMargins(
                .bottom,
                showsPrimaryNavigation ? PSLayoutPolicy.floatingNavigationClearance : 0,
                for: .scrollContent
            )
            .frame(width: PSLayoutPolicy.secondarySidebarWidth)
            .accessibilityIdentifier("secondary-sidebar")
            .overlay(alignment: .trailing) {
                Rectangle()
                    .fill(PSThemePalette.border)
                    .frame(width: 0.5)
            }

            // 右侧主阅读区顶部补齐当前分类标题（对齐 PC .detail-title），建立清晰锚点。
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    Text(psLocalizedString(selectedRoute.titleKey))
                        .psFont(.sectionTitle, weight: .semibold)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, PSLayoutPolicy.pageInset)
                .padding(.top, 16)
                .padding(.bottom, 6)
                .frame(maxWidth: PSLayoutPolicy.readableDetailMaxWidth, alignment: .leading)
                .frame(maxWidth: .infinity)

                detail(selectedRoute, true)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func wideSidebarRow(_ route: Route) -> some View {
        let isSelected = route == selectedRoute
        return Button {
            selectedRoute = route
        } label: {
            HStack(spacing: 10) {
                Image(systemName: route.systemImage)
                    .font(.system(size: 14, weight: .medium))
                    .foregroundStyle(isSelected ? PSThemePalette.brandAccent : PSThemePalette.icon)
                    .frame(width: 20)
                Text(psLocalizedString(route.titleKey))
                    .psFont(.subheadline, weight: isSelected ? .semibold : .regular)
                    .foregroundStyle(isSelected ? PSThemePalette.textPrimary : PSThemePalette.textSecondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget - 2, alignment: .leading)
            .background {
                if isSelected {
                    PSSelectionBackdrop(cornerRadius: PSLayoutPolicy.badgeRadius)
                }
            }
            .overlay(alignment: .leading) {
                if isSelected {
                    // 对齐 PC .sidebar-tab.selected::after 左侧 3pt 冰蓝强调竖条
                    Capsule(style: .continuous)
                        .fill(PSThemePalette.brandAccent)
                        .frame(width: 3, height: 18)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier("section-\(route.id)")
    }
}

extension AdaptiveSectionNavigation where WideHeader == Header {
    init(
        pageTitle: String,
        routes: [Route],
        selectedRoute: Binding<Route>,
        rootSection: AppSection = .settings,
        compactRows: Bool = false,
        routeGroups: [[Route]]? = nil,
        groupTitles: [String] = [],
        showsNarrowRouteList: Bool = true,
        externalRouteRequest: Binding<Route?> = .constant(nil),
        @ViewBuilder header: @escaping () -> Header,
        @ViewBuilder detail: @escaping (Route, Bool) -> Detail
    ) {
        self.init(
            pageTitle: pageTitle,
            routes: routes,
            selectedRoute: selectedRoute,
            rootSection: rootSection,
            compactRows: compactRows,
            routeGroups: routeGroups,
            groupTitles: groupTitles,
            showsNarrowRouteList: showsNarrowRouteList,
            externalRouteRequest: externalRouteRequest,
            header: header,
            wideHeader: header,
            detail: detail
        )
    }
}

// MARK: - 标准化设置表单与控件家族（对齐 xbxrc 独立玻璃行与呼吸间距）

/// 分组轻表面容器（对齐 PC `.settings-list`）：外层统一一层哑光平面，内部子行透明无框并自动插入 0.5pt 发丝分隔线。
struct PSSettingsGroup<Content: View>: View {
    var dividerLeadingInset: CGFloat = PSLayoutPolicy.rowInset
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Group(subviews: content()) { subviews in
                ForEach(Array(subviews.enumerated()), id: \.offset) { index, subview in
                    if index > 0 {
                        Rectangle()
                            .fill(PSThemePalette.border)
                            .frame(height: 0.5)
                            .padding(.leading, dividerLeadingInset)
                            .accessibilityHidden(true)
                    }
                    subview
                }
            }
        }
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
        .environment(\.psInGroupedSurface, true)
    }
}

struct PSSettingsForm<Content: View>: View {
    var title: String? = nil
    var eyebrow: String? = nil
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title {
                Text(title)
                    .psFont(.subheadline, weight: .semibold)
                    .foregroundStyle(PSThemePalette.textSecondary)
                    .padding(.horizontal, 4)
                    .accessibilityAddTraits(.isHeader)
            } else if let eyebrow {
                PSEyebrow(text: eyebrow)
                    .padding(.horizontal, 4)
            }

            VStack(alignment: .leading, spacing: PSLayoutPolicy.settingsRowSpacing) {
                content()
            }
        }
    }
}

struct PSSettingsToggle: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    @Environment(\.psInteractionHaptics) private var interactionHaptics
    let title: String
    var subtitle: String? = nil
    var systemImage: String? = nil
    @Binding var isOn: Bool

    var body: some View {
        Button {
            isOn.toggle()
            if interactionHaptics { UISelectionFeedbackGenerator().selectionChanged() }
        } label: {
            HStack(alignment: .center, spacing: 12) {
                if let systemImage {
                    Image(systemName: systemImage)
                        .font(.system(size: 16, weight: .regular))
                        .foregroundStyle(PSThemePalette.icon)
                        .frame(width: 22)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .psFont(.body, weight: .regular)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    if let subtitle {
                        Text(subtitle)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 8)
                Toggle(isOn: $isOn) { EmptyView() }
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .tint(PSThemePalette.brandAccent)
                    .fixedSize()
                    .scaleEffect(0.84)
                    .frame(width: 44, height: 34)
                    .allowsHitTesting(false)
            }
            .padding(.horizontal, PSLayoutPolicy.rowInset)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
            .background {
                if !inGroupedSurface {
                    Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityRepresentation {
            Toggle(title, isOn: $isOn)
        }
    }
}

struct PSSettingsPicker<Option: Hashable & Identifiable>: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    @Environment(\.psInteractionHaptics) private var interactionHaptics
    let title: String
    var systemImage: String? = nil
    let options: [Option]
    @Binding var selection: Option
    let optionLabel: (Option) -> String

    var body: some View {
        Menu {
            ForEach(options) { option in
                Button {
                    if selection != option {
                        selection = option
                        if interactionHaptics { UISelectionFeedbackGenerator().selectionChanged() }
                    }
                } label: {
                    if option == selection {
                        Label(optionLabel(option), systemImage: "checkmark")
                    } else {
                        Text(optionLabel(option))
                    }
                }
            }
        } label: {
            HStack(spacing: 12) {
                if let systemImage {
                    Image(systemName: systemImage)
                        .font(.system(size: 16, weight: .regular))
                        .foregroundStyle(PSThemePalette.icon)
                        .frame(width: 22)
                }
                Text(title)
                    .psFont(.body, weight: .regular)
                    .foregroundStyle(PSThemePalette.textPrimary)

                Spacer(minLength: 12)
                HStack(spacing: 6) {
                    Text(optionLabel(selection))
                        .psFont(.caption, weight: .medium)
                        .foregroundStyle(PSThemePalette.textSecondary)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(PSThemePalette.textSecondary.opacity(0.85))
                }
            }
            .padding(.horizontal, PSLayoutPolicy.rowInset)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget)
            .background {
                if !inGroupedSurface {
                    Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

struct PSSettingsNavigationLink: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let title: String
    var subtitle: String? = nil
    var value: String? = nil
    var systemImage: String? = nil
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                if let systemImage {
                    Image(systemName: systemImage)
                        .font(.system(size: 16, weight: .regular))
                        .foregroundStyle(PSThemePalette.icon)
                        .frame(width: 22)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .psFont(.body, weight: .medium)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .multilineTextAlignment(.leading)
                    if let subtitle {
                        Text(subtitle)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                            .multilineTextAlignment(.leading)
                    }
                }

                Spacer(minLength: 8)

                if let value {
                    Text(value)
                        .psFont(.caption, weight: .medium)
                        .foregroundStyle(PSThemePalette.textSecondary)
                }

                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
            }
            .padding(.horizontal, PSLayoutPolicy.rowInset)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
            .background {
                if !inGroupedSurface {
                    Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

struct PSSettingsExternalLink: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let title: String
    var subtitle: String? = nil
    var systemImage: String? = nil
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                if let systemImage {
                    Image(systemName: systemImage)
                        .font(.system(size: 16, weight: .regular))
                        .foregroundStyle(PSThemePalette.icon)
                        .frame(width: 22)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .psFont(.body, weight: .medium)
                        .foregroundStyle(PSThemePalette.textPrimary)
                    if let subtitle {
                        Text(subtitle)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    }
                }

                Spacer(minLength: 8)

                Image(systemName: "arrow.up.right")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(PSThemePalette.brandAccent)
            }
            .padding(.horizontal, PSLayoutPolicy.rowInset)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
            .background {
                if !inGroupedSurface {
                    Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

enum PSSettingsActionRole: Sendable {
    case standard
    case destructive
}

struct PSSettingsActionButton: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let title: String
    var subtitle: String? = nil
    var systemImage: String? = nil
    var role: PSSettingsActionRole = .standard
    let action: () -> Void

    var body: some View {
        let fg = role == .destructive ? PSThemePalette.danger : PSThemePalette.brandAccent
        Button(action: action) {
            HStack(spacing: 12) {
                if let systemImage {
                    Image(systemName: systemImage)
                        .font(.system(size: 16, weight: .medium))
                        .foregroundStyle(fg)
                        .frame(width: 22)
                }

                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .psFont(.body, weight: .medium)
                        .foregroundStyle(fg)
                    if let subtitle {
                        Text(subtitle)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    }
                }

                Spacer(minLength: 0)
            }
            .padding(.horizontal, PSLayoutPolicy.rowInset)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
            .background {
                if !inGroupedSurface {
                    Color.clear
                        .psSurface(radius: PSLayoutPolicy.rowRadius)
                        .overlay {
                            if role == .destructive {
                                RoundedRectangle(cornerRadius: PSLayoutPolicy.rowRadius, style: .continuous)
                                    .fill(PSThemePalette.danger.opacity(0.06))
                            }
                        }
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

// MARK: - 事实信息行、分组与指标网格

struct PSSettingsFact: View {
    let label: String
    let value: String
    var monospacedDigits: Bool = false
    var valueTone: PSStatusTone? = nil

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(label)
                .psFont(.subheadline)
                .foregroundStyle(PSThemePalette.textSecondary)
            Spacer(minLength: 12)
            Text(value)
                .psFont(.subheadline, weight: .semibold, monospacedDigits: monospacedDigits)
                .foregroundStyle(valueTone?.foreground() ?? PSThemePalette.textPrimary)
                .multilineTextAlignment(.trailing)
        }
        .frame(minHeight: 28)
    }
}

struct PSFactGroup<Content: View>: View {
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(spacing: 8) {
            content()
        }
        .padding(14)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
    }
}

struct PSMetricItem: Identifiable, Sendable {
    let id: String
    let label: String
    let value: String
    let footnote: String?
    let tone: PSStatusTone

    init(
        id: String,
        label: String,
        value: String,
        footnote: String? = nil,
        tone: PSStatusTone = .neutral
    ) {
        self.id = id
        self.label = label
        self.value = value
        self.footnote = footnote
        self.tone = tone
    }
}

struct PSMetricGrid: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let items: [PSMetricItem]

    var body: some View {
        let columns: [GridItem] = dynamicTypeSize.isAccessibilitySize
            ? [GridItem(.flexible(), alignment: .topLeading)]
            : [GridItem(.adaptive(minimum: 136), spacing: 16, alignment: .topLeading)]

        LazyVGrid(columns: columns, alignment: .leading, spacing: 14) {
            ForEach(items) { item in
                VStack(alignment: .leading, spacing: 4) {
                    Text(item.value)
                        .psFont(.sectionTitle, weight: .semibold, monospacedDigits: true)
                        .foregroundStyle(item.tone == .neutral ? PSThemePalette.textPrimary : item.tone.foreground())
                        .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 1)
                        .minimumScaleFactor(dynamicTypeSize.isAccessibilitySize ? 1 : 0.8)
                    Text(item.label)
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                    if let footnote = item.footnote {
                        Text(footnote)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary.opacity(0.85))
                            .lineLimit(2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(16)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
    }
}

// MARK: - 行内说明修饰符（对齐 xbxrc AppInlineHint）

struct PSInlineHint: View {
    let text: String
    var identifier: String? = nil

    var body: some View {
        HStack(alignment: .top, spacing: 6) {
            Image(systemName: "info.circle")
                .font(.system(size: 12))
                .foregroundStyle(PSThemePalette.textSecondary)
                .padding(.top, 1.5)
                .accessibilityHidden(true)
            Text(text)
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, PSLayoutPolicy.rowInset)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityIdentifier(identifier ?? "")
    }
}

private struct PSSettingsHintModifier: ViewModifier {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let text: String
    let identifier: String?

    func body(content: Content) -> some View {
        VStack(alignment: .leading, spacing: inGroupedSurface ? 4 : PSLayoutPolicy.settingsHintSpacing) {
            content
            PSInlineHint(text: text, identifier: identifier)
        }
        .padding(.bottom, inGroupedSurface ? 10 : (PSLayoutPolicy.settingsHintRowSpacing - PSLayoutPolicy.settingsRowSpacing))
    }
}

extension View {
    func psSettingsHint(_ text: String, identifier: String? = nil) -> some View {
        modifier(PSSettingsHintModifier(text: text, identifier: identifier))
    }
}

// MARK: - 搜索栏与中性底槽分段筛选器（对齐 xbxrc）

struct PSContentSearch: View {
    let placeholder: String
    @Binding var text: String

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(PSThemePalette.icon)

            TextField(placeholder, text: $text)
                .psFont(.body)
                .foregroundStyle(PSThemePalette.textPrimary)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()

            if !text.isEmpty {
                Button {
                    text = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 15))
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .frame(width: 32, height: 32)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(psLocalizedString("common.clear"))
            }
        }
        .padding(.horizontal, 14)
        .frame(minHeight: PSControlMetrics.minimumHitTarget)
        .background {
            Capsule(style: .continuous)
                .fill(PSThemePalette.filterTrack.opacity(0.85))
                .overlay {
                    Capsule(style: .continuous)
                        .strokeBorder(PSThemePalette.border, lineWidth: 0.5)
                }
        }
    }
}

struct PSSegmentedFilter<Option: Hashable & Identifiable>: View {
    @Environment(\.psInteractionHaptics) private var interactionHaptics
    let options: [Option]
    @Binding var selection: Option
    let label: (Option) -> String

    var body: some View {
        HStack(spacing: 2) {
            ForEach(options) { option in
                let isSelected = option == selection
                Button {
                    if selection != option {
                        if interactionHaptics { UISelectionFeedbackGenerator().selectionChanged() }
                        withAnimation(.easeInOut(duration: 0.18)) {
                            selection = option
                        }
                    }
                } label: {
                    Text(label(option))
                        .psFont(.subheadline, weight: isSelected ? .semibold : .medium)
                        .foregroundStyle(isSelected ? PSThemePalette.textPrimary : PSThemePalette.textSecondary)
                        .lineLimit(1)
                        .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget - 4)
                        .padding(.horizontal, 8)
                        .background {
                            if isSelected {
                                PSSelectionBackdrop()
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(2)
        .frame(minHeight: PSControlMetrics.minimumHitTarget)
        .background {
            Capsule(style: .continuous)
                .fill(PSThemePalette.filterTrack.opacity(0.85))
                .overlay {
                    Capsule(style: .continuous)
                        .strokeBorder(PSThemePalette.border, lineWidth: 0.5)
                }
        }
    }
}

private struct PSNavigationExitGuardKey: EnvironmentKey {
    static let defaultValue: (@MainActor @Sendable () -> Bool)? = nil
}
private struct PSInteractionHapticsKey: EnvironmentKey {
    static let defaultValue: Bool = true
}
extension EnvironmentValues {
    var psNavigationExitGuard: (@MainActor @Sendable () -> Bool)? {
        get { self[PSNavigationExitGuardKey.self] }
        set { self[PSNavigationExitGuardKey.self] = newValue }
    }
    var psInteractionHaptics: Bool {
        get { self[PSInteractionHapticsKey.self] }
        set { self[PSInteractionHapticsKey.self] = newValue }
    }
}
struct PSStepperRow: View {
    @Environment(\.psInGroupedSurface) private var inGroupedSurface
    let title: String
    @Binding var value: Int
    let range: ClosedRange<Int>
    var step: Int = 1
    var unit: String = ""

    var body: some View {
        HStack(spacing: 12) {
            Text(title)
                .psFont(.body, weight: .regular)
                .foregroundStyle(PSThemePalette.textPrimary)

            Spacer(minLength: 8)

            Text(unit.isEmpty ? "\(value)" : "\(value) \(unit)")
                .psFont(.caption, weight: .semibold, monospacedDigits: true)
                .foregroundStyle(PSThemePalette.textSecondary)

            Stepper("", value: $value, in: range, step: step)
                .labelsHidden()
        }
        .padding(.horizontal, PSLayoutPolicy.rowInset)
        .padding(.vertical, 8)
        .frame(minHeight: PSControlMetrics.minimumHitTarget)
        .background {
            if !inGroupedSurface {
                Color.clear.psSurface(radius: PSLayoutPolicy.rowRadius)
            }
        }
    }
}
