import SwiftUI
import UIKit
import WebKit
/// 个人信息独立 Tab（也兼容弹窗展示）：对标 xbxrc ProfileView 通透无外框身份 Hero + 独立柔和玻璃行 + PS5 胶囊按钮。
struct PSNAccountView: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Bindable var account: PSNAccountStore
    let streamerMode: Bool
    var isModal: Bool = true
    var pairedHostCount: Int = 0
    var hiddenHostCount: Int = 0
    var linkedDevices: [PSAccountLinkedDeviceItem] = []
    var isSyncingDevices: Bool = false
    var onSyncDevices: (() -> Void)? = nil
    var onOpenHostDetail: ((String) -> Void)? = nil
    var onAddHost: ((String) -> Void)? = nil
    var onOpenConsolesManagement: (() -> Void)? = nil

    @State private var confirmsSignOut = false

    private var statusTone: PSStatusTone {
        if !account.hasIdentity { return .neutral }
        return account.profile.status == .expired ? .warning : .success
    }

    private var statusText: String {
        if !account.hasIdentity {
            return psLocalizedString("remote.status.signed_out")
        }
        return psLocalizedString(account.profile.status == .expired ? "account.expired" : "account.valid")
    }
    private var refreshHandler: (@MainActor () async -> Void)? {
        guard account.hasIdentity || account.hasPendingIdentity else { return nil }
        let store = account
        let sync = onSyncDevices
        return { @MainActor in
            await store.refreshIdentityAndToken()
            sync?()
        }
    }
    var body: some View {
        NavigationStack {
            GeometryReader { geometry in
                let isWide = !isModal
                    && geometry.size.width >= 720
                    && !dynamicTypeSize.isAccessibilitySize
                let usesTwoColumns = isWide && account.hasIdentity

                PSPageScroll(
                    spacing: 20,
                    maxWidth: usesTwoColumns ? 960 : (isWide ? 660 : PSLayoutPolicy.readableDetailMaxWidth),
                    includesBottomClearance: !isModal,
                    refreshAction: refreshHandler
                ) {
                    if usesTwoColumns {
                        // 已登录宽屏：左栏身份卡片 + 凭证事实卡，右栏云端 PS5 与管理分组，视觉重量均衡
                        HStack(alignment: .top, spacing: 24) {
                            VStack(alignment: .leading, spacing: 20) {
                                identityCard(isWide: true)
                                accountDetailsSection
                            }
                            .frame(width: 340, alignment: .topLeading)

                            VStack(alignment: .leading, spacing: 20) {
                                linkedDevicesSection
                                managementRows
                            }
                            .frame(maxWidth: .infinity, alignment: .topLeading)
                        }
                    } else {
                        identityCard(isWide: isWide)
                        if !isModal && account.hasIdentity {
                            linkedDevicesSection
                        }
                        if account.hasIdentity {
                            accountDetailsSection
                        }
                        managementRows
                    }
                }
            }
            .psPageToolbar(
                title: psLocalizedString(isModal ? "account.title" : "tab.profile"),
                showsBrand: !isModal,
                showsBack: isModal,
                presentation: isModal ? .modal : .navigation
            ) {
                if !isModal && (account.hasIdentity || account.hasPendingIdentity) {
                    PSRefreshButton(isLoading: account.phase.isBusy || isSyncingDevices) {
                        Task {
                            await account.refreshIdentityAndToken()
                            onSyncDevices?()
                        }
                    }
                }
            }
            .psThemeCanvas()
        }
        .modifier(PSModalBrowserPresentationModifier(isModal: isModal, account: account))
        .confirmationDialog(
            psLocalizedString("account.sign_out"),
            isPresented: $confirmsSignOut,
            titleVisibility: .visible
        ) {
            Button(psLocalizedString("account.sign_out"), role: .destructive) { account.signOut() }
        } message: {
            Text(psLocalizedString("account.sign_out_help"))
        }
    }

    // MARK: - 统一卡片化 PSN 身份主舞台（消除双 Logo 重复与散落按钮）

    @ViewBuilder
    private func identityCard(isWide: Bool) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .center, spacing: 10) {
                PSEyebrow(text: "PLAYSTATION NETWORK")
                Spacer(minLength: 8)
                PSStatusPill(title: statusText, tone: statusTone)
            }

            VStack(alignment: .leading, spacing: 6) {
                Text(
                    account.hasIdentity
                        ? PSRCHostStore.maskedAccountName(account.displayName, enabled: streamerMode)
                        : psLocalizedString("account.title")
                )
                .psFont(.hero, weight: .semibold)
                .foregroundStyle(PSThemePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("profile-account-name")

                if !account.hasIdentity {
                    Text(psLocalizedString("account.capability_help"))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("profile-sign-in-help")
                }
            }

            if !isModal && account.hasIdentity {
                HStack(spacing: 0) {
                    compactMetric(
                        value: "\(pairedHostCount)",
                        label: psLocalizedString("host.paired")
                    )
                    Rectangle()
                        .fill(PSThemePalette.border)
                        .frame(width: 0.5, height: 32)
                        .padding(.horizontal, 16)
                        .accessibilityHidden(true)
                    compactMetric(
                        value: "\(linkedDevices.count)",
                        label: psLocalizedString("account.linked_consoles.title")
                    )
                    Spacer(minLength: 0)
                }
                .padding(.top, 2)
            }

            if let key = account.errorKey {
                Text(psLocalizedString(key))
                    .psFont(.subheadline)
                    .foregroundStyle(PSThemePalette.danger)
            }

            identityActions(isWide: isWide)
                .padding(.top, 2)
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)
    }

    @ViewBuilder
    private func identityActions(isWide: Bool) -> some View {
        if account.hasPendingIdentity || account.hasIdentity {
            HStack(spacing: 10) {
                Button(psLocalizedString(account.hasPendingIdentity ? "account.retry_identity" : "account.refresh")) {
                    Task {
                        await account.refreshIdentityAndToken()
                        onSyncDevices?()
                    }
                }
                .buttonStyle(PSPrimaryButtonStyle(fullWidth: !isWide))
                .disabled(account.phase.isBusy)

                Button(psLocalizedString("account.reconnect")) {
                    account.startAuthorization()
                }
                .buttonStyle(PSSecondaryButtonStyle(fullWidth: !isWide))
                .disabled(account.isStartingAuthorization || account.phase.isBusy)
            }
        } else {
            Button(psLocalizedString("account.sign_in")) {
                account.startAuthorization()
            }
            .buttonStyle(PSPrimaryButtonStyle(fullWidth: !isWide))
            .disabled(account.isStartingAuthorization || account.phase.isBusy)
        }
    }

    private func compactMetric(value: String, label: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(value)
                .psFont(.sectionTitle, weight: .semibold, monospacedDigits: true)
                .foregroundStyle(PSThemePalette.textPrimary)
            Text(label)
                .psFont(.caption)
                .foregroundStyle(PSThemePalette.textSecondary)
                .lineLimit(1)
        }
    }

    // MARK: - 账号凭证信息

    private var accountDetailsSection: some View {
        PSSettingsForm(title: psLocalizedString("account.identity")) {
            PSFactGroup {
                HStack(alignment: .firstTextBaseline, spacing: 12) {
                    Text("Account-ID")
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                    Spacer(minLength: 12)
                    Text(PSRCHostStore.maskSensitive(account.profile.accountIDBase64, enabled: streamerMode))
                        .psFont(.subheadline, weight: .semibold, monospacedDigits: true)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .frame(minHeight: 28)

                if let expires = account.profile.tokenExpiresAt {
                    PSSettingsFact(
                        label: psLocalizedString("account.expires"),
                        value: expires.formatted(date: .abbreviated, time: .shortened),
                        monospacedDigits: true
                    )
                }
            }
        }
    }

    // MARK: - 账号云端 PS5 同步清单（仅已登录后展示，行内交互轻量收口）

    private var linkedDevicesSection: some View {
        PSSettingsForm(title: psLocalizedString("account.linked_consoles.title")) {
            if linkedDevices.isEmpty {
                VStack(alignment: .leading, spacing: 12) {
                    Text(psLocalizedString("account.linked_consoles.empty"))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                    if let onSyncDevices {
                        Button(psLocalizedString(isSyncingDevices ? "common.loading" : "account.linked_consoles.sync"), action: onSyncDevices)
                            .buttonStyle(PSSecondaryButtonStyle())
                            .disabled(isSyncingDevices)
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
                .psSurface(radius: PSLayoutPolicy.cardRadius)
            } else {
                PSSettingsGroup {
                    ForEach(linkedDevices) { device in
                        linkedDeviceRow(device)
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func linkedDeviceRow(_ device: PSAccountLinkedDeviceItem) -> some View {
        let statusSubtitle = psLocalizedString(
            device.savedHostID != nil
                ? "account.linked_consoles.saved"
                : (device.remotePlayEnabled == false ? "account.linked_consoles.disabled" : "account.linked_consoles.not_added")
        )
        if let savedID = device.savedHostID, let onOpenHostDetail {
            Button {
                onOpenHostDetail(savedID)
            } label: {
                HStack(spacing: 12) {
                    PSConsoleGlyph(model: .ps5, size: 30)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(streamerMode ? "PlayStation 5" : device.name)
                            .psFont(.body, weight: .medium)
                            .foregroundStyle(PSThemePalette.textPrimary)
                        Text(statusSubtitle)
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    }
                    Spacer(minLength: 8)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
                }
                .padding(.horizontal, PSLayoutPolicy.rowInset)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        } else {
            HStack(spacing: 12) {
                PSConsoleGlyph(model: .ps5, size: 30)
                VStack(alignment: .leading, spacing: 2) {
                    Text(streamerMode ? "PlayStation 5" : device.name)
                        .psFont(.body, weight: .medium)
                        .foregroundStyle(PSThemePalette.textPrimary)
                    Text(statusSubtitle)
                        .psFont(.caption)
                        .foregroundStyle(PSThemePalette.textSecondary)
                }
                Spacer(minLength: 8)
                if let onAddHost {
                    Button(psLocalizedString("host.add")) { onAddHost(device.candidateHostID) }
                        .buttonStyle(PSPrimaryButtonStyle(fullWidth: false, compact: true))
                }
            }
            .padding(.horizontal, PSLayoutPolicy.rowInset)
            .padding(.vertical, 10)
        }
    }

    private var managementRows: some View {
        let showsConsoles = onOpenConsolesManagement != nil
        let showsSignOut = account.hasIdentity || account.hasPendingIdentity
        return Group {
            if showsConsoles || showsSignOut {
                PSSettingsGroup {
                    if let onOpenConsolesManagement {
                        Button(action: onOpenConsolesManagement) {
                            PSNavigationRow(
                                title: psLocalizedString("remote.consoles.manage_title"),
                                subtitle: psLocalizedFormat(
                                    "remote.consoles.manage_summary_format",
                                    pairedHostCount,
                                    hiddenHostCount
                                ),
                                systemImage: "rectangle.stack",
                                compact: true,
                                showsSurface: false
                            )
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("profile-manage-consoles")
                    }

                    if showsSignOut {
                        PSSettingsActionButton(
                            title: psLocalizedString("account.sign_out"),
                            systemImage: "rectangle.portrait.and.arrow.right",
                            role: .destructive
                        ) {
                            confirmsSignOut = true
                        }
                        .accessibilityIdentifier("profile-sign-out")
                    }
                }
            }
        }
    }
}

private struct PSModalBrowserPresentationModifier: ViewModifier {
    let isModal: Bool
    @Bindable var account: PSNAccountStore

    func body(content: Content) -> some View {
        if isModal {
            content.fullScreenCover(item: $account.browserRequest) { request in
                PSNLoginBrowser(account: account, request: request)
            }
        } else {
            content
        }
    }
}

struct PSNLoginBrowser: View {
    @Environment(\.openURL) private var openURL
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Bindable var account: PSNAccountStore
    let request: PSNBrowserRequest
    @State private var mode: PSNAuthorizationMode = .safari
    @State private var callbackInput: String = ""
    @State private var browserFailure = false

    private var showsBlockingOverlay: Bool {
        account.phase.isBusy || account.phase == .failed || (mode == .embedded && browserFailure)
    }

    var body: some View {
        NavigationStack {
            ZStack {
                VStack(spacing: 0) {
                    // 顶部双模式切换：默认使用系统 Safari 以支持本机 Face ID 通行密钥，保留应用内浏览器给非通行密钥场景。
                    PSSegmentedFilter(options: PSNAuthorizationMode.allCases, selection: $mode) { option in
                        psLocalizedString(option == .safari ? "account.safari.mode_safari" : "account.safari.mode_embedded")
                    }
                    .frame(maxWidth: PSLayoutPolicy.readableDetailMaxWidth)
                    .padding(.horizontal, PSLayoutPolicy.pageInset)
                    .padding(.top, 8)
                    .padding(.bottom, 12)
                    .accessibilityIdentifier("psn-login-mode-picker")

                    if mode == .safari {
                        safariSignInView
                    } else {
                        PSNWebContent(
                            url: request.url,
                            onCallback: { account.receiveCallback($0, request: request) },
                            onFailure: { browserFailure = true }
                        )
                        .id(request.id)
                    }
                }

                if showsBlockingOverlay {
                    VStack(spacing: 16) {
                        if account.phase.isBusy {
                            ProgressView().tint(PSThemePalette.brandAccent)
                            Text(psLocalizedString(account.phase == .exchanging ? "account.exchanging" : "account.fetching_identity"))
                        } else {
                            Text(psLocalizedString(account.errorKey ?? "account.error.browser"))
                                .multilineTextAlignment(.center)
                            if account.hasPendingIdentity {
                                Button(psLocalizedString("account.retry_identity")) {
                                    Task { await account.refreshIdentityAndToken() }
                                }
                                .buttonStyle(PSPrimaryButtonStyle())
                            }
                            if mode == .embedded && browserFailure && account.phase != .failed {
                                Button(psLocalizedString("account.safari.mode_safari")) {
                                    browserFailure = false
                                    mode = .safari
                                }
                                .buttonStyle(PSPrimaryButtonStyle())
                            }
                            Button(psLocalizedString("common.retry")) {
                                account.cancelAuthorization()
                                account.startAuthorization()
                            }
                            .buttonStyle(PSSecondaryButtonStyle())
                        }
                    }
                    .psFont(.body)
                    .foregroundStyle(PSThemePalette.textPrimary)
                    .padding(24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background { PSThemeBackground() }
                }
            }
            .psPageToolbar(
                title: psLocalizedString("account.sign_in"),
                showsBack: true,
                presentation: .modal,
                onDismiss: { account.cancelAuthorization() }
            )
            .psThemeCanvas()
        }
        .interactiveDismissDisabled()
    }

    private var safariSignInView: some View {
        PSPageScroll(
            spacing: 20,
            maxWidth: PSLayoutPolicy.readableDetailMaxWidth,
            includesBottomClearance: false
        ) {
            VStack(alignment: .leading, spacing: 16) {
                PSEyebrow(text: "SAFARI · PASSKEY")

                VStack(alignment: .leading, spacing: 6) {
                    Text(psLocalizedString("account.safari.title"))
                        .psFont(.sectionTitle, weight: .semibold)
                        .foregroundStyle(PSThemePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(psLocalizedString("account.safari.summary"))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Button {
                    account.manualCallbackErrorKey = nil
                    openURL(request.url)
                } label: {
                    HStack(spacing: 8) {
                        Text(psLocalizedString("account.safari.open_browser"))
                        Image(systemName: "arrow.up.right")
                            .font(.system(size: 13, weight: .semibold))
                    }
                }
                .buttonStyle(PSPrimaryButtonStyle())
                .accessibilityIdentifier("psn-safari-open-button")
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)

            PSSettingsForm(title: psLocalizedString("account.safari.callback_section")) {
                PSSettingsGroup {
                    Text(psLocalizedString("account.safari.steps_hint"))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, PSLayoutPolicy.rowInset)
                        .padding(.vertical, 12)
                        .frame(maxWidth: .infinity, alignment: .leading)

                    PSInputFieldRow(
                        label: psLocalizedString("account.safari.callback_label"),
                        placeholder: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=...",
                        text: $callbackInput,
                        keyboardType: .URL
                    )
                    .accessibilityIdentifier("psn-safari-callback-input")
                    .onChange(of: callbackInput) { _, _ in
                        if account.manualCallbackErrorKey != nil {
                            account.manualCallbackErrorKey = nil
                        }
                    }
                }

                if let errorKey = account.manualCallbackErrorKey {
                    Text(psLocalizedString(errorKey))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.danger)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 4)
                        .accessibilityIdentifier("psn-safari-callback-error")
                }

                safariCallbackActions
            }
        }
        .scrollDismissesKeyboard(.interactively)
    }

    @ViewBuilder
    private var safariCallbackActions: some View {
        let trimmedEmpty = callbackInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if dynamicTypeSize.isAccessibilitySize {
            VStack(spacing: 10) {
                pasteAndSubmitButton
                submitInputButton(disabled: trimmedEmpty)
            }
        } else {
            HStack(spacing: 10) {
                pasteAndSubmitButton
                submitInputButton(disabled: trimmedEmpty)
            }
        }
    }

    private var pasteAndSubmitButton: some View {
        Button {
            guard let pasted = UIPasteboard.general.string?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !pasted.isEmpty else {
                account.manualCallbackErrorKey = "account.safari.error.clipboard_empty"
                return
            }
            callbackInput = pasted
            account.submitManualCallback(pasted, request: request)
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "doc.on.clipboard")
                    .font(.system(size: 13, weight: .semibold))
                Text(psLocalizedString("account.safari.paste_and_submit"))
            }
        }
        .buttonStyle(PSSecondaryButtonStyle())
        .accessibilityIdentifier("psn-safari-paste-submit-button")
    }

    private func submitInputButton(disabled: Bool) -> some View {
        Button(psLocalizedString("account.safari.submit")) {
            account.submitManualCallback(callbackInput, request: request)
        }
        .buttonStyle(PSPrimaryButtonStyle())
        .disabled(disabled)
        .accessibilityIdentifier("psn-safari-submit-button")
    }
}

/// 同一浏览任务承接新窗口和 MFA；只在固定回调导航处交接给授权服务。
private struct PSNWebContent: UIViewRepresentable {
    let url: URL
    let onCallback: (URL) -> Void
    let onFailure: () -> Void
    func makeCoordinator() -> Coordinator { Coordinator(onCallback: onCallback, onFailure: onFailure) }
    func makeUIView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        // 保留 Sony 登录会话，后续授权可复用 Cookie 和已完成的验证。
        configuration.websiteDataStore = .default()
        let web = WKWebView(frame: .zero, configuration: configuration)
        web.navigationDelegate = context.coordinator
        web.uiDelegate = context.coordinator
        web.load(URLRequest(url: url))
        return web
    }
    func updateUIView(_ view: WKWebView, context: Context) {}
    static func dismantleUIView(_ view: WKWebView, coordinator: Coordinator) { view.stopLoading(); view.navigationDelegate = nil; view.uiDelegate = nil }
    @MainActor final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        let onCallback: (URL) -> Void
        let onFailure: () -> Void
        private var delivered = false
        init(onCallback: @escaping (URL) -> Void, onFailure: @escaping () -> Void) { self.onCallback = onCallback; self.onFailure = onFailure }
        func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction, decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void) {
            guard let url = navigationAction.request.url else { decisionHandler(.cancel); return }
            if url.scheme == "https", url.host == "remoteplay.dl.playstation.net", url.path == "/remoteplay/redirect" {
                decisionHandler(.cancel)
                if !delivered { delivered = true; onCallback(url) }
                return
            }
            decisionHandler(url.scheme == "https" || url.absoluteString == "about:blank" ? .allow : .cancel)
        }
        func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration, for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            if navigationAction.targetFrame == nil { webView.load(navigationAction.request) }
            return nil
        }
        func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            if (error as NSError).code != NSURLErrorCancelled { onFailure() }
        }
        func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            if (error as NSError).code != NSURLErrorCancelled { onFailure() }
        }
        func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping @MainActor @Sendable () -> Void) {
            let alert = UIAlertController(title: nil, message: message, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: psLocalizedString("common.ok"), style: .default) { _ in completionHandler() })
            guard let presenter = presenter(webView) else { completionHandler(); return }
            presenter.present(alert, animated: true)
        }
        private func presenter(_ webView: WKWebView) -> UIViewController? {
            var controller = webView.window?.rootViewController
            while let next = controller?.presentedViewController { controller = next }
            return controller
        }
        func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping @MainActor @Sendable (Bool) -> Void) {
            guard let controller = presenter(webView) else { completionHandler(false); return }
            let alert = UIAlertController(title: nil, message: message, preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: psLocalizedString("common.ok"), style: .default) { _ in completionHandler(true) })
            alert.addAction(UIAlertAction(title: psLocalizedString("common.cancel"), style: .cancel) { _ in completionHandler(false) })
            controller.present(alert, animated: true)
        }
        func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping @MainActor @Sendable (String?) -> Void) {
            guard let controller = presenter(webView) else { completionHandler(nil); return }
            let alert = UIAlertController(title: nil, message: prompt, preferredStyle: .alert)
            alert.addTextField { $0.text = defaultText }
            alert.addAction(UIAlertAction(title: psLocalizedString("common.ok"), style: .default) { [weak alert] _ in completionHandler(alert?.textFields?.first?.text) })
            alert.addAction(UIAlertAction(title: psLocalizedString("common.cancel"), style: .cancel) { _ in completionHandler(nil) })
            controller.present(alert, animated: true)
        }
    }
}
