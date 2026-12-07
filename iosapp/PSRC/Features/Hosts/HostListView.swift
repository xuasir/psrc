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
                    // 首页隐藏局域网扫描不可用错误（蜂窝/异地环境下属常态），仅保留 PSN 等异常恢复；局域网排障留在添加向导内。
                    AppGroupedRequestState(items: hostRequestItems(hostStore, includeLANFailure: false))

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

                        // 多台已保存主机：宽屏双列网格，窄屏单列，右侧箭头收进整卡内部
                        if hostStore.visibleHosts.count > 1 {
                            PSSettingsForm(title: psLocalizedString("host.all_consoles")) {
                                if isWide {
                                    let columns = [
                                        GridItem(.flexible(), spacing: 14),
                                        GridItem(.flexible(), spacing: 14)
                                    ]
                                    LazyVGrid(columns: columns, spacing: 14) {
                                        ForEach(hostStore.visibleHosts) { host in
                                            savedHostRow(host)
                                        }
                                    }
                                } else {
                                    VStack(spacing: 12) {
                                        ForEach(hostStore.visibleHosts) { host in
                                            savedHostRow(host)
                                        }
                                    }
                                }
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
            + " · " + psLocalizedString(focal.routeLabelKey)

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

    private func savedHostRow(_ host: PSConsoleHost) -> some View {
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
                    streamerMode: settingsStore.general.streamerMode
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
            await streamStore.startSession(
                for: target,
                videoConfig: settingsStore.videoConfig(for: target.videoTarget),
                audioConfig: settingsStore.activeProfile.audioNetwork,
                preferredTouchMode: controllerStore.preferences.touchOverlayMode,
                accountStore: hostStore.accountStore,
                connectionRoute: connectionRoute
            )
        }
    }
}

