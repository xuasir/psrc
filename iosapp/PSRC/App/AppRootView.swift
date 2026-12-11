import SwiftUI
import UIKit

enum AppSection: String, CaseIterable, Identifiable, Sendable {
    case hosts
    case profile
    case controller
    case settings

    var id: String { rawValue }

    var titleKey: String {
        switch self {
        case .hosts: return "tab.hosts"
        case .profile: return "tab.profile"
        case .controller: return "tab.controller"
        case .settings: return "tab.settings"
        }
    }

    var systemImage: String {
        switch self {
        case .hosts: return "playstation.logo"
        case .profile: return "person"
        case .controller: return "gamecontroller"
        case .settings: return "gearshape"
        }
    }

    var selectedSystemImage: String {
        switch self {
        case .hosts: return "playstation.logo"
        case .profile: return "person.fill"
        case .controller: return "gamecontroller.fill"
        case .settings: return "gearshape.fill"
        }
    }

    static func from(_ startup: PSStartupTab) -> AppSection {
        switch startup {
        case .hosts: return .hosts
        case .remote: return .profile
        case .controller: return .controller
        case .settings: return .settings
        }
    }
}

struct AppRootView: View {
    @Environment(\.scenePhase) private var scenePhase
    @Bindable var hostStore: PSRCHostStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore
    @Bindable var streamStore: PSRCStreamStore

    @State private var selectedSection: AppSection = .hosts
    @State private var requestedHostRoute: HostRoute?
    @State private var requestedSettingsRoute: SettingsSectionRoute?
    @State private var showsLaunchSplash: Bool = true
    @State private var hasAppliedInitialTab: Bool = false
    @State private var hasAttemptedAutoConnect: Bool = false
    var body: some View {
        ZStack {
            PSNavigationShell(
                selectedSection: $selectedSection,
                controllerConnected: controllerStore.hasPhysicalControllerConnected,
                hapticsEnabled: settingsStore.general.interactionHaptics
            ) { section in
                switch section {
                case .hosts:
                    HostListView(
                        hostStore: hostStore,
                        settingsStore: settingsStore,
                        controllerStore: controllerStore,
                        streamStore: streamStore,
                        requestedRoute: $requestedHostRoute
                    )
                case .profile:
                    PSNAccountView(
                        account: hostStore.accountStore,
                        streamerMode: settingsStore.general.streamerMode,
                        isModal: false,
                        pairedHostCount: hostStore.registeredHosts.count,
                        hiddenHostCount: hostStore.hiddenHosts.count,
                        linkedDevices: hostStore.accountLinkedDevices,
                        isSyncingDevices: hostStore.psnSyncStatus.isLoading,
                        onSyncDevices: { Task { await hostStore.refreshPSNRemoteHosts() } },
                        onOpenHostDetail: { hostID in
                            selectedSection = .hosts
                            requestedHostRoute = .detail(hostID)
                        },
                        onAddHost: { candidateID in
                            selectedSection = .hosts
                            requestedHostRoute = .add(candidateID)
                        },
                        onOpenConsolesManagement: {
                            selectedSection = .settings
                            requestedSettingsRoute = .consoles
                        }
                    )
                case .controller:
                    ControllerView(controllerStore: controllerStore)
                case .settings:
                    SettingsRootView(
                        settingsStore: settingsStore,
                        hostStore: hostStore,
                        streamStore: streamStore,
                        requestedRoute: $requestedSettingsRoute,
                        onOpenHostDetail: { hostID in
                            selectedSection = .hosts
                            requestedHostRoute = .detail(hostID)
                        }
                    )
                }
            }
            if showsLaunchSplash {
                LaunchExperienceView {
                    showsLaunchSplash = false
                    Task { await attemptAutoConnectIfNeeded() }
                }
                .zIndex(100)
            }
        }
        .environment(\.psAccountStore, hostStore.accountStore)
        .environment(\.psInteractionHaptics, settingsStore.general.interactionHaptics)
        .fullScreenCover(item: Binding(get: {
            hostStore.accountStore.browserRequest
        }, set: { value in
            if value == nil && hostStore.accountStore.browserRequest != nil {
                hostStore.accountStore.cancelAuthorization()
            }
        })) { request in
            PSNLoginBrowser(account: hostStore.accountStore, request: request)
        }
        .onChange(of: scenePhase) { _, phase in
            let state = phase == .active ? "active" : phase == .background ? "background" : "inactive"
            PSTrace.record("ios-app", "scenePhaseChanged", .lifecycle, ["phase": .string(state)], category: .state)
            if phase != .active { Task { await PSTrace.writer.flush() } }
        }
        .onChange(of: selectedSection) { _, section in
            PSTrace.record("ios-app", "sectionSelected", .frontend, ["section": .string(section.rawValue)], category: .decision)
        }
        .onChange(of: hostStore.accountStore.showsAccount) { _, shows in
            if shows {
                selectedSection = .profile
                hostStore.accountStore.showsAccount = false
            }
        }
        .onChange(of: hostStore.psnAccount.accountIDBase64) { _, _ in
            Task { await hostStore.accountDidChange() }
        }
        .fullScreenCover(isPresented: $streamStore.isPresentingSession) {
            StreamingSessionView(
                streamStore: streamStore,
                settingsStore: settingsStore,
                controllerStore: controllerStore
            )
        }
        .onAppear {
            if !hasAppliedInitialTab {
                hasAppliedInitialTab = true
                selectedSection = AppSection.from(settingsStore.general.startupTab)
            }
        }
        .task {
            await hostStore.loadInitialIfNeeded()
            await attemptAutoConnectIfNeeded()
        }
    }

