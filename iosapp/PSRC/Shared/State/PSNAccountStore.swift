import Foundation
import Observation
import SwiftUI
import WebKit

struct PSNTokens: Codable, Sendable {
    let accessToken: String, refreshToken: String
    let expiresIn: TimeInterval
}
struct PSNIdentity: Codable, Equatable, Sendable {
    let accountId: String, onlineId: String
}
struct PSNDevice: Codable, Sendable {
    let duid: String, name: String
    let remotePlayEnabled: Bool
}
protocol PSNAuthorizationPort: Sendable {
    func authorizationURL(state: String) async throws -> URL
    func exchange(callback: String, state: String) async throws -> PSNTokens
    func refresh(token: String) async throws -> PSNTokens
    func identity(token: String) async throws -> PSNIdentity
    func devices(token: String) async throws -> [PSNDevice]
}
struct RustPSNAuthorization: PSNAuthorizationPort {
    func authorizationURL(state: String) async throws -> URL {
        let string: String = try await PSRCNativeCall.invoke("authorizationURL", fields: ["state": state])
        guard let url = URL(string: string) else { throw PSRCBridgeError.operationFailed("invalid_response") }
        return url
    }
    func exchange(callback: String, state: String) async throws -> PSNTokens { try await PSRCNativeCall.invoke("exchange", fields: ["callback": callback, "state": state]) }
    func refresh(token: String) async throws -> PSNTokens { try await PSRCNativeCall.invoke("refresh", fields: ["refreshToken": token]) }
    func identity(token: String) async throws -> PSNIdentity { try await PSRCNativeCall.invoke("identity", fields: ["accessToken": token]) }
    func devices(token: String) async throws -> [PSNDevice] { try await PSRCNativeCall.invoke("devices", fields: ["accessToken": token]) }
}
struct PSNBrowserRequest: Identifiable, Sendable {
    let id: UUID, state: String, url: URL
}
enum PSNAuthorizationMode: String, CaseIterable, Identifiable, Sendable {
    case safari, embedded
    var id: String { rawValue }
}
enum PSNManualCallbackError: Error, Equatable, Sendable {
    case empty, invalidURL, stateMismatch, rejected
    var errorKey: String {
        switch self {
        case .empty, .invalidURL: return "account.safari.error.invalid_callback"
        case .stateMismatch: return "account.safari.error.state_mismatch"
        case .rejected: return "account.error.authorization"
        }
    }
}
enum PSNAuthorizationPhase: String {
    case signedOut, browsing, exchanging, identity, ready, failed
    var isBusy: Bool { self == .exchanging || self == .identity }
}

@MainActor @Observable
final class PSNAccountStore {
    private let port: any PSNAuthorizationPort
    private let vault: PSRCSecureVault
    private var credential: Credential?
    private var generation = UUID()
    private var task: Task<Void, Never>?
    private var callbackConsumed = false
    var browserRequest: PSNBrowserRequest?
    var showsAccount = false
    var phase: PSNAuthorizationPhase = .signedOut
    var errorKey: String?
    var manualCallbackErrorKey: String?
    var isStartingAuthorization = false
    private var tokenTask: Task<PSNTokens, Error>?
    private var browserCleanupTask: Task<Void, Never>?
    func waitForCurrentTask() async { await task?.value }

    private struct Credential: Codable {
        var tokens: PSNTokens
        var expiresAt: Date
        var identity: PSNIdentity?
    }
    init(port: any PSNAuthorizationPort = RustPSNAuthorization(), vault: PSRCSecureVault = PSRCSecureVault()) {
        self.port = port
        self.vault = vault
        do {
            if let bytes = try vault.read("psn.account") {
                credential = try JSONDecoder().decode(Credential.self, from: bytes)
                phase = credential?.identity == nil ? .failed : .ready
            }
        } catch { errorKey = "account.error.storage" }
    }
    var profile: PSNAccountProfile {
        let identity = credential?.identity
        let remaining = credential?.expiresAt.timeIntervalSinceNow ?? 0
        let status: PSNAccountStatus = credential == nil ? .signedOut : (identity == nil || remaining <= 0 ? .expired : (remaining < 300 ? .expiringSoon : .valid))
        return PSNAccountProfile(status: status, onlineID: identity?.onlineId ?? "", accountIDBase64: identity?.accountId ?? "", regionCode: "", tokenExpiresAt: credential?.expiresAt, autoRegistrationReady: false, outOfHomeReady: false)
    }
    var hasIdentity: Bool { credential?.identity != nil }
    var hasPendingIdentity: Bool { credential != nil && credential?.identity == nil }
    var displayName: String { profile.onlineID.isEmpty ? psLocalizedString("account.signed_in") : profile.onlineID }

