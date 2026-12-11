import SwiftUI

enum HostRoute: Hashable {
    case add(String?)
    case detail(String)
    case editInfo(String)
    case addresses(String)
    case pin(String)
}

struct HostListView: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Bindable var hostStore: PSRCHostStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore
    @Bindable var streamStore: PSRCStreamStore
    @Binding var requestedRoute: HostRoute?

    @State private var path: [HostRoute] = []
    @State private var dismissedLoginHint = false

    init(
        hostStore: PSRCHostStore,
        settingsStore: PSRCSettingsStore,
        controllerStore: PSRCControllerStore,
        streamStore: PSRCStreamStore,
        requestedRoute: Binding<HostRoute?> = .constant(nil)
    ) {
        self.hostStore = hostStore
        self.settingsStore = settingsStore
        self.controllerStore = controllerStore
        self.streamStore = streamStore
        _requestedRoute = requestedRoute
    }

    private var focalHost: PSConsoleHost? { hostStore.selectedHost }
    private var discoveredCount: Int { hostStore.unifiedDiscoveryCandidates.count }

    var body: some View {
        NavigationStack(path: $path) {
            GeometryReader { proxy in
                let isWide = proxy.size.width >= 660 && !dynamicTypeSize.isAccessibilitySize

                PSPageScroll(
                    spacing: 20,
                    maxWidth: isWide ? 940 : PSLayoutPolicy.readableDetailMaxWidth,
                    refreshAction: { await hostStore.refreshAllSources() }
                ) {
                    AppGroupedRequestState(items: [hostPSNRequestItem(hostStore)])

                    if !hostStore.accountStore.hasIdentity && !dismissedLoginHint {
                        HStack(alignment: .center, spacing: 10) {
                            Button { hostStore.accountStore.startAuthorization() } label: {
                                Label(psLocalizedString("account.recommendation"), systemImage: "person.crop.circle")
                                    .psFont(.subheadline)
                                    .foregroundStyle(PSThemePalette.brandAccent)
                                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            }
                            .buttonStyle(.plain)

                            Button { dismissedLoginHint = true } label: {
                                Image(systemName: "xmark")
                                    .font(.system(size: 13, weight: .semibold))
                                    .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                                    .foregroundStyle(PSThemePalette.textSecondary)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(psLocalizedString("common.close"))
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 2)
                        .psSurface(radius: PSLayoutPolicy.cardRadius)
                    }

                    // 冷启动尚无快照且加载中：展示几何匹配骨架屏（零 CLS）
                    if !hostStore.hasSnapshot && hostStore.isAnyDiscoveryLoading {
                        PSHostHeroSkeleton(width: proxy.size.width)
                    } else if hostStore.visibleHosts.isEmpty {
                        emptyHeroCard(isWide: isWide)
                    } else {
                        // 一体化焦点主机舞台：将产品图、眉标/状态与主次操作收进同一张 Hero 卡片
                        if let focal = focalHost {
                            focalHeroCard(for: focal, isWide: isWide)
                        }

                        if hostStore.visibleHosts.count > 1 {
                            // 窄屏保留下一张卡片的一角，提示可以横滑。
                            let reservedWidth = 2 * (PSLayoutPolicy.pageInset + PSLayoutPolicy.groupSpacing)
                            let cardWidth = min(320, max(0, proxy.size.width - reservedWidth))
                            PSSettingsForm(title: psLocalizedString("host.all_consoles")) {
                                ScrollView(.horizontal) {
                                    HStack(alignment: .top, spacing: PSLayoutPolicy.groupSpacing) {
                                        ForEach(hostStore.visibleHosts) { host in
                                            savedHostCard(host)
                                                .frame(width: cardWidth)
                                        }
                                    }
                                }
                                .scrollIndicators(.hidden)
                            }
                        }

                        // 唯一添加主机轻入口（合并新发现提示，消除右上角 + 重复按钮）
                        PSSettingsGroup {
                            PSSettingsNavigationLink(
                                title: psLocalizedString("host.add"),
                                subtitle: discoveredCount > 0
                                    ? psLocalizedFormat("host.discovered_count", discoveredCount)
                                    : psLocalizedString("host.discovery.tap_to_add"),
                                systemImage: "plus.circle"
                            ) {
                                path.append(.add(nil))
                            }
                            .accessibilityIdentifier("add-host")
                        }
                    }
                }
            }
            .psPageToolbar(title: psLocalizedString("tab.hosts"), showsBrand: true) {
                PSRefreshButton(isLoading: hostStore.isAnyDiscoveryLoading) {
                    Task { await hostStore.refreshAllSources() }
                }
            }
            .psThemeCanvas()
            .navigationDestination(for: HostRoute.self) { route in
                switch route {
                case .add(let id):
                    AddHostView(
                        hostStore: hostStore,
                        initialHostID: id,
                        streamerMode: settingsStore.general.streamerMode,
                        onOpenHost: { savedID in
                            hostStore.selectedHostID = savedID
                            path = [.detail(savedID)]
                        },
                        onPlayHost: { savedID in
                            hostStore.selectedHostID = savedID
                            path = []
                            if let host = hostStore.hosts.first(where: { $0.id == savedID }) {
                                startStreaming(host)
                            }
                        }
                    )
                case .detail(let id):
                    HostDetailView(
                        hostID: id,
                        hostStore: hostStore,
                        settingsStore: settingsStore,
                        controllerStore: controllerStore,
                        streamStore: streamStore,
                        onNavigate: { next in path.append(next) }
                    )
                case .editInfo(let id):
                    HostEditInfoSubpageView(hostID: id, hostStore: hostStore)
                case .addresses(let id):
                    HostAddressesSubpageView(
                        hostID: id,
                        hostStore: hostStore,
                        streamerMode: settingsStore.general.streamerMode
                    )
                case .pin(let id):
                    ConsolePinSubpageView(hostID: id, hostStore: hostStore, streamerMode: settingsStore.general.streamerMode)
                }
            }
        }
        .preference(key: PSRootNavigationDepthKey.self, value: [.hosts: !path.isEmpty])
        .onChange(of: requestedRoute) { _, target in
            guard let target else { return }
            path = [target]
            requestedRoute = nil
        }
        .task { await hostStore.loadInitialIfNeeded() }
    }

    @ViewBuilder
    private func emptyHeroCard(isWide: Bool) -> some View {
        let addTitle = discoveredCount > 0
            ? "\(psLocalizedString("host.add")) · \(psLocalizedFormat("host.discovered_count", discoveredCount))"
            : psLocalizedString("host.add")

        if isWide {
            HStack(alignment: .center, spacing: 28) {
                VStack(alignment: .leading, spacing: 14) {
                    PSEyebrow(text: "PLAYSTATION REMOTE PLAY")
                    Text(psLocalizedString("host.empty.title"))
                        .psFont(.hero, weight: .semibold)
                        .foregroundStyle(PSThemePalette.textPrimary)
                    Text(psLocalizedString("host.empty.detail"))
                        .psFont(.body)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Button { path.append(.add(nil)) } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "plus.circle")
                            Text(addTitle)
                        }
                    }
                    .buttonStyle(PSPrimaryButtonStyle(fullWidth: false))
                    .accessibilityIdentifier("add-host-empty")
                    .padding(.top, 4)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                Image("PS5Product")
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 260, maxHeight: 220)
                    .shadow(color: Color.black.opacity(0.22), radius: 14, x: 6, y: 10)
                    .accessibilityHidden(true)
            }
            .padding(28)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
        } else {
            VStack(alignment: .leading, spacing: 16) {
                Image("PS5Product")
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: .infinity)
                    .frame(height: 186)
                    .accessibilityHidden(true)
                Text(psLocalizedString("host.empty.title"))
                    .psFont(.sectionTitle, weight: .semibold)
                    .foregroundStyle(PSThemePalette.textPrimary)
                Text(psLocalizedString("host.empty.detail"))
                    .psFont(.body)
                    .foregroundStyle(PSThemePalette.textSecondary)
                Button { path.append(.add(nil)) } label: {
                    HStack(spacing: 8) {
                        Image(systemName: "plus.circle")
                        Text(addTitle)
                    }
                }
                .buttonStyle(PSPrimaryButtonStyle())
                .accessibilityIdentifier("add-host-empty")
            }
            .padding(20)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
        }
    }

    @ViewBuilder
    private func focalHeroCard(for focal: PSConsoleHost, isWide: Bool) -> some View {
        let primaryDisabled = streamStore.isPresentingSession
            || (focal.isRegistered && (!hostStore.supportsStreaming || !(focal.hasDirectRoute || focal.hasPSNRoute)))
        let routeSummary = psLocalizedString(focal.isRegistered ? "host.paired" : "host.pending_pairing")
            + " · " + psLocalizedString(focal.routeLabelKey(psnAvailable: hostStore.accountStore.hasIdentity))

        Group {
            if isWide {
                // iPad 宽屏对齐 PC 端 HostPanel Hero：左文+紧凑胶囊按钮，右大尺寸硬件舞台。
                HStack(alignment: .center, spacing: 28) {
                    VStack(alignment: .leading, spacing: 12) {
                        HStack(spacing: 12) {
                            PSEyebrow(text: focal.model.badgeText)
                            PSHostStatusBadge(powerState: focal.powerState, isRegistered: focal.isRegistered)
                        }

                        Text(PSRCHostStore.maskedName(focal.nickname, model: focal.model, enabled: settingsStore.general.streamerMode))
                            .psFont(.hero, weight: .semibold)
                            .foregroundStyle(PSThemePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)

                        Text(routeSummary)
                            .psFont(.subheadline)
                            .foregroundStyle(PSThemePalette.textSecondary)

                        if !settingsStore.general.streamerMode, let app = focal.runningAppName, !app.isEmpty {
                            Text(app)
                                .psFont(.caption)
                                .foregroundStyle(PSThemePalette.textSecondary)
                                .lineLimit(1)
                        }

                        HStack(spacing: 10) {
                            Button(primaryLabel(for: focal)) {
                                handlePrimaryAction(for: focal)
                            }
                            .buttonStyle(PSPrimaryButtonStyle(fullWidth: false))
                            .disabled(primaryDisabled)

                            Button {
                                path.append(.detail(focal.id))
                            } label: {
                                HStack(spacing: 4) {
                                    Text(psLocalizedString("host.details_action"))
                                    Image(systemName: "chevron.right")
                                        .font(.system(size: 11, weight: .semibold))
                                }
                            }
                            .buttonStyle(PSSecondaryButtonStyle())
                        }
                        .padding(.top, 8)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)

                    PSConsoleArtworkView(
                        model: focal.model,
                        powerState: focal.powerState,
                        isRegistered: focal.isRegistered,
                        compact: false,
                        showsShadow: true
                    )
                    .frame(width: 210, height: 220)
                }
                .padding(28)
            } else {
                // 手机端复刻空态卡片的舒展一体化节奏：产品图居中展示 + 眉标/徽章/标题 + 内聚主次按钮。
                VStack(alignment: .leading, spacing: 14) {
                    PSConsoleArtworkView(
                        model: focal.model,
                        powerState: focal.powerState,
                        isRegistered: focal.isRegistered,
                        compact: false,
                        showsShadow: true
                    )
                    .frame(maxWidth: .infinity)
                    .frame(height: 158)

                    HStack(spacing: 10) {
                        PSEyebrow(text: focal.model.badgeText)
                        Spacer(minLength: 8)
                        PSHostStatusBadge(powerState: focal.powerState, isRegistered: focal.isRegistered)
                    }

                    VStack(alignment: .leading, spacing: 4) {
                        Text(PSRCHostStore.maskedName(focal.nickname, model: focal.model, enabled: settingsStore.general.streamerMode))
                            .psFont(.hero, weight: .semibold)
                            .foregroundStyle(PSThemePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)

                        Text(routeSummary)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)

                        if !settingsStore.general.streamerMode, let app = focal.runningAppName, !app.isEmpty {
                            Text(app)
                                .psFont(.caption)
                                .foregroundStyle(PSThemePalette.textSecondary)
                                .lineLimit(1)
                        }
                    }

                    HStack(spacing: 10) {
                        Button(primaryLabel(for: focal)) {
                            handlePrimaryAction(for: focal)
                        }
                        .buttonStyle(PSPrimaryButtonStyle())
                        .disabled(primaryDisabled)

                        Button {
                            path.append(.detail(focal.id))
                        } label: {
                            HStack(spacing: 4) {
                                Text(psLocalizedString("host.details_action"))
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 11, weight: .semibold))
                            }
                        }
                        .buttonStyle(PSSecondaryButtonStyle())
                    }
                    .padding(.top, 2)
                }
                .padding(20)
            }
        }
        .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
    }

    private func savedHostCard(_ host: PSConsoleHost) -> some View {
        let isSelected = host.id == focalHost?.id
        return HStack(spacing: 8) {
            Button {
                hostStore.selectedHostID = host.id
            } label: {
                HostSummaryCard(
                    host: host,
                    isHero: false,
                    isSelected: isSelected,
                    showsChevron: false,
                    showsSurface: false,
                    streamerMode: settingsStore.general.streamerMode,
                    psnAvailable: hostStore.accountStore.hasIdentity
                )
            }
            .buttonStyle(.plain)

            NavigationLink(value: HostRoute.detail(host.id)) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(PSThemePalette.textSecondary.opacity(0.8))
                    .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(psLocalizedString("host.details_action"))
        }
        .padding(.trailing, 4)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
        .overlay {
            if isSelected {
                RoundedRectangle(cornerRadius: PSLayoutPolicy.cardRadius, style: .continuous)
                    .strokeBorder(PSThemePalette.brandAccent.opacity(0.38), lineWidth: 1)
                    .allowsHitTesting(false)
            }
        }
    }

    private func primaryLabel(for host: PSConsoleHost) -> String {
        if !host.isRegistered { return psLocalizedString("host.pair") }
        return psLocalizedString(host.primaryActionKind == .wakeAndConnect ? "host.wake_connect" : "host.connect")
    }

    private func handlePrimaryAction(for host: PSConsoleHost) {
        if !host.isRegistered {
            path.append(.add(host.id))
            return
        }
        startStreaming(host)
    }

    private func startStreaming(_ host: PSConsoleHost) {
        var target = host
        Task {
            target.loginPin = hostStore.consoleLoginPin(for: target.id)
            let connectionRoute: PSStreamConnectionRoute = .automatic
            let psnAvailable = hostStore.accountStore.hasIdentity
            let profile = target.videoTarget(for: connectionRoute, psnAvailable: psnAvailable)
            await streamStore.startSession(
                for: target,
                videoConfig: settingsStore.videoConfig(for: profile),
                audioConfig: settingsStore.activeProfile.audioNetwork,
                preferredTouchMode: controllerStore.preferences.touchOverlayMode,
                accountStore: hostStore.accountStore,
                connectionRoute: connectionRoute,
                videoTarget: profile
            )
        }
    }
}