    private func attemptAutoConnectIfNeeded() async {
        guard !showsLaunchSplash,
              !hasAttemptedAutoConnect,
              !streamStore.isPresentingSession,
              hostStore.accountStore.browserRequest == nil,
              hostStore.supportsStreaming,
              var target = hostStore.autoConnectCandidate else { return }
        hasAttemptedAutoConnect = true
        hostStore.selectedHostID = target.id
        target.loginPin = hostStore.consoleLoginPin(for: target.id)
        let psnAvailable = hostStore.accountStore.hasIdentity
        let profile = target.videoTarget(for: .automatic, psnAvailable: psnAvailable)
        await streamStore.startSession(
            for: target,
            videoConfig: settingsStore.videoConfig(for: profile),
            audioConfig: settingsStore.activeProfile.audioNetwork,
            preferredTouchMode: controllerStore.preferences.touchOverlayMode,
            accountStore: hostStore.accountStore,
            connectionRoute: .automatic,
            videoTarget: profile
        )
    }
}

// MARK: - 底部悬浮胶囊主导航

struct PSNavigationShell<Page: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    @Binding var selectedSection: AppSection
    let controllerConnected: Bool
    let hapticsEnabled: Bool
    @ViewBuilder var page: (AppSection) -> Page

    @State private var hiddenSections: [AppSection: Bool] = [:]
    @Namespace private var selectionNamespace

    var body: some View {
        GeometryReader { proxy in
            let globalFrame = proxy.frame(in: .global)
            let canvasBounds = CGRect(
                x: globalFrame.minX - proxy.safeAreaInsets.leading,
                y: globalFrame.minY - proxy.safeAreaInsets.top,
                width: proxy.size.width + proxy.safeAreaInsets.leading + proxy.safeAreaInsets.trailing,
                height: proxy.size.height + proxy.safeAreaInsets.top + proxy.safeAreaInsets.bottom
            )
            let isCompact = proxy.size.width < PSLayoutPolicy.compactWidthThreshold
            let showsPrimaryNavigation = hiddenSections[selectedSection] != true
            let bottomPadding = PSLayoutPolicy.navigationBottomPadding(
                safeAreaInset: proxy.safeAreaInsets.bottom
            )

            ZStack(alignment: .bottom) {
                tabContent

                if showsPrimaryNavigation {
                    floatingTabCapsule
                        .padding(.horizontal, PSLayoutPolicy.floatingTabInset)
                        .padding(.bottom, bottomPadding)
                        .frame(maxWidth: .infinity)
                }
            }
            .onPreferenceChange(PSRootNavigationDepthKey.self) { hiddenSections = $0 }
            .environment(\.psShellOwnsCanvas, true)
            .environment(\.psCanvasBounds, canvasBounds)
            .environment(\.psIsCompactWidth, isCompact)
            .environment(\.psShowsPrimaryNavigation, showsPrimaryNavigation)
            .background { PSThemeBackground() }
            .tint(PSThemePalette.brandAccent)
        }
    }

    private var tabContent: some View {
        TabView(selection: $selectedSection) {
            ForEach(AppSection.allCases) { section in
                page(section)
                    .background { PSThemeBackground() }
                    .tag(section)
                    .toolbar(.hidden, for: .tabBar)
            }
        }
        .tabViewStyle(.tabBarOnly)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var floatingTabCapsule: some View {
        HStack(spacing: 0) {
            ForEach(AppSection.allCases) { section in
                let isSelected = section == selectedSection
                Button {
                    select(section)
                } label: {
                    ZStack {
                        Image(systemName: isSelected ? section.selectedSystemImage : section.systemImage)
                            .font(.system(size: 20, weight: isSelected ? .semibold : .regular))
                            .foregroundStyle(isSelected ? PSThemePalette.brandAccent : PSThemePalette.icon)
                            .overlay(alignment: .topTrailing) {
                                if section == .controller && controllerConnected {
                                    Circle()
                                        .fill(PSThemePalette.success)
                                        .frame(
                                            width: PSControlMetrics.connectedDotSize,
                                            height: PSControlMetrics.connectedDotSize
                                        )
                                        .offset(x: 6, y: -3)
                                        .accessibilityHidden(true)
                                }
                            }
                    }
                    .frame(maxWidth: .infinity)
                    .frame(height: 48)
                    .background {
                        if isSelected {
                            PSSelectionBackdrop()
                                .matchedGeometryEffect(id: "ps-nav-selection", in: selectionNamespace)
                                .padding(.horizontal, 3)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(psLocalizedString(section.titleKey))
                .accessibilityAddTraits(isSelected ? .isSelected : [])
                .accessibilityIdentifier("tab-\(section.rawValue)")
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 8)
        .frame(maxWidth: PSLayoutPolicy.floatingTabMaxWidth)
        .animation(
            reduceMotion ? .easeInOut(duration: 0.16) : .smooth(duration: 0.28),
            value: selectedSection
        )
        .background { navCapsuleBackground }
        .overlay { navCapsuleBorder }
        .shadow(
            color: colorScheme == .dark
                ? Color.black.opacity(0.24)
                : PSThemePalette.color(hex: PSThemePaletteHex.lightShadowTint, alpha: 0.07),
            radius: 16,
            x: 0,
            y: 6
        )
    }

    @ViewBuilder
    private var navCapsuleBackground: some View {
        if reduceTransparency {
            Capsule(style: .continuous)
                .fill(PSThemePalette.panel)
        } else if colorScheme == .dark {
            // 暗色采用高辨识哑光深灰蓝胶囊，与深黑画布拉开清晰边界。
            Capsule(style: .continuous)
                .fill(PSThemePalette.color(hex: 0x1A253B, alpha: 0.96))
        } else {
            Capsule(style: .continuous)
                .fill(.ultraThinMaterial)
                .overlay {
                    Capsule(style: .continuous)
                        .fill(PSThemePalette.color(hex: PSThemePaletteHex.glassTopLight, alpha: 0.88))
                }
        }
    }

    private var navCapsuleBorder: some View {
        Capsule(style: .continuous)
            .strokeBorder(
                LinearGradient(
                    colors: colorScheme == .dark
                        ? [
                            PSThemePalette.color(hex: PSThemePaletteHex.borderDark, alpha: 0.24),
                            PSThemePalette.color(hex: PSThemePaletteHex.borderDark, alpha: 0.14)
                        ]
                        : [
                            Color.white.opacity(0.95),
                            PSThemePalette.color(hex: PSThemePaletteHex.borderLight, alpha: 0.06)
                        ],
                    startPoint: .top,
                    endPoint: .bottom
                ),
                lineWidth: 0.5
            )
    }
    private func select(_ section: AppSection) {
        guard selectedSection != section else { return }
        if hapticsEnabled {
            UISelectionFeedbackGenerator().selectionChanged()
        }
        var transaction = Transaction()
        transaction.animation = nil
        withTransaction(transaction) {
            selectedSection = section
        }
    }
}

struct PSRootNavigationDepthKey: PreferenceKey {
    static let defaultValue: [AppSection: Bool] = [:]
    static func reduce(value: inout [AppSection: Bool], nextValue: () -> [AppSection: Bool]) {
        value.merge(nextValue(), uniquingKeysWith: { $1 })
    }
}
