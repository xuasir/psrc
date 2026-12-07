import SwiftUI
import Observation

private enum PSAddSelectionMode: String, CaseIterable, Identifiable, Hashable {
    case automatic
    case manual
    var id: String { rawValue }
}

private struct PSAssociateOption: Hashable, Identifiable {
    let id: String
    let label: String
}

struct AddHostView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Bindable var hostStore: PSRCHostStore
    let initialHostID: String?
    var streamerMode: Bool = false
    let onOpenHost: (String) -> Void
    let onPlayHost: ((String) -> Void)?
    @State private var progress: PSAddHostProgress
    private var step: Int { progress.step }
    @State private var selectionMode: PSAddSelectionMode = .automatic
    private var target: PSConsoleHost? { progress.target }
    @State private var name = ""
    @State private var address = ""
    @State private var model: PSConsoleModel = .ps5
    @State private var existingID = ""
    @State private var savedID: String?
    @State private var errorKey: String?
    @State private var operation: Task<Void, Never>?
    @State private var isValidating = false
    @State private var confirmsExit = false
    @State private var usesGlobalIdentity = true

    private var stepTitleKey: String { ["host.add.step1", "host.add.step2", "host.add.step3"][step - 1] }
    private var busy: Bool { isValidating || hostStore.isRemotePairing || [.preparing, .submittingCredentials, .finalizing].contains(hostStore.registrationPhase) }
    private var offersRemotePairing: Bool { target?.psnDUID != nil && hostStore.supportsAutomaticRemotePairing }
    private var normalizedPinDigits: String {
        String(hostStore.registrationDraft.pairingPin8Digits.filter(\.isNumber).prefix(8))
    }

    init(
        hostStore: PSRCHostStore,
        initialHostID: String?,
        streamerMode: Bool = false,
        progress: PSAddHostProgress? = nil,
        onOpenHost: @escaping (String) -> Void,
        onPlayHost: ((String) -> Void)? = nil
    ) {
        self.hostStore = hostStore
        self.initialHostID = initialHostID
        self.streamerMode = streamerMode
        self.onOpenHost = onOpenHost
        self.onPlayHost = onPlayHost
        _progress = State(initialValue: progress ?? PSAddHostProgress())
    }
    var body: some View {
        ScrollViewReader { proxy in
            PSPageScroll(spacing: 18, maxWidth: PSLayoutPolicy.readableDetailMaxWidth, includesBottomClearance: false, usesLazyLayout: false) {
                stepHeader
                    .id("add-host-step-top")
                switch step {
                case 1: selection
                case 2: preparation
                default: completion
                }
                if let errorKey {
                    Text(psLocalizedString(errorKey))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.danger)
                        .padding(.horizontal, 4)
                }
            }
            // 切步骤重建滚动容器并回到顶部锚点，避免长列表偏移或底部操作栏 inset 造成位置残留。
            .id(step)
            .task(id: step) {
                proxy.scrollTo("add-host-step-top", anchor: .top)
            }
        }
        .safeAreaInset(edge: .bottom) {
            if step == 2 { preparationActions }
        }
        .psPageToolbar(title: psLocalizedString("host.add"), showsBack: true, onDismiss: { requestExit() }) {
            if step == 1 && selectionMode == .automatic {
                PSRefreshButton(isLoading: hostStore.isAnyDiscoveryLoading) {
                    Task { await hostStore.refreshAllSources() }
                }
            }
        }
        .psThemeCanvas()
        .task {
            if let initialHostID, target == nil {
                if let host = hostStore.hosts.first(where: { $0.id == initialHostID })
                    ?? hostStore.candidates.first(where: { $0.id == initialHostID }) {
                    select(host)
                }
            }
            if step == 1 { await hostStore.loadInitialIfNeeded() }
        }
        .onChange(of: hostStore.psnAccount.accountIDBase64) { _, _ in fillGlobalIdentity() }
        .environment(\.psNavigationExitGuard, {
            if step == 3 || target == nil && address.isEmpty && name.isEmpty { return true }
            confirmsExit = true
            return false
        })
        .onDisappear {
            if hostStore.accountStore.browserRequest == nil && !hostStore.accountStore.showsAccount {
                operation?.cancel()
                hostStore.cancelRegistration()
            }
        }
        .confirmationDialog(psLocalizedString("host.add.exit_title"), isPresented: $confirmsExit, titleVisibility: .visible) {
            Button(psLocalizedString("host.add.discard"), role: .destructive) {
                operation?.cancel()
                hostStore.cancelRegistration()
                dismiss()
            }
            Button(psLocalizedString("common.cancel"), role: .cancel) {}
        } message: {
            Text(psLocalizedString("host.add.exit_detail"))
        }
    }

    /// 极简三段细进度条 + 单行步骤眉标与标题（淘汰旧圆球连线与重复大标题）。
    private var stepHeader: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 6) {
                ForEach(1...3, id: \.self) { index in
                    Capsule(style: .continuous)
                        .fill(index <= step ? PSThemePalette.brandAccent : PSThemePalette.border)
                        .frame(height: 3.5)
                        .animation(.easeInOut(duration: 0.2), value: step)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(psLocalizedFormat("host.add.step", step, 3) + " · " + psLocalizedString(stepTitleKey))
            .accessibilityIdentifier("host-add-steps")

            HStack(alignment: .center, spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    PSEyebrow(text: psLocalizedFormat("host.add.step", step, 3))
                    Text(psLocalizedString(stepTitleKey))
                        .psFont(.sectionTitle, weight: .semibold)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .accessibilityAddTraits(.isHeader)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                if step == 2 {
                    Button(psLocalizedString("host.add.choose_again")) {
                        hostStore.cancelRegistration()
                        existingID = ""
                        errorKey = nil
                        progress.chooseAgain()
                    }
                    .psFont(.subheadline, weight: .medium)
                    .foregroundStyle(PSThemePalette.brandAccent)
                    .frame(minHeight: PSControlMetrics.minimumHitTarget)
                    .buttonStyle(.plain)
                    .disabled(busy)
                    .accessibilityIdentifier("host-choose-again")
                }
            }
        }
    }

    private var preparationActions: some View {
        VStack(spacing: 10) {
            if busy {
                Button(psLocalizedString("host.pair.cancel")) { cancelPairing() }
                    .buttonStyle(PSSecondaryButtonStyle(fullWidth: true))
            } else if let target {
                if target.isRegistered || !existingID.isEmpty {
                    Button(psLocalizedString("host.save")) { save() }
                        .buttonStyle(PSPrimaryButtonStyle())
                } else {
                    if progress.pairingMethod == .remote && offersRemotePairing {
                        Button(psLocalizedString(hostStore.registrationPhase == .failed ? "host.pair.retry" : "host.remote.pair")) { pair() }
                            .buttonStyle(PSPrimaryButtonStyle())
                            .disabled(hostStore.remotePairingBlocker(for: target) != nil)
                            .accessibilityIdentifier("host-remote-pair")
                    } else if target.hasDirectRoute {
                        Button(psLocalizedString(hostStore.registrationPhase == .failed ? "host.pair.retry" : "host.pair")) { pair() }
                            .buttonStyle(PSPrimaryButtonStyle())
                            .disabled(!pairingInputValid)
                            .accessibilityIdentifier("host-code-pair")
                    }
                    Button(psLocalizedString("host.save_pending")) { save() }
                        .buttonStyle(PSSecondaryButtonStyle(fullWidth: true))
                }
            }
        }
        .padding(.horizontal, PSLayoutPolicy.pageInset)
        .padding(.vertical, 12)
        .frame(maxWidth: PSLayoutPolicy.readableDetailMaxWidth)
        .frame(maxWidth: .infinity)
        .overlay(alignment: .top) {
            Rectangle()
                .fill(PSThemePalette.border)
                .frame(height: 0.5)
        }
        .background {
            PSThemeBackground().clipped()
        }
    }

    // MARK: - 第 1 步：轻量二级来源摘要 + 一体化候选卡片 / 分组手动输入

    private var selection: some View {
        VStack(alignment: .leading, spacing: 14) {
            PSSegmentedFilter(options: PSAddSelectionMode.allCases, selection: $selectionMode) { mode in
                psLocalizedString(mode == .automatic ? "host.discovery.automatic" : "host.discovery.manual")
            }

            if selectionMode == .automatic {
                // 局域网、PSN 来源状态与故障提示收敛为紧凑二级说明区，把首屏视觉留给候选主机卡片
                discoverySecondaryStatus

                let merged = hostStore.unifiedDiscoveryCandidates
                if merged.isEmpty {
                    if hostStore.isAnyDiscoveryLoading {
                        PSListRowsSkeleton(rowCount: 2)
                    } else {
                        VStack(alignment: .leading, spacing: 14) {
                            Text(psLocalizedString("host.discovery.empty"))
                                .psFont(.subheadline)
                                .foregroundStyle(PSThemePalette.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)

                            Button(psLocalizedString("host.discovery.enter_address")) {
                                selectionMode = .manual
                            }
                            .buttonStyle(PSSecondaryButtonStyle())
                        }
                        .padding(18)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .psSurface(radius: PSLayoutPolicy.cardRadius)
                    }
                } else {
                    VStack(spacing: 12) {
                        ForEach(merged) { item in
                            Button { select(item.host) } label: {
                                candidateCard(item)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
            } else {
                PSSettingsGroup {
                    PSInputFieldRow(label: psLocalizedString("host.address"), placeholder: "192.168.1.10", text: $address)
                    PSInputFieldRow(label: psLocalizedString("host.name"), placeholder: psLocalizedString("host.name.optional"), text: $name)
                    PSSettingsPicker(
                        title: psLocalizedString("host.model"),
                        systemImage: "playstation.logo",
                        options: PSConsoleModel.allCases,
                        selection: $model
                    ) { $0.badgeText }
                }

                PSInlineHint(text: psLocalizedString("host.address.help"))

                Button(psLocalizedString("common.next")) { validateDirectAddress(selecting: true) }
                    .buttonStyle(PSPrimaryButtonStyle())
                    .disabled(address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isValidating)
            }
        }
    }

    /// 紧凑二级发现状态区：1 行来源状态摘要 + 紧贴的轻量内联故障恢复条。
    private var discoverySecondaryStatus: some View {
        VStack(alignment: .leading, spacing: 8) {
            discoveryChannelSummary
            AppGroupedRequestState(items: hostRequestItems(hostStore), compact: true)
        }
    }

    private var discoveryChannelSummary: some View {
        let items = Group {
            discoverySourceChip(
                dotColor: lanSummaryDotColor,
                title: psLocalizedString("host.route.lan"),
                status: lanSummaryStatusText
            )
            discoverySourceChip(
                dotColor: psnSummaryDotColor,
                title: "PSN",
                status: psnSummaryStatusText
            )
        }

        return HStack(alignment: .center, spacing: 10) {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 4) { items }
            } else {
                HStack(alignment: .center, spacing: 14) { items }
            }

            Spacer(minLength: 8)

            if !hostStore.accountStore.hasIdentity {
                Button(psLocalizedString("account.sign_in")) {
                    hostStore.accountStore.startAuthorization()
                }
                .psFont(.caption, weight: .semibold)
                .foregroundStyle(PSThemePalette.brandAccent)
                .frame(minHeight: PSControlMetrics.minimumHitTarget)
                .buttonStyle(.plain)
                .disabled(hostStore.accountStore.isStartingAuthorization || hostStore.accountStore.phase.isBusy || busy)
            }
        }
        .padding(.horizontal, 4)
        .accessibilityIdentifier("host-discovery-summary")
    }
    private func discoverySourceChip(dotColor: Color, title: String, status: String) -> some View {
        HStack(spacing: 5) {
            Circle()
                .fill(dotColor)
                .frame(width: 6, height: 6)
                .accessibilityHidden(true)
            Text("\(title) \(status)")
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.textSecondary)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                .minimumScaleFactor(0.85)
        }
        .accessibilityElement(children: .combine)
    }

    private var lanSummaryDotColor: Color {
        if !hostStore.isLANDiscoveryEnabled { return PSThemePalette.textSecondary }
        if hostStore.lanDiscoveryStatus.failure != nil { return PSThemePalette.danger }
        if hostStore.lanDiscoveryStatus.isLoading { return PSThemePalette.brandAccent }
        return PSThemePalette.success
    }

    private var lanSummaryStatusText: String {
        if !hostStore.isLANDiscoveryEnabled { return psLocalizedString("host.discovery.summary.off") }
        if hostStore.lanDiscoveryStatus.isLoading { return psLocalizedString("host.discovery.summary.scanning") }
        if hostStore.lanDiscoveryStatus.failure != nil { return psLocalizedString("host.discovery.summary.unavailable") }
        if !hostStore.lanDiscoveryCandidates.isEmpty {
            return psLocalizedFormat("host.discovery.summary.count", hostStore.lanDiscoveryCandidates.count)
        }
        return psLocalizedString("host.discovery.summary.ready")
    }

    private var psnSummaryDotColor: Color {
        if !hostStore.accountStore.hasIdentity { return PSThemePalette.textSecondary }
        if hostStore.psnSyncStatus.failure != nil { return PSThemePalette.danger }
        return PSThemePalette.brandAccent
    }

    private var psnSummaryStatusText: String {
        if !hostStore.accountStore.hasIdentity { return psLocalizedString("host.discovery.summary.signed_out") }
        if hostStore.psnSyncStatus.isLoading { return psLocalizedString("host.discovery.summary.syncing") }
        if hostStore.psnSyncStatus.failure != nil { return psLocalizedString("host.discovery.summary.unavailable") }
        return psLocalizedFormat("host.discovery.summary.count", hostStore.psnDiscoveryCandidates.count)
    }

    /// 候选主机一体化卡片：将渠道标签与能力提示收进卡片内部，不再漂浮在卡片外下方。
    private func candidateCard(_ item: PSDiscoveryCandidateItem) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HostSummaryCard(host: item.host, showsChevron: true, showsSurface: false, streamerMode: streamerMode)
                .padding(-6)

            HStack(spacing: 8) {
                if item.hasLAN {
                    channelTag(psLocalizedString("host.route.lan"), tone: PSThemePalette.success)
                }
                if item.hasPSN {
                    channelTag("PSN", tone: PSThemePalette.brandAccent)
                }
                Text(candidateHint(item))
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.textSecondary)
                    .lineLimit(1)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .psSurface(radius: PSLayoutPolicy.cardRadius)
    }

    private func channelTag(_ text: String, tone: Color) -> some View {
        Text(text)
            .psFont(.caption, weight: .semibold)
            .foregroundStyle(tone)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(tone.opacity(0.14), in: Capsule(style: .continuous))
    }

    private func candidateHint(_ item: PSDiscoveryCandidateItem) -> String {
        if item.hasLAN && item.hasPSN { return psLocalizedString("host.candidate.lan_psn") }
        if item.hasLAN { return psLocalizedString("host.candidate.lan_code") }
        return psLocalizedString("host.candidate.psn_auto")
    }

    // MARK: - 第 2 步：配对与准备（统一分组表单，减少碎块）

    private var preparation: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let target {
                HostSummaryCard(host: target, showsChevron: false, streamerMode: streamerMode)
                if target.isRegistered {
                    Text(psLocalizedString("host.already_paired"))
                        .psFont(.subheadline, weight: .medium)
                        .foregroundStyle(PSThemePalette.success)
                        .padding(.horizontal, 4)
                } else {
                    let eligible = hostStore.registeredHosts.filter {
                        $0.model.isPS5Family == target.model.isPS5Family
                            && (target.psnDUID == nil || $0.pairingAccountID == target.psnAccountID)
                    }
                    if !eligible.isEmpty {
                        let options = [PSAssociateOption(id: "", label: psLocalizedString("host.associate.new"))]
                            + eligible.map { PSAssociateOption(id: $0.id, label: $0.nickname) }
                        let binding = Binding<PSAssociateOption>(
                            get: { options.first { $0.id == existingID } ?? options[0] },
                            set: { existingID = $0.id }
                        )
                        PSSettingsGroup {
                            PSSettingsPicker(
                                title: psLocalizedString("host.associate"),
                                systemImage: "link",
                                options: options,
                                selection: binding
                            ) { $0.label }
                            .disabled(busy)
                            .psSettingsHint(psLocalizedString("host.associate.help"))
                        }
                    }

                    if existingID.isEmpty {
                        if offersRemotePairing && target.hasDirectRoute {
                            PSSegmentedFilter(
                                options: [PSHostPairingMethod.code, PSHostPairingMethod.remote],
                                selection: $progress.pairingMethod
                            ) { method in
                                psLocalizedString(method == .remote ? "host.remote.automatic" : "host.pairing_code")
                            }
                            .disabled(busy)
                        }

                        if progress.pairingMethod == .remote && offersRemotePairing {
                            VStack(alignment: .leading, spacing: 12) {
                                Text(psLocalizedString("host.remote.help"))
                                    .psFont(.subheadline)
                                    .foregroundStyle(PSThemePalette.textSecondary)
                                if let blocker = hostStore.remotePairingBlocker(for: target) {
                                    Text(psLocalizedString(blocker))
                                        .psFont(.subheadline)
                                        .foregroundStyle(PSThemePalette.warning)
                                    if !hostStore.accountStore.hasIdentity || hostStore.psnAccount.status == .expired {
                                        accountRecoveryAction
                                    }
                                }
                                if !target.hasDirectRoute {
                                    Button(psLocalizedString("host.switch_to_code")) {
                                        progress.pairingMethod = .code
                                    }
                                    .buttonStyle(PSSecondaryButtonStyle())
                                    .disabled(busy)
                                }
                            }
                            .padding(16)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .psSurface(radius: PSLayoutPolicy.cardRadius)
                        } else {
                            codePreparation(target)
                        }
                        pairingStatus
                    }
                }
            }
        }
    }

    private func codePreparation(_ target: PSConsoleHost) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            if target.hasDirectRoute {
                let requiresOnlineID = hostStore.registrationDraft.firmwareTier == .ps4_7 || hostStore.registrationDraft.firmwareTier == .ps4Below7

                PSSettingsGroup {
                    // PS5 自动隐藏旧 PS4 固件选择器，降低认知噪声
                    if !target.model.isPS5Family {
                        let tiers = PSFirmwareTier.allCases.filter { $0 != .ps5 }
                        PSSettingsPicker(
                            title: psLocalizedString("host.firmware"),
                            systemImage: "cpu",
                            options: tiers,
                            selection: $hostStore.registrationDraft.firmwareTier
                        ) { psLocalizedString($0.localizationKey) }
                        .disabled(busy)
                    }

                    if hostStore.accountStore.hasIdentity && usesGlobalIdentity && (!requiresOnlineID || !hostStore.psnAccount.onlineID.isEmpty) {
                        HStack(spacing: 12) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(psLocalizedString("host.identity.from_account"))
                                    .psFont(.caption, weight: .semibold)
                                    .foregroundStyle(PSThemePalette.success)
                                Text(PSRCHostStore.maskedAccountName(hostStore.accountStore.displayName, enabled: streamerMode))
                                    .psFont(.body, weight: .medium)
                                    .foregroundStyle(PSThemePalette.textPrimary)
                            }
                            Spacer(minLength: 8)
                            Button(psLocalizedString("host.identity.manual")) {
                                usesGlobalIdentity = false
                            }
                            .psFont(.caption, weight: .semibold)
                            .foregroundStyle(PSThemePalette.brandAccent)
                            .frame(minHeight: PSControlMetrics.minimumHitTarget)
                            .buttonStyle(.plain)
                        }
                        .padding(.horizontal, PSLayoutPolicy.rowInset)
                        .padding(.vertical, 8)
                    } else {
                        if !hostStore.accountStore.hasIdentity {
                            HStack(spacing: 12) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(psLocalizedString("host.identity.sign_in_recommend"))
                                        .psFont(.subheadline, weight: .medium)
                                        .foregroundStyle(PSThemePalette.textPrimary)
                                    Text(psLocalizedString("host.identity.help"))
                                        .psFont(.caption)
                                        .foregroundStyle(PSThemePalette.textSecondary)
                                }
                                Spacer(minLength: 8)
                                Button(psLocalizedString(hostStore.accountStore.hasPendingIdentity ? "account.retry_identity" : "account.sign_in")) {
                                    if hostStore.accountStore.hasPendingIdentity {
                                        Task { await hostStore.accountStore.refreshIdentityAndToken() }
                                    } else {
                                        hostStore.accountStore.startAuthorization()
                                    }
                                }
                                .psFont(.caption, weight: .semibold)
                                .foregroundStyle(PSThemePalette.brandAccent)
                                .frame(minHeight: PSControlMetrics.minimumHitTarget)
                                .buttonStyle(.plain)
                                .disabled(hostStore.accountStore.isStartingAuthorization || hostStore.accountStore.phase.isBusy || busy)
                            }
                            .padding(.horizontal, PSLayoutPolicy.rowInset)
                            .padding(.vertical, 8)
                        }

                        if requiresOnlineID {
                            PSInputFieldRow(label: "PSN Online-ID", placeholder: "Online-ID", text: $hostStore.registrationDraft.psnOnlineID)
                        } else {
                            PSInputFieldRow(label: "PSN Account-ID", placeholder: "Base64", text: $hostStore.registrationDraft.psnAccountIDBase64)
                        }

                        if hostStore.accountStore.hasIdentity {
                            PSSettingsActionButton(
                                title: psLocalizedString("host.identity.from_account"),
                                systemImage: "person.crop.circle"
                            ) {
                                usesGlobalIdentity = true
                                fillGlobalIdentity()
                            }
                        }
                    }

                    PSInputFieldRow(
                        label: psLocalizedString("host.pairing_code"),
                        placeholder: "12345678",
                        text: $hostStore.registrationDraft.pairingPin8Digits,
                        keyboardType: .numberPad
                    )
                    .disabled(busy)
                }

                PSInlineHint(text: psLocalizedString("host.pairing_help"))
            } else {
                PSSettingsGroup {
                    PSInputFieldRow(label: psLocalizedString("host.address"), placeholder: "192.168.1.10", text: $address)
                }
                PSInlineHint(text: psLocalizedString("host.psn_preparation_help"))
                HStack(spacing: 10) {
                    Button(psLocalizedString("host.use_direct_address")) {
                        validateDirectAddress(selecting: false)
                    }
                    .buttonStyle(PSPrimaryButtonStyle(fullWidth: false, compact: true))
                    .disabled(address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)

                    if offersRemotePairing {
                        Button(psLocalizedString("host.remote.automatic")) {
                            progress.pairingMethod = .remote
                        }
                        .buttonStyle(PSSecondaryButtonStyle())
                    }
                }
            }
        }
        .disabled(busy)
    }

    @ViewBuilder private var pairingStatus: some View {
        if busy {
            HStack(spacing: 12) {
                ProgressView().tint(PSThemePalette.brandAccent)
                Text(psLocalizedString(hostStore.remotePairingStage?.titleKey ?? "host.pairing_progress"))
                    .psFont(.subheadline)
                    .foregroundStyle(PSThemePalette.textPrimary)
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .psSurface(radius: PSLayoutPolicy.cardRadius)
            .accessibilityIdentifier("host-pairing-progress")
        }
        if let rejection = hostStore.registrationRejection {
            VStack(alignment: .leading, spacing: 10) {
                Text(psLocalizedString(rejection.detailKey))
                    .psFont(.subheadline)
                    .foregroundStyle(PSThemePalette.danger)
                if rejection.detailKey == "account.error.authorization" {
                    accountRecoveryAction
                }
                if progress.pairingMethod == .remote && target?.hasDirectRoute == true {
                    Button(psLocalizedString("host.switch_to_code")) {
                        progress.pairingMethod = .code
                    }
                    .buttonStyle(PSSecondaryButtonStyle())
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .psSurface(radius: PSLayoutPolicy.cardRadius)
        }
    }

    private var accountRecoveryAction: some View {
        Button(psLocalizedString(hostStore.accountStore.hasPendingIdentity ? "account.retry_identity" : "account.sign_in")) {
            if hostStore.accountStore.hasPendingIdentity {
                Task { await hostStore.accountStore.refreshIdentityAndToken() }
            } else {
                hostStore.accountStore.startAuthorization()
            }
        }
        .buttonStyle(PSSecondaryButtonStyle())
        .disabled(hostStore.accountStore.isStartingAuthorization || hostStore.accountStore.phase.isBusy || busy)
    }

    // MARK: - 第 3 步：完成 → 一体化完成舞台卡

    private var completion: some View {
        VStack(alignment: .leading, spacing: 16) {
            if let id = savedID, let host = hostStore.hosts.first(where: { $0.id == id }) {
                HStack(spacing: 10) {
                    Image(systemName: "checkmark.circle.fill")
                        .font(.system(size: 24))
                        .foregroundStyle(PSThemePalette.success)
                    Text(psLocalizedString(host.isRegistered ? "host.add.complete_paired" : "host.add.complete_pending"))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                HostSummaryCard(host: host, showsChevron: false, showsSurface: false, streamerMode: streamerMode)
                    .padding(-6)

                if host.isRegistered, let onPlayHost, hostStore.supportsStreaming {
                    HStack(spacing: 10) {
                        Button(psLocalizedString("host.play_now")) {
                            onPlayHost(id)
                        }
                        .buttonStyle(PSPrimaryButtonStyle())

                        Button(psLocalizedString("host.open")) {
                            onOpenHost(id)
                        }
                        .buttonStyle(PSSecondaryButtonStyle())
                    }
                } else {
                    Button(psLocalizedString("host.open")) {
                        onOpenHost(id)
                    }
                    .buttonStyle(PSPrimaryButtonStyle())
                }
            }
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
    }
    private var pairingInputValid: Bool {
        let draft = hostStore.registrationDraft
        let pinValid = normalizedPinDigits.count == 8
        let identityValid = draft.firmwareTier == .ps4_7 || draft.firmwareTier == .ps4Below7
            ? !draft.psnOnlineID.isEmpty
            : Data(base64Encoded: draft.psnAccountIDBase64)?.count == 8
        let accountMatches = target?.psnAccountID == nil || target?.psnAccountID == draft.psnAccountIDBase64
        return pinValid && identityValid && accountMatches
    }

    private func select(_ host: PSConsoleHost) {
        progress.select(host, in: hostStore)
        usesGlobalIdentity = hostStore.accountStore.hasIdentity
        existingID = ""
        errorKey = nil
    }

    private func fillGlobalIdentity() {
        guard usesGlobalIdentity || hostStore.registrationDraft.psnAccountIDBase64.isEmpty else { return }
        if hostStore.accountStore.hasIdentity {
            usesGlobalIdentity = true
            hostStore.registrationDraft.psnAccountIDBase64 = hostStore.psnAccount.accountIDBase64
            hostStore.registrationDraft.psnOnlineID = hostStore.psnAccount.onlineID
        } else if usesGlobalIdentity {
            hostStore.registrationDraft.psnAccountIDBase64 = ""
            hostStore.registrationDraft.psnOnlineID = ""
        }
    }

    private func validateDirectAddress(selecting: Bool) {
        isValidating = true
        errorKey = nil
        operation = Task {
            defer { isValidating = false }
            do {
                let canonical = try await hostStore.validateAddress(address)
                guard !Task.isCancelled else { return }
                if selecting { select(.candidate(name: name, address: canonical, model: model)) }
                else {
                    progress.setDirectAddress(canonical)
                    hostStore.registrationDraft.hostAddress = canonical
                }
            } catch {
                if !Task.isCancelled { errorKey = "host.error.address" }
            }
        }
    }

    private func save() {
        guard let target else { return }
        do {
            let saved = try hostStore.saveCandidate(target, associating: existingID.isEmpty ? nil : existingID)
            savedID = saved.id
            progress.complete()
            errorKey = nil
        } catch {
            errorKey = "host.error.association"
        }
    }

    private func pair() {
        guard let target, !busy else { return }
        hostStore.registrationDraft.pairingPin8Digits = normalizedPinDigits
        operation = Task {
            if progress.pairingMethod == .remote && offersRemotePairing {
                await hostStore.pairRemote(target)
            } else {
                await hostStore.prepareRegistration()
                guard hostStore.registrationPhase == .awaitingPin, !Task.isCancelled else { return }
                await hostStore.submitRegistration()
            }
            if hostStore.registrationPhase == .completed, !Task.isCancelled {
                savedID = hostStore.selectedHostID
                progress.complete()
            }
        }
    }

    private func cancelPairing() {
        operation?.cancel()
        operation = nil
        hostStore.restartRegistration()
    }

    private func requestExit() {
        if step == 3 || target == nil && address.isEmpty && name.isEmpty { dismiss() }
        else { confirmsExit = true }
    }
}

enum PSHostPairingMethod: String, CaseIterable, Identifiable, Hashable {
    case remote
    case code
    var id: String { rawValue }
}

/// 添加步骤与目标属于同一份草稿，滚动容器重建时继续保留准备结果。
@MainActor @Observable
final class PSAddHostProgress {
    private(set) var step = 1
    private(set) var target: PSConsoleHost?
    var pairingMethod: PSHostPairingMethod = .code

    func select(_ host: PSConsoleHost, in store: PSRCHostStore) {
        target = host
        // 局域网/直连可达时优先推荐 8 位配对码；仅 PSN 发现时自动选择远程自动配对。
        pairingMethod = !host.hasDirectRoute && host.psnDUID != nil && store.supportsAutomaticRemotePairing ? .remote : .code
        store.beginRegistration(for: host)
        step = 2
    }

    func setDirectAddress(_ address: String) { target?.ipAddress = address }
    func chooseAgain() { target = nil; step = 1 }
    func complete() { step = 3 }
}