@MainActor func hostPSNRequestItem(_ store: PSRCHostStore) -> AppRequestSourceItem {
    AppRequestSourceItem(id: "psn", title: "PSN", status: store.psnSyncStatus, silentLoading: true) {
        if store.accountStore.errorKey == "account.error.authorization" {
            store.accountStore.startAuthorization()
        } else {
            Task { await store.refreshPSNRemoteHosts() }
        }
    }
}
struct HostSummaryCard: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.psIsCompactWidth) private var isCompactWidth
    let host: PSConsoleHost
    var isHero: Bool = false
    var isSelected: Bool = false
    var showsChevron: Bool = true
    var showsSurface: Bool = true
    var streamerMode: Bool = false
    var psnAvailable: Bool = true

    private var powerDotColor: Color {
        if !host.isRegistered { return PSThemePalette.info }
        switch host.powerState {
        case .online: return PSThemePalette.success
        case .standby: return PSThemePalette.warning
        case .offline, .unknown: return PSThemePalette.textSecondary
        }
    }

    var body: some View {
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 14) {
                    HStack { artwork; Spacer(); if !isHero && showsChevron { chevron } }
                    facts
                }
            } else {
                HStack(alignment: .center, spacing: 16) {
                    if isHero {
                        facts
                        artwork
                    } else {
                        artwork
                        facts
                        if isSelected {
                            Circle()
                                .fill(PSThemePalette.brandAccent)
                                .frame(width: 7, height: 7)
                                .accessibilityHidden(true)
                        }
                        if showsChevron { chevron }
                    }
                }
            }
        }
        .padding(isHero ? (showsSurface ? 22 : 0) : 16)
        .background {
            if showsSurface {
                if isHero {
                    Color.clear.psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
                } else {
                    Color.clear.psSurface(radius: PSLayoutPolicy.cardRadius)
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var artwork: some View {
        PSConsoleArtworkView(
            model: host.model,
            powerState: host.powerState,
            isRegistered: host.isRegistered,
            compact: !isHero || isCompactWidth,
            showsShadow: isHero
        )
        .frame(
            width: isHero && !isCompactWidth ? 112 : 56,
            height: isHero && !isCompactWidth ? 142 : 76
        )
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
            .accessibilityHidden(true)
    }

    private var facts: some View {
        VStack(alignment: .leading, spacing: 5) {
            if isHero {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 10) { modelAndStatus }
                        .fixedSize(horizontal: true, vertical: false)
                    VStack(alignment: .leading, spacing: 5) { modelAndStatus }
                }
            } else {
                Text(host.model.badgeText)
                    .psFont(.caption, weight: .medium)
                    .tracking(0.5)
                    .foregroundStyle(PSThemePalette.textSecondary)
            }

            Text(PSRCHostStore.maskedName(host.nickname, model: host.model, enabled: streamerMode))
                .psFont(isHero ? .hero : .headline, weight: .semibold)
                .foregroundStyle(PSThemePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            if !isHero {
                HStack(spacing: 6) {
                    Circle()
                        .fill(powerDotColor)
                        .frame(width: 6, height: 6)
                        .accessibilityHidden(true)
                    Text(psLocalizedString(host.powerState.localizationKey))
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                }
            }

            if !streamerMode, let app = host.runningAppName, !app.isEmpty {
                Text(app)
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.textSecondary)
                    .lineLimit(1)
            }

            if isHero {
                if host.isRegistered {
                    Text(psLocalizedString("host.paired"))
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                }
            } else {
                Text(psLocalizedString(host.isRegistered ? "host.paired" : "host.pending_pairing") + " · " + psLocalizedString(host.routeLabelKey(psnAvailable: psnAvailable)))
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.textSecondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var modelAndStatus: some View {
        Group {
            PSEyebrow(text: host.model.badgeText)
            PSHostStatusBadge(powerState: host.powerState, isRegistered: host.isRegistered)
        }
    }
}

private enum PSHostRouteChoice: String, Identifiable, Hashable {
    case automatic
    case direct
    case psn
    var id: String { rawValue }

    var label: String {
        switch self {
        case .automatic: psLocalizedString("host.route.automatic")
        case .direct: psLocalizedString("host.route.direct")
        case .psn: "PSN"
        }
    }

    var connectionRoute: PSStreamConnectionRoute {
        switch self {
        case .automatic: .automatic
        case .direct: .direct
        case .psn: .psn
        }
    }
}

private struct PSDirectAddressChoice: Identifiable, Hashable {
    var id: String { value }
    let value: String
    let label: String
}

/// 主机、串流设置与连接操作共用一张卡片，管理入口留在下方。
struct HostDetailView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.psIsCompactWidth) private var isCompactWidth
    let hostID: String
    @Bindable var hostStore: PSRCHostStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore
    @Bindable var streamStore: PSRCStreamStore
    let onNavigate: (HostRoute) -> Void

    @State private var confirmsDeletion = false
    @State private var routeChoice: PSHostRouteChoice = .automatic
    @State private var selectedDirectAddress: String = ""

    private var host: PSConsoleHost? { hostStore.hosts.first { $0.id == hostID } }

    private func directChoices(for host: PSConsoleHost) -> [PSDirectAddressChoice] {
        var list: [String] = []
        for candidate in [host.lanAddress, host.ipAddress].compactMap({ $0 }) + (host.directAddresses ?? []) {
            let trimmed = candidate.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty && !list.contains(trimmed) { list.append(trimmed) }
        }
        return list.map { addr in
            let prefix = addr == host.lanAddress ? psLocalizedString("host.route.lan") + " · " : ""
            return PSDirectAddressChoice(value: addr, label: prefix + masked(addr))
        }
    }

    var body: some View {
        PSPageScroll(spacing: 22, maxWidth: PSLayoutPolicy.readableDetailMaxWidth, includesBottomClearance: false) {
            if let host {
                let addresses = directChoices(for: host)
                connectionCard(for: host, addresses: addresses)

                // 管理与维护：收进分组轻容器（常规维护与危险操作分层）
                PSSettingsForm(title: psLocalizedString("host.management")) {
                    PSSettingsGroup {
                        PSSettingsNavigationLink(
                            title: psLocalizedString("host.edit_info.title"),
                            subtitle: PSRCHostStore.maskedName(host.nickname, model: host.model, enabled: settingsStore.general.streamerMode),
                            systemImage: "pencil"
                        ) {
                            onNavigate(.editInfo(hostID))
                        }

                        PSSettingsNavigationLink(
                            title: psLocalizedString("host.addresses.title"),
                            subtitle: psLocalizedFormat("host.addresses.count_format", addresses.count),
                            systemImage: "network"
                        ) {
                            onNavigate(.addresses(hostID))
                        }

                        if host.isRegistered {
                            PSSettingsNavigationLink(
                                title: psLocalizedString("hosts.action.update_pin"),
                                systemImage: "key"
                            ) {
                                onNavigate(.pin(hostID))
                            }
                            PSSettingsNavigationLink(
                                title: psLocalizedString("host.pair.retry"),
                                systemImage: "arrow.triangle.2.circlepath"
                            ) {
                                onNavigate(.add(hostID))
                            }
                        }
                    }

                    PSSettingsGroup {
                        PSSettingsActionButton(title: psLocalizedString("hosts.action.hide"), systemImage: "eye.slash") {
                            hostStore.hideHost(id: hostID)
                            dismiss()
                        }
                        PSSettingsActionButton(title: psLocalizedString("hosts.action.delete"), systemImage: "trash", role: .destructive) {
                            confirmsDeletion = true
                        }
                    }
                }

                if let error = hostStore.operationErrorKey {
                    Text(psLocalizedString(error))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.danger)
                }
            }
        }
        .psPageToolbar(title: host.map { PSRCHostStore.maskedName($0.nickname, model: $0.model, enabled: settingsStore.general.streamerMode) } ?? psLocalizedString("tab.hosts"), showsBack: true)
        .psThemeCanvas()
        .confirmationDialog(psLocalizedString("hosts.delete.confirm_title"), isPresented: $confirmsDeletion, titleVisibility: .visible) {
            Button(psLocalizedString("hosts.action.delete"), role: .destructive) {
                hostStore.deleteHost(id: hostID)
                if !hostStore.hosts.contains(where: { $0.id == hostID }) { dismiss() }
            }
        } message: {
            Text(psLocalizedString("host.delete_help"))
        }
    }

    private func connectionCard(for host: PSConsoleHost, addresses: [PSDirectAddressChoice]) -> some View {
        let availableRoutes: [PSHostRouteChoice] = [.automatic]
            + (host.hasDirectRoute ? [.direct] : [])
            + (host.hasPSNRoute ? [.psn] : [])
        let selection = Binding(
            get: { availableRoutes.contains(routeChoice) ? routeChoice : .automatic },
            set: { routeChoice = $0 }
        )
        let route = selection.wrappedValue.connectionRoute
        let hasRoute = host.hasDirectRoute || host.hasPSNRoute
        let psnAvailable = hostStore.accountStore.hasIdentity
        let usesPSN = hasRoute && route.usesPSN(for: host, psnAvailable: psnAvailable)
        let needsPSNLogin = usesPSN && !psnAvailable
        let address = addresses.first { $0.value == selectedDirectAddress }
            ?? addresses.first { $0.value == host.preferredDirectAddress }
            ?? addresses.first
        let profile = host.videoTarget(
            for: route,
            directAddress: route == .direct ? address?.value : nil,
            psnAvailable: psnAvailable
        )
        let video = settingsStore.videoConfig(for: profile)
        return VStack(alignment: .leading, spacing: 12) {
            HostSummaryCard(
                host: host,
                isHero: true,
                showsSurface: false,
                streamerMode: settingsStore.general.streamerMode
            )

            Rectangle()
                .fill(PSThemePalette.border)
                .frame(height: 0.5)
                .accessibilityHidden(true)

            if availableRoutes.count > 1 {
                if isCompactWidth || dynamicTypeSize.isAccessibilitySize {
                    PSSettingsPicker(
                        title: psLocalizedString("host.connection_methods"),
                        options: availableRoutes,
                        selection: selection,
                        optionLabel: \.label
                    )
                } else {
                    PSSegmentedFilter(options: availableRoutes, selection: selection, label: \.label)
                }
            }

            VStack(spacing: 2) {
                if usesPSN {
                    let accountMatches = (host.psnAccountID ?? host.pairingAccountID) == hostStore.psnAccount.accountIDBase64
                    let statusKey = needsPSNLogin ? "remote.status.signed_out" : (accountMatches ? "host.identified" : "host.pending_identification")
                    PSSettingsFact(label: "PSN", value: psLocalizedString(statusKey))
                } else {
                    if route == .direct, let address, addresses.count > 1 {
                        PSSettingsPicker(
                            title: psLocalizedString("host.address"),
                            options: addresses,
                            selection: Binding(
                                get: { addresses.first { $0.value == selectedDirectAddress } ?? address },
                                set: { selectedDirectAddress = $0.value }
                            ),
                            optionLabel: \.label
                        )
                    } else if let currentAddress = route == .direct ? address?.value : host.resolvedDirectAddress(preferLAN: host.hasFreshLAN) {
                        PSSettingsFact(label: psLocalizedString("host.address"), value: masked(currentAddress), monospacedDigits: true)
                    }
                    if host.hasFreshLAN {
                        PSSettingsFact(
                            label: psLocalizedString("host.last_seen"),
                            value: host.lastSeenAt.formatted(date: .omitted, time: .shortened),
                            monospacedDigits: true
                        )
                    }
                }
            }

            if host.isRegistered && hasRoute && hostStore.supportsStreaming {
                streamSummary(video, profile: profile)
            }

            if !host.isRegistered {
                Button(psLocalizedString("host.pair")) { onNavigate(.add(hostID)) }
                    .buttonStyle(PSPrimaryButtonStyle())
            } else if needsPSNLogin && hostStore.supportsStreaming {
                Button(psLocalizedString("account.sign_in")) { hostStore.accountStore.startAuthorization() }
                    .buttonStyle(PSPrimaryButtonStyle())
            } else {
                let wakesHost = !usesPSN && host.primaryActionKind == .wakeAndConnect
                Button(psLocalizedString(wakesHost ? "host.wake_connect" : "host.connect")) {
                    connect(host, route: route, address: address?.value, video: video, targetProfile: profile)
                }
                .buttonStyle(PSPrimaryButtonStyle())
                .disabled(streamStore.isPresentingSession || !hostStore.supportsStreaming || !hasRoute)
            }

            if let hint = connectionHintKey(for: host, hasRoute: hasRoute, usesPSN: usesPSN, needsPSNLogin: needsPSNLogin) {
                PSInlineHint(text: psLocalizedString(hint))
            }
        }
        .padding(20)
        .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
    }

    private func streamSummary(_ video: PSVideoTargetConfig, profile: PSStreamTargetProfile) -> some View {
        let audioOnly = settingsStore.activeProfile.audioNetwork.avMode == .audioOnly
        let profileName: String = switch profile {
        case .ps5: "PS5"
        case .ps4: "PS4"
        case .local: psLocalizedString("settings.video.target.local")
        }
        let bitrate = video.bitrateMbps.formatted(.number.precision(.fractionLength(0...1)))
        let summary = "\(profileName) · \(video.resolution.rawValue) · \(video.fps.rawValue) FPS · \(video.codec.rawValue) · \(bitrate) Mbps"
        return VStack(alignment: .leading, spacing: 4) {
            Text(psLocalizedString("host.stream_settings"))
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.textSecondary)
            Text(verbatim: audioOnly ? psLocalizedString("audio.mode.audio_only") : summary)
                .psFont(.subheadline, weight: .semibold, monospacedDigits: true)
                .foregroundStyle(PSThemePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    private func connectionHintKey(for host: PSConsoleHost, hasRoute: Bool, usesPSN: Bool, needsPSNLogin: Bool) -> String? {
        guard host.isRegistered else { return nil }
        if !hostStore.supportsStreaming { return "host.streaming_pending" }
        if !hasRoute {
            return host.psnRemotePlayEnabled == false && host.psnDUID != nil
                ? "host.remote.enable_remote_play"
                : "host.addresses.empty"
        }
        if needsPSNLogin { return nil }
        if usesPSN && !host.model.isPS5Family { return "host.remote.primary_ps4" }
        return host.powerState == .standby ? "host.rest_mode_help" : nil
    }

    private func masked(_ value: String) -> String {
        PSRCHostStore.maskSensitive(value, enabled: settingsStore.general.streamerMode)
    }

    private func connect(_ host: PSConsoleHost, route: PSStreamConnectionRoute, address: String?, video: PSVideoTargetConfig, targetProfile: PSStreamTargetProfile) {
        var target = host
        if route == .direct, let address { target.ipAddress = address }
        Task {
            target.loginPin = hostStore.consoleLoginPin(for: target.id)
            await streamStore.startSession(
                for: target,
                videoConfig: video,
                audioConfig: settingsStore.activeProfile.audioNetwork,
                preferredTouchMode: controllerStore.preferences.touchOverlayMode,
                accountStore: hostStore.accountStore,
                connectionRoute: route,
                videoTarget: targetProfile
            )
        }
    }
}