@MainActor func hostRequestItems(
    _ store: PSRCHostStore,
    includeLANFailure: Bool = true,
    recovery: (@MainActor @Sendable (String) -> Void)? = nil
) -> [AppRequestSourceItem] {
    var items: [AppRequestSourceItem] = []
    if includeLANFailure {
        items.append(
            AppRequestSourceItem(id: "lan", title: psLocalizedString("host.route.lan"), status: store.lanDiscoveryStatus, silentLoading: true, action: {
                if let recovery { recovery("lan") }
                else { Task { await store.refreshLANDiscovery() } }
            })
        )
    }
    items.append(
        AppRequestSourceItem(id: "psn", title: "PSN", status: store.psnSyncStatus, silentLoading: true, action: {
            if let recovery { recovery("psn"); return }
            if store.accountStore.errorKey == "account.error.authorization" { store.accountStore.startAuthorization() }
            else { Task { await store.refreshPSNRemoteHosts() } }
        })
    )
    return items
}
struct HostSummaryCard: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    let host: PSConsoleHost
    var isHero: Bool = false
    var isSelected: Bool = false
    var showsChevron: Bool = true
    var showsSurface: Bool = true
    var streamerMode: Bool = false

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
        .padding(isHero ? 22 : 16)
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
            compact: !isHero,
            showsShadow: isHero
        )
        .frame(width: isHero ? 112 : 56, height: isHero ? 142 : 76)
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
                HStack(spacing: 10) {
                    PSEyebrow(text: host.model.badgeText)
                    PSHostStatusBadge(powerState: host.powerState, isRegistered: host.isRegistered)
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

            Text(psLocalizedString(host.isRegistered ? "host.paired" : "host.pending_pairing") + " · " + psLocalizedString(host.routeLabelKey))
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.textSecondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private enum PSHostRouteChoice: String, Identifiable, Hashable {
    case automatic
    case direct
    case psn
    var id: String { rawValue }
}

private struct PSDirectAddressChoice: Identifiable, Hashable {
    var id: String { value }
    let value: String
    let label: String
}

/// 主机详情子页：只读舞台 + 胶囊分段连接方式 + 状态事实卡 + 独立管理子页入口（零平铺输入框、零 PIN 弹窗）。
struct HostDetailView: View {
    @Environment(\.dismiss) private var dismiss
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
                let availableRoutes: [PSHostRouteChoice] = {
                    var result: [PSHostRouteChoice] = [.automatic]
                    if host.hasDirectRoute { result.append(.direct) }
                    if host.hasPSNRoute { result.append(.psn) }
                    return result
                }()
                let addresses = directChoices(for: host)

                // 一体化详情舞台：硬件信息 + 连接方式分段 + 主操作收进同一张 Hero 卡片
                VStack(alignment: .leading, spacing: 16) {
                    HostSummaryCard(
                        host: host,
                        isHero: true,
                        showsSurface: false,
                        streamerMode: settingsStore.general.streamerMode
                    )
                    .padding(-6)

                    if availableRoutes.count > 1 {
                        PSSegmentedFilter(options: availableRoutes, selection: $routeChoice) { choice in
                            switch choice {
                            case .automatic: return psLocalizedString("host.route.automatic")
                            case .direct: return psLocalizedString("host.route.direct")
                            case .psn: return "PSN"
                            }
                        }
                    }

                    if routeChoice == .direct && addresses.count > 1 {
                        let binding = Binding<PSDirectAddressChoice>(
                            get: { addresses.first { $0.value == selectedDirectAddress } ?? addresses[0] },
                            set: { selectedDirectAddress = $0.value }
                        )
                        PSSettingsPicker(
                            title: psLocalizedString("host.address"),
                            systemImage: "network",
                            options: addresses,
                            selection: binding
                        ) { $0.label }
                    }

                    if !host.isRegistered {
                        Button(psLocalizedString("host.pair")) { onNavigate(.add(hostID)) }
                            .buttonStyle(PSPrimaryButtonStyle())
                    } else {
                        Button(psLocalizedString(host.primaryActionKind == .wakeAndConnect ? "host.wake_connect" : "host.connect")) {
                            connect(host)
                        }
                        .buttonStyle(PSPrimaryButtonStyle())
                        .disabled(streamStore.isPresentingSession || !hostStore.supportsStreaming || !(host.hasDirectRoute || host.hasPSNRoute))

                        if !hostStore.supportsStreaming {
                            Text(psLocalizedString("host.streaming_pending"))
                                .psFont(.caption)
                                .foregroundStyle(PSThemePalette.textSecondary)
                        }
                    }
                }
                .padding(20)
                .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)

                // 状态与异地准备只读事实卡
                PSSettingsForm(title: psLocalizedString("host.remote_preparation")) {
                    PSFactGroup {
                        PSSettingsFact(
                            label: psLocalizedString("host.pairing"),
                            value: psLocalizedString(host.isRegistered ? "host.paired" : "host.pending_pairing"),
                            valueTone: host.isRegistered ? .success : .info
                        )
                        if let preferred = host.preferredDirectAddress {
                            PSSettingsFact(
                                label: psLocalizedString("host.address"),
                                value: masked(preferred),
                                monospacedDigits: true
                            )
                        }
                        if let seen = host.hasFreshLAN ? host.lastSeenAt : nil {
                            PSSettingsFact(
                                label: psLocalizedString("host.last_seen"),
                                value: seen.formatted(date: .omitted, time: .shortened),
                                monospacedDigits: true
                            )
                        }
                        PSSettingsFact(
                            label: psLocalizedString("account.title"),
                            value: psLocalizedString(hostStore.accountStore.hasIdentity ? "account.signed_in" : "remote.status.signed_out")
                        )
                        PSSettingsFact(
                            label: psLocalizedString("host.psn_identification"),
                            value: psLocalizedString(
                                host.hasPSNRoute && (host.psnAccountID ?? host.pairingAccountID) == hostStore.psnAccount.accountIDBase64
                                    ? "host.identified"
                                    : "host.pending_identification"
                            )
                        )
                    }
                    PSInlineHint(text: psLocalizedString("host.rest_mode_help"))
                    if !hostStore.accountStore.hasIdentity {
                        Button(psLocalizedString("account.sign_in")) {
                            hostStore.accountStore.startAuthorization()
                        }
                        .buttonStyle(PSSecondaryButtonStyle())
                    }
                    if host.hasPSNRoute {
                        PSInlineHint(
                            text: psLocalizedString(
                                host.model.isPS5Family
                                    ? (host.isRegistered ? "host.remote.stream_preparation" : "host.remote.help")
                                    : "host.remote.primary_ps4"
                            )
                        )
                    }
                }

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
                        }

                        PSSettingsNavigationLink(
                            title: psLocalizedString(host.isRegistered ? "host.pair.retry" : "host.pair"),
                            systemImage: "arrow.triangle.2.circlepath"
                        ) {
                            onNavigate(.add(hostID))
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
        .onAppear {
            if let host {
                selectedDirectAddress = host.preferredDirectAddress ?? ""
            }
        }
        .confirmationDialog(psLocalizedString("hosts.delete.confirm_title"), isPresented: $confirmsDeletion, titleVisibility: .visible) {
            Button(psLocalizedString("hosts.action.delete"), role: .destructive) {
                hostStore.deleteHost(id: hostID)
                if !hostStore.hosts.contains(where: { $0.id == hostID }) { dismiss() }
            }
        } message: {
            Text(psLocalizedString("host.delete_help"))
        }
    }

    private func masked(_ value: String) -> String {
        PSRCHostStore.maskSensitive(value, enabled: settingsStore.general.streamerMode)
    }

    private func connect(_ host: PSConsoleHost) {
        var target = host
        if routeChoice == .direct && !selectedDirectAddress.isEmpty {
            target.ipAddress = selectedDirectAddress
        }
        Task {
            target.loginPin = hostStore.consoleLoginPin(for: target.id)
            let profile: PSStreamTargetProfile = routeChoice == .psn
                ? (target.model.isPS5Family ? .ps5 : .ps4)
                : target.videoTarget
            let connectionRoute: PSStreamConnectionRoute = switch routeChoice {
            case .automatic: .automatic
            case .direct: .direct
            case .psn: .psn
            }
            await streamStore.startSession(
                for: target,
                videoConfig: settingsStore.videoConfig(for: profile),
                audioConfig: settingsStore.activeProfile.audioNetwork,
                preferredTouchMode: controllerStore.preferences.touchOverlayMode,
                accountStore: hostStore.accountStore,
                connectionRoute: connectionRoute
            )
        }
    }
}