    func openUserEntry() {
        if credential != nil { showsAccount = true } else { startAuthorization() }
    }
    func startAuthorization() {
        PSTrace.record("ios-auth", "authorizationRequested", .lifecycle)
        guard !isStartingAuthorization, browserRequest == nil else { return }
        task?.cancel()
        tokenTask?.cancel()
        tokenTask = nil
        generation = UUID()
        let current = generation
        errorKey = nil
        manualCallbackErrorKey = nil
        isStartingAuthorization = true
        task = Task {
            defer { if current == generation { isStartingAuthorization = false } }
            do {
                await browserCleanupTask?.value
                guard current == generation, !Task.isCancelled else { return }
                let state = UUID().uuidString + UUID().uuidString
                let url = try await port.authorizationURL(state: state)
                guard current == generation, !Task.isCancelled else { return }
                callbackConsumed = false
                browserRequest = PSNBrowserRequest(id: current, state: state, url: url)
                phase = .browsing
            } catch { if current == generation { fail(error) } }
        }
    }
    /// 校验从系统 Safari 复制回来的 Sony 重定向链接，保持与 Rust `app-psn::callback_code` 一致的安全边界。
    static func parseManualCallback(_ raw: String, expectedState: String) -> Result<URL, PSNManualCallbackError> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .failure(.empty) }
        guard let url = URL(string: trimmed),
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "https",
              components.host?.lowercased() == "remoteplay.dl.playstation.net",
              components.path == "/remoteplay/redirect",
              components.port == nil,
              components.user == nil,
              components.password == nil,
              components.fragment == nil else {
            return .failure(.invalidURL)
        }
        let items = components.queryItems ?? []
        if items.contains(where: { $0.name == "error" }) {
            return .failure(.rejected)
        }
        let states = items.filter { $0.name == "state" }.compactMap(\.value)
        guard states.count == 1 else {
            return .failure(states.isEmpty ? .invalidURL : .stateMismatch)
        }
        guard states[0] == expectedState else {
            return .failure(.stateMismatch)
        }
        let codes = items.filter { $0.name == "code" }.compactMap(\.value)
        guard codes.count == 1, !codes[0].isEmpty, codes[0].count <= 4096 else {
            return .failure(.invalidURL)
        }
        return .success(url)
    }

    /// 提交用户从系统 Safari 复制的回调链接；格式或 state 不匹配时仅显示行内提示，不打断当前授权会话。
    @discardableResult
    func submitManualCallback(_ raw: String, request: PSNBrowserRequest) -> Bool {
        guard request.id == generation, !callbackConsumed else { return false }
        switch Self.parseManualCallback(raw, expectedState: request.state) {
        case .success(let url):
            manualCallbackErrorKey = nil
            receiveCallback(url, request: request)
            return true
        case .failure(let error):
            manualCallbackErrorKey = error.errorKey
            return false
        }
    }

    func receiveCallback(_ url: URL, request: PSNBrowserRequest) {
        guard request.id == generation, !callbackConsumed else { return }
        callbackConsumed = true
        task?.cancel()
        phase = .exchanging
        errorKey = nil
        manualCallbackErrorKey = nil
        task = Task {
            do {
                let tokens = try await port.exchange(callback: url.absoluteString, state: request.state)
                guard generation == request.id, !Task.isCancelled else { return }
                credential = Credential(tokens: tokens, expiresAt: Date().addingTimeInterval(tokens.expiresIn), identity: nil)
                try save()
                phase = .identity
                let identity = try await port.identity(token: tokens.accessToken)
                guard generation == request.id, !Task.isCancelled else { return }
                guard Data(base64Encoded: identity.accountId)?.count == 8 else { throw PSRCBridgeError.operationFailed("invalid_response") }
                credential?.identity = identity
                try save()
                phase = .ready
                browserRequest = nil
            } catch { if generation == request.id { fail(error) } }
        }
    }
    func cancelAuthorization() {
        PSTrace.record("ios-auth", "authorizationCancelled", .lifecycle)
        task?.cancel()
        tokenTask?.cancel()
        tokenTask = nil
        generation = UUID()
        browserRequest = nil
        callbackConsumed = false
        isStartingAuthorization = false
        manualCallbackErrorKey = nil
        phase = credential?.identity == nil ? (credential == nil ? .signedOut : .failed) : .ready
    }
    func refreshIdentityAndToken() async {
        guard !phase.isBusy else { return }
        let current = generation
        errorKey = nil
        do {
            try await ensureToken(force: credential?.identity != nil)
            guard generation == current, let credential else { return }
            phase = .identity
            let identity = try await port.identity(token: credential.tokens.accessToken)
            guard generation == current, !Task.isCancelled else { return }
            self.credential?.identity = identity
            try save()
            phase = .ready
            browserRequest = nil
        } catch { if generation == current { fail(error) } }
    }
    private func ensureToken(force: Bool = false) async throws {
        guard let credential else { throw PSRCBridgeError.psnAuthenticationRequired }
        if !force && credential.expiresAt.timeIntervalSinceNow > 300 { return }
        let current = generation
        if tokenTask == nil {
            tokenTask = Task { try await port.refresh(token: credential.tokens.refreshToken) }
        }
        defer { if generation == current { tokenTask = nil } }
        let tokens: PSNTokens
        do { tokens = try await tokenTask!.value }
        catch { if generation == current, (error as? PSRCBridgeError) == .psnAuthenticationRequired { markAuthorizationExpired() }; throw error }
        guard generation == current, !Task.isCancelled else { throw CancellationError() }
        self.credential?.tokens = tokens
        self.credential?.expiresAt = Date().addingTimeInterval(tokens.expiresIn)
        try save()
        if errorKey == "account.error.authorization" { errorKey = nil }
    }
    func fetchDevices() async throws -> [PSNDevice] {
        let current = generation
        try await ensureToken()
        guard generation == current, !Task.isCancelled else { throw CancellationError() }
        guard let credential, credential.identity != nil else { throw PSRCBridgeError.psnAuthenticationRequired }
        let devices: [PSNDevice]
        do { devices = try await port.devices(token: credential.tokens.accessToken) }
        catch PSRCBridgeError.psnAuthenticationRequired {
            // 服务明确返回 401 时先刷新一次，刷新后的拒绝才交给用户重新授权。
            guard generation == current, !Task.isCancelled else { throw CancellationError() }
            try await ensureToken(force: true)
            guard generation == current, !Task.isCancelled, let updated = self.credential else { throw CancellationError() }
            do { devices = try await port.devices(token: updated.tokens.accessToken) }
            catch {
                if generation == current, (error as? PSRCBridgeError) == .psnAuthenticationRequired { markAuthorizationExpired() }
                throw error
            }
        }
        guard generation == current, !Task.isCancelled else { throw CancellationError() }
        return devices
    }
    func remotePairingAuthorization(forceRefresh: Bool = false) async throws -> PSRemotePairingAuthorization {
        let current = generation
        try await ensureToken(force: forceRefresh)
        guard generation == current, !Task.isCancelled else { throw CancellationError() }
        guard let credential, let identity = credential.identity else { throw PSRCBridgeError.psnAuthenticationRequired }
        return PSRemotePairingAuthorization(accountID: identity.accountId, accessToken: credential.tokens.accessToken)
    }
    func signOut() {
        cancelAuthorization()
        do { try vault.delete("psn.account") } catch { fail(error); return }
        credential = nil
        phase = .signedOut
        errorKey = nil
        manualCallbackErrorKey = nil
        // 退出同步清理应用内登录网站数据；下一次授权等待清理完成再打开。
        let previousCleanup = browserCleanupTask
        browserCleanupTask = Task {
            await previousCleanup?.value
            await WKWebsiteDataStore.default().removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: .distantPast)
        }
    }
    func markAuthorizationExpired() {
        PSTrace.record("ios-auth", "authorizationExpired", .lifecycle)
        credential?.expiresAt = .distantPast
        errorKey = "account.error.authorization"
        try? save()
    }
    private func save() throws {
        guard let credential else { return }
        do { try vault.write(try JSONEncoder().encode(credential), key: "psn.account") }
        catch {
            if let stored = try? vault.read("psn.account"), let restored = try? JSONDecoder().decode(Credential.self, from: stored) { self.credential = restored }
            else { self.credential = nil }
            throw error
        }
    }
    private func fail(_ error: Error) {
        PSTrace.record("ios-auth", "authorizationFailed", .lifecycle, ["reason": .string(PSTrace.failureCode(error))], importance: .essential)
        phase = .failed
        switch error {
        case PSRCBridgeError.secureStorage: errorKey = "account.error.storage"
        case PSRCBridgeError.psnAuthenticationRequired: errorKey = "account.error.authorization"
        case PSRCBridgeError.operationFailed("http_403"): errorKey = "account.error.service_rejected"
        default: errorKey = "account.error.network"
        }
    }
}

private struct PSAccountEnvironmentKey: EnvironmentKey {
    static let defaultValue: PSNAccountStore? = nil
}
extension EnvironmentValues {
    var psAccountStore: PSNAccountStore? {
        get { self[PSAccountEnvironmentKey.self] }
        set { self[PSAccountEnvironmentKey.self] = newValue }
    }
}
struct PSAccountButton: View {
    @Environment(\.psAccountStore) private var account
    var body: some View {
        Button { account?.openUserEntry() } label: {
            Image(systemName: account?.hasIdentity == true ? "person.crop.circle.fill" : "person.crop.circle")
                .font(.system(size: 26))
                .foregroundStyle(PSThemePalette.brandAccent)
                .frame(width: 44, height: 44)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(account?.hasIdentity == true ? account!.displayName : psLocalizedString("account.sign_in"))
        .accessibilityIdentifier("global-account-entry")
    }
}
