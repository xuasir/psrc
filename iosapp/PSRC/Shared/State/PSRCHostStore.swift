import Foundation
import Observation
import OSLog

@MainActor @Observable
final class PSRCHostStore {
    private let bridge: any PSRCRustBridge
    let accountStore: PSNAccountStore
    private let defaults: UserDefaults?
    private let vault: PSRCSecureVault
    private var lanCandidates: [PSConsoleHost] = []
    private var psnCandidates: [PSConsoleHost] = []
    private var lanGeneration = UUID()
    private var psnGeneration = UUID()
    private var registrationGeneration = UUID()
    private var remotePairingTask: Task<PSConsoleHost, Error>?
    private static let lanDiscoveryStorageKey = "psrc.lanDiscoveryEnabled.v1"
    private var initialLoadTask: Task<Void, Never>?
    private var isInitializing = true

    var hosts: [PSConsoleHost] = []
    var selectedHostID: String?
    var isLANDiscoveryEnabled = true {
        didSet {
            guard !isInitializing, oldValue != isLANDiscoveryEnabled else { return }
            defaults?.set(isLANDiscoveryEnabled, forKey: Self.lanDiscoveryStorageKey)
            if isLANDiscoveryEnabled {
                Task { await self.refreshLANDiscovery() }
            } else {
                lanGeneration = UUID()
                lanCandidates = []
                lanDiscoveryStatus = .loaded
            }
        }
    }
    var lanDiscoveryStatus: SectionRequestStatus = .idle
    var psnSyncStatus: SectionRequestStatus = .idle
    var lastDiscoveryAt: Date?
    var registrationPhase: PSRegistrationPhase = .idle
    var registrationDraft = PSRegistrationDraft()
    var registrationRejection: PSRegistrationRejection?
    var remotePairingStage: PSRemotePairingStage?
    var isRemotePairing = false
    var operationErrorKey: String?
    var pairingLogs: [PSSessionLogEntry] = []
    private static let pairingLogger = Logger(subsystem: "com.xuasir.psrcc", category: "Pairing")

    init(bridge: any PSRCRustBridge = PSRCNativeRustBridge(), accountStore: PSNAccountStore? = nil, defaults: UserDefaults? = nil, vault: PSRCSecureVault = PSRCSecureVault()) {
        self.bridge = bridge
        self.accountStore = accountStore ?? PSNAccountStore(vault: vault)
        self.defaults = defaults
        self.vault = vault
        if let savedLAN = defaults?.object(forKey: Self.lanDiscoveryStorageKey) as? Bool {
            self.isLANDiscoveryEnabled = savedLAN
        }
        if let bytes = defaults?.data(forKey: "psrc.hosts.v2"), let saved = try? JSONDecoder().decode([PSConsoleHost].self, from: bytes) {
            hosts = saved.map { host in
                var copy = host
                copy.powerState = .unknown
                copy.lastSeenAt = .distantPast
                copy.loginPin = nil
                if copy.discoverySource == .lanDDP || copy.lanAddress != nil { copy.registrationPort = 9295 }
                copy.isRegistered = host.credentialReference.flatMap { try? vault.read("pairing.\($0)") } != nil
                return copy
            }
        }
        self.isInitializing = false
    }
    var psnAccount: PSNAccountProfile { accountStore.profile }
    var supportsStreaming: Bool { bridge.supportsStreaming }
    var supportsAutomaticRemotePairing: Bool { bridge.supportsAutomaticRemotePairing }
    var visibleHosts: [PSConsoleHost] { hosts.filter { !$0.isHidden } }
    var hiddenHosts: [PSConsoleHost] { hosts.filter(\.isHidden) }
    var registeredHosts: [PSConsoleHost] { visibleHosts.filter(\.isRegistered) }
    var selectedHost: PSConsoleHost? { visibleHosts.first { $0.id == selectedHostID } ?? visibleHosts.first }
    var candidates: [PSConsoleHost] {
        (lanCandidates + psnCandidates).filter { candidate in !hosts.contains { sameIdentity($0, candidate) } }
    }
    var lanDiscoveryCandidates: [PSConsoleHost] { lanCandidates.filter { candidate in !hosts.contains { sameIdentity($0, candidate) } } }
    var psnDiscoveryCandidates: [PSConsoleHost] { psnCandidates.filter { candidate in !hosts.contains { sameIdentity($0, candidate) } } }

    /// 合并局域网与 PSN 发现结果，同台主机只呈现一张候选卡并标明可用渠道。
    var unifiedDiscoveryCandidates: [PSDiscoveryCandidateItem] {
        var items: [PSDiscoveryCandidateItem] = []
        for lan in lanDiscoveryCandidates {
            items.append(PSDiscoveryCandidateItem(host: lan, hasLAN: true, hasPSN: false))
        }
        for psn in psnDiscoveryCandidates {
            if let index = items.firstIndex(where: { sameIdentity($0.host, psn) }) {
                var merged = items[index].host
                merged.psnDUID = psn.psnDUID
                merged.psnAccountID = psn.psnAccountID
                merged.psnRemotePlayEnabled = psn.psnRemotePlayEnabled
                merged.discoverySource = .merged
                items[index] = PSDiscoveryCandidateItem(host: merged, hasLAN: true, hasPSN: true)
            } else {
                items.append(PSDiscoveryCandidateItem(host: psn, hasLAN: false, hasPSN: true))
            }
        }
        return items
    }

    /// 账号下关联的云端 PS5 列表（含已添加与待添加），供账号页统一同步视图使用。
    var accountLinkedDevices: [PSAccountLinkedDeviceItem] {
        psnCandidates.map { candidate in
            let saved = hosts.first { sameIdentity($0, candidate) }
            return PSAccountLinkedDeviceItem(
                id: candidate.psnDUID ?? candidate.id,
                name: saved?.nickname ?? candidate.nickname,
                savedHostID: saved?.id,
                candidateHostID: candidate.id,
                remotePlayEnabled: candidate.psnRemotePlayEnabled
            )
        }
    }

    var hasSnapshot: Bool { !hosts.isEmpty || lanDiscoveryStatus.hasSnapshot }
    var isAnyDiscoveryLoading: Bool { lanDiscoveryStatus.isLoading || psnSyncStatus.isLoading }
    func loadInitialIfNeeded() async {
        // 并发调用方共享同一首次发现任务，保证自动连接一定等待首次 LAN + PSN 刷新完成。
        if let task = initialLoadTask {
            await task.value
            return
        }
        let task = Task { await self.refreshAllSources() }
        initialLoadTask = task
        await task.value
    }
    func refreshAllSources() async {
        async let lan: Void = refreshLANDiscovery()
        async let psn: Void = refreshPSNRemoteHosts()
        _ = await (lan, psn)
    }
    func refreshLANDiscovery() async {
        guard !lanDiscoveryStatus.isLoading else { return }
        guard isLANDiscoveryEnabled else { lanCandidates = []; lanDiscoveryStatus = .loaded; return }
        let generation = UUID()
        lanGeneration = generation
        defer { if lanGeneration == generation && lanDiscoveryStatus.isLoading { lanDiscoveryStatus = .idle } }
        lanDiscoveryStatus = .loading(hasSnapshot: !hosts.isEmpty || !lanCandidates.isEmpty)
        do {
            let discovered = try await bridge.scanLANHosts()
            guard lanGeneration == generation, !Task.isCancelled else { return }
            PSTrace.record("ios-discovery", "hostsDiscovered", .network, ["channel": "lan", "count": .count(discovered.count)], operation: generation.uuidString)
            lanCandidates = discovered
            for index in hosts.indices { hosts[index].powerState = .unknown; hosts[index].lastSeenAt = .distantPast }
            mergeFacts(discovered)
            lastDiscoveryAt = Date()
            lanDiscoveryStatus = .loaded
        } catch {
            guard lanGeneration == generation else { return }
            PSTrace.record("ios-discovery", "discoveryFailed", .network, ["channel": "lan", "reason": .string(PSTrace.failureCode(error))], operation: generation.uuidString)
            lanDiscoveryStatus = .failed(SectionRequestFailure(title: psLocalizedString("hosts.error.lan_title"), detail: psLocalizedString("hosts.error.lan_detail")), hasSnapshot: !hosts.isEmpty || !lanCandidates.isEmpty)
        }
    }
    func refreshPSNRemoteHosts() async {
        guard !psnSyncStatus.isLoading else { return }
        guard accountStore.hasIdentity else { psnCandidates = []; psnSyncStatus = .idle; return }
        let generation = UUID(), accountID = psnAccount.accountIDBase64
        psnGeneration = generation
        defer { if psnGeneration == generation && psnSyncStatus.isLoading { psnSyncStatus = .idle } }
        psnSyncStatus = .loading(hasSnapshot: !hosts.isEmpty || !psnCandidates.isEmpty)
        do {
            let devices = try await accountStore.fetchDevices()
            guard psnGeneration == generation, psnAccount.accountIDBase64 == accountID, !Task.isCancelled else { return }
            PSTrace.record("ios-discovery", "hostsDiscovered", .network, ["channel": "psn", "count": .count(devices.count)], operation: generation.uuidString)
            psnCandidates = devices.map { device in
                var host = PSConsoleHost.candidate(name: device.name, address: "", model: .ps5)
                host.id = "psn-\(accountID)-\(device.duid)"
                host.psnDUID = device.duid
                host.psnAccountID = accountID
                host.psnRemotePlayEnabled = device.remotePlayEnabled
                host.discoverySource = .psnRemote
                return host
            }
            mergeFacts(psnCandidates)
            psnSyncStatus = .loaded
        } catch {
            guard psnGeneration == generation, psnAccount.accountIDBase64 == accountID else { return }
            PSTrace.record("ios-discovery", "discoveryFailed", .network, ["channel": "psn", "reason": .string(PSTrace.failureCode(error))], operation: generation.uuidString)
            let authFailure = (error as? PSRCBridgeError) == .psnAuthenticationRequired
            let detailKey = (error as? PSRCBridgeError) == .operationFailed("http_403") ? "account.error.service_rejected" : (authFailure ? "remote.error.auth_detail" : "remote.error.sync_detail")
            psnSyncStatus = .failed(SectionRequestFailure(title: psLocalizedString(authFailure ? "remote.error.auth_title" : "remote.error.sync_title"), detail: psLocalizedString(detailKey), isAuthenticationFailure: authFailure), hasSnapshot: !hosts.isEmpty || !psnCandidates.isEmpty)
        }
    }
    func accountDidChange() async {
        if isRemotePairing { cancelRegistration() }
        psnGeneration = UUID()
        psnCandidates = []
        psnSyncStatus = .idle
        if accountStore.hasIdentity { await refreshPSNRemoteHosts() }
    }
    private func sameIdentity(_ lhs: PSConsoleHost, _ rhs: PSConsoleHost) -> Bool {
        if lhs.psnDUID != nil && rhs.psnDUID != nil && lhs.psnAccountID != rhs.psnAccountID { return false }
        if lhs.id == rhs.id { return true }
        if let duid = lhs.psnDUID, duid == rhs.psnDUID, lhs.psnAccountID == rhs.psnAccountID { return true }
        let left = lhs.hostIdentifier.lowercased().filter { $0.isHexDigit }
        let right = rhs.hostIdentifier.lowercased().filter { $0.isHexDigit }
        return left.count == 12 && right.count == 12 && left == right
    }
    private func mergeFacts(_ incoming: [PSConsoleHost]) {
        for candidate in incoming {
            guard let index = hosts.firstIndex(where: { sameIdentity($0, candidate) }) else { continue }
            if candidate.discoverySource == .lanDDP {
                let discoveredLAN = candidate.lanAddress ?? candidate.ipAddress
                hosts[index].lanAddress = discoveredLAN
                if !hosts[index].isDirectAddressLocked || hosts[index].ipAddress.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    hosts[index].ipAddress = candidate.ipAddress
                }
                var addresses = hosts[index].directAddresses ?? []
                if !discoveredLAN.isEmpty && !addresses.contains(discoveredLAN) {
                    addresses.insert(discoveredLAN, at: 0)
                    hosts[index].directAddresses = addresses
                }
                hosts[index].powerState = candidate.powerState
                hosts[index].lastSeenAt = candidate.lastSeenAt
                hosts[index].runningAppName = candidate.runningAppName
                hosts[index].runningAppTitleID = candidate.runningAppTitleID
                hosts[index].registrationPort = candidate.registrationPort
            } else {
                hosts[index].psnRemotePlayEnabled = candidate.psnRemotePlayEnabled
            }
        }
        persist()
    }
    func validateAddress(_ address: String) async throws -> String {
        try await PSRCNativeCall.invoke("validateAddress", fields: ["address": address])
    }
    @discardableResult
    func saveCandidate(_ candidate: PSConsoleHost, associating existingID: String? = nil) throws -> PSConsoleHost {
        if let existingID {
            guard let index = hosts.firstIndex(where: { $0.id == existingID && $0.isRegistered }) else { throw PSRCBridgeError.operationFailed("invalid_credential") }
            guard hosts[index].model.isPS5Family == candidate.model.isPS5Family else { throw PSRCBridgeError.operationFailed("invalid_credential") }
            if candidate.psnDUID != nil {
                guard hosts[index].pairingAccountID == candidate.psnAccountID else { throw PSRCBridgeError.operationFailed("account_mismatch") }
                hosts[index].psnDUID = candidate.psnDUID
                hosts[index].psnAccountID = candidate.psnAccountID
                hosts[index].psnRemotePlayEnabled = candidate.psnRemotePlayEnabled
            } else {
                var addresses = hosts[index].directAddresses ?? []
                if !addresses.contains(candidate.ipAddress) { addresses.append(candidate.ipAddress) }
                hosts[index].directAddresses = addresses
                if hosts[index].ipAddress.isEmpty { hosts[index].ipAddress = candidate.ipAddress }
            }
            selectedHostID = existingID
            persist()
            return hosts[index]
        }
        if let index = hosts.firstIndex(where: { sameIdentity($0, candidate) }) {
            if !candidate.ipAddress.isEmpty { hosts[index].ipAddress = candidate.ipAddress }
            selectedHostID = hosts[index].id
            persist()
            return hosts[index]
        }
        var host = candidate
        host.isRegistered = false
        host.credentialReference = nil
        host.loginPin = nil
        hosts.append(host)
        selectedHostID = host.id
        persist()
        return host
    }
    @discardableResult
    func addManualHost(nickname: String, ipAddress: String, model: PSConsoleModel, existingHostID: String? = nil) throws -> PSConsoleHost {
        try saveCandidate(.candidate(name: nickname, address: ipAddress.trimmingCharacters(in: .whitespacesAndNewlines), model: model), associating: existingHostID)
    }
    func hideHost(id: String) {
        update(id) { $0.isHidden = true; $0.autoConnect = false }
        if selectedHostID == id { selectedHostID = visibleHosts.first?.id }
    }
    func unhideHost(id: String) { update(id) { $0.isHidden = false } }
    func deleteHost(id: String) {
        if let host = hosts.first(where: { $0.id == id }), let ref = host.credentialReference {
            do { try vault.delete("pairing.\(ref)"); try vault.delete("pin.\(ref)") }
            catch { operationErrorKey = "account.error.storage"; return }
        }
        hosts.removeAll { $0.id == id }
        selectedHostID = visibleHosts.first?.id
        persist()
    }
    var autoConnectCandidate: PSConsoleHost? {
        visibleHosts.first { host in
            guard host.autoConnect && host.isRegistered else { return false }
            if PSStreamConnectionRoute.automatic.usesPSN(for: host, psnAvailable: accountStore.hasIdentity) {
                return host.hasPSNRoute && accountStore.hasIdentity
            }
            return host.hasDirectRoute
        }
    }
    func setAutoConnect(_ enabled: Bool, for id: String) { for index in hosts.indices { hosts[index].autoConnect = hosts[index].id == id && enabled }; persist() }
    func clearAutoConnect() { for index in hosts.indices { hosts[index].autoConnect = false }; persist() }
    func renameHost(_ name: String, for id: String) { update(id) { $0.nickname = name } }
    func setPreferredDirectAddress(_ address: String, for id: String) {
        let trimmed = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        update(id) { host in
            let list = [trimmed] + [host.ipAddress, host.lanAddress].compactMap { $0 } + (host.directAddresses ?? [])
            var unique: [String] = []
            for item in list {
                let clean = item.trimmingCharacters(in: .whitespacesAndNewlines)
                if !clean.isEmpty && !unique.contains(clean) { unique.append(clean) }
            }
            host.ipAddress = trimmed
            host.directAddresses = unique
            host.isDirectAddressLocked = trimmed != host.lanAddress?.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }
    func removeDirectAddress(_ address: String, for id: String) {
        let target = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !target.isEmpty else { return }
        update(id) { host in
            var remaining: [String] = []
            for candidate in [host.lanAddress, host.ipAddress].compactMap({ $0 }) + (host.directAddresses ?? []) {
                let clean = candidate.trimmingCharacters(in: .whitespacesAndNewlines)
                if !clean.isEmpty && clean != target && !remaining.contains(clean) { remaining.append(clean) }
            }
            if host.lanAddress?.trimmingCharacters(in: .whitespacesAndNewlines) == target { host.lanAddress = nil }
            host.directAddresses = remaining
            if host.ipAddress.trimmingCharacters(in: .whitespacesAndNewlines) == target {
                host.ipAddress = remaining.first ?? ""
                host.isDirectAddressLocked = false
            }
        }
    }
    func consoleLoginPin(for id: String) -> String? {
        guard let host = hosts.first(where: { $0.id == id }) else { return nil }
        if let ref = host.credentialReference, let bytes = try? vault.read("pin.\(ref)") { return String(data: bytes, encoding: .utf8) }
        return host.loginPin
    }
    @discardableResult
    func updateConsoleLoginPin(_ pin: String?, for id: String) -> Bool {
        guard let host = hosts.first(where: { $0.id == id }), let ref = host.credentialReference else { return false }
        let digits = pin ?? ""
        guard digits.isEmpty || digits.utf8.count == 4 && digits.utf8.allSatisfy({ (48...57).contains($0) }) else { operationErrorKey = "console_pin.invalid"; return false }
        do {
            if digits.isEmpty { try vault.delete("pin.\(ref)") }
            else { try vault.write(Data(digits.utf8), key: "pin.\(ref)") }
            operationErrorKey = nil
            return true
        } catch { operationErrorKey = "account.error.storage"; return false }
    }

    func wakeHost(id: String) async {
        guard let host = hosts.first(where: { $0.id == id }) else { return }
        do { _ = try await bridge.sendWakePacket(host: host); await refreshLANDiscovery() }
        catch { operationErrorKey = "host.error.wake" }
    }
    private func update(_ id: String, body: (inout PSConsoleHost) -> Void) { guard let index = hosts.firstIndex(where: { $0.id == id }) else { return }; body(&hosts[index]); persist() }
    private func persist() {
        let publicRecords = hosts.map { host in var copy = host; copy.loginPin = nil; return copy }
        if let bytes = try? JSONEncoder().encode(publicRecords) { defaults?.set(bytes, forKey: "psrc.hosts.v2") }
    }

    func beginRegistration(for host: PSConsoleHost? = nil) {
        remotePairingTask?.cancel()
        remotePairingTask = nil
        remotePairingStage = nil
        isRemotePairing = false
        registrationGeneration = UUID()
        registrationRejection = nil
        registrationPhase = .idle
        let port = host?.discoverySource == .lanDDP || host?.lanAddress != nil ? 9295 : (host?.registrationPort ?? 9295)
        registrationDraft = PSRegistrationDraft(targetHostID: host?.id, nickname: host?.nickname ?? "", hostAddress: host?.ipAddress ?? "", firmwareTier: host?.firmwareTier ?? .ps5, psnAccountIDBase64: accountStore.hasIdentity ? psnAccount.accountIDBase64 : "", psnOnlineID: accountStore.hasIdentity ? psnAccount.onlineID : "", registrationPort: port)
    }
    func prepareRegistration() async {
        let generation = registrationGeneration
        registrationPhase = .preparing
        appendPairingLog(.info, "method=code stage=prepare address=\(registrationDraft.hostAddress) port=\(registrationDraft.registrationPort)")
        do { try await bridge.prepareRegistration(draft: registrationDraft); guard generation == registrationGeneration, !Task.isCancelled else { return }; registrationPhase = .awaitingPin }
        catch { if generation == registrationGeneration { reject(error) } }
    }
    func submitRegistration() async {
        let generation = registrationGeneration, draft = registrationDraft
        registrationRejection = nil
        registrationPhase = .submittingCredentials
        appendPairingLog(.info, "method=code stage=validate_credentials")
        do {
            try await bridge.submitRegistrationCredentials(draft: draft)
            guard generation == registrationGeneration, !Task.isCancelled else { return }
            registrationPhase = .finalizing
            appendPairingLog(.info, "method=code stage=exchange")
            let registered = try await bridge.finalizeRegistration(draft: draft)
            guard generation == registrationGeneration, !Task.isCancelled else {
                if let ref = registered.credentialReference { try? vault.delete("pairing.\(ref)") }
                return
            }
            applyRegisteredHost(registered)
            registrationDraft.pairingPin8Digits = ""
            registrationPhase = .completed
            appendPairingLog(.info, "method=code stage=completed")
        } catch { if generation == registrationGeneration { reject(error) } }
    }
    func retryFinalizeRegistration() async { await submitRegistration() }
    func restartRegistration() {
        remotePairingTask?.cancel(); remotePairingTask = nil
        remotePairingStage = nil; isRemotePairing = false
        registrationGeneration = UUID(); registrationRejection = nil; registrationPhase = .idle; registrationDraft.pairingPin8Digits = ""
    }
    func cancelRegistration() { restartRegistration(); registrationDraft = PSRegistrationDraft() }
    func remotePairingBlocker(for host: PSConsoleHost) -> String? {
        guard supportsAutomaticRemotePairing, host.model.isPS5Family, let duid = host.psnDUID, duid.count == 64, duid.utf8.allSatisfy({ (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) }) else { return "host.remote.requires_psn_host" }
        guard accountStore.hasIdentity else { return "account.error.authorization" }
        guard host.psnAccountID == psnAccount.accountIDBase64 else { return "host.remote.account_mismatch" }
        guard host.psnRemotePlayEnabled != false else { return "host.remote.enable_remote_play" }
        return nil
    }
    func pairRemote(_ target: PSConsoleHost) async {
        guard !isRemotePairing else { return }
        guard let blocker = remotePairingBlocker(for: target) else {
            let generation = registrationGeneration, accountID = psnAccount.accountIDBase64
            isRemotePairing = true; registrationRejection = nil; registrationPhase = .preparing
            remotePairingStage = .opening
            appendPairingLog(.info, "method=psn stage=opening")
            let task = Task { [bridge, accountStore] in
                let progress: @MainActor @Sendable (PSRemotePairingStage) -> Void = { [weak self] stage in
                    guard let self, self.registrationGeneration == generation else { return }
                    self.remotePairingStage = stage
                    self.appendPairingLog(.info, "method=psn stage=\(stage.rawValue)")
                    self.registrationPhase = stage == .registering ? .submittingCredentials : (stage == .cleaning ? .finalizing : .preparing)
                }
                var authorization = try await accountStore.remotePairingAuthorization()
                guard authorization.accountID == accountID else { throw CancellationError() }
                do { return try await bridge.pairRemote(host: target, authorization: authorization, progress: progress) }
                catch PSRCBridgeError.psnAuthenticationRequired {
                    authorization = try await accountStore.remotePairingAuthorization(forceRefresh: true)
                    guard authorization.accountID == accountID else { throw CancellationError() }
                    return try await bridge.pairRemote(host: target, authorization: authorization, progress: progress)
                }
            }
            remotePairingTask = task
            defer { if registrationGeneration == generation { remotePairingTask = nil; isRemotePairing = false; remotePairingStage = nil } }
            do {
                let registered = try await withTaskCancellationHandler { try await task.value } onCancel: { task.cancel() }
                guard registrationGeneration == generation, psnAccount.accountIDBase64 == accountID, !Task.isCancelled else {
                    if let ref = registered.credentialReference { try? vault.delete("pairing.\(ref)") }
                    return
                }
                applyRegisteredHost(registered)
                registrationPhase = .completed
                appendPairingLog(.info, "method=psn stage=completed")
            } catch {
                guard registrationGeneration == generation else { return }
                if error is CancellationError { restartRegistration() }
                else {
                    if (error as? PSRCBridgeError) == .psnAuthenticationRequired { accountStore.markAuthorizationExpired() }
                    reject(error)
                }
            }
            return
        }
        registrationRejection = PSRegistrationRejection(code: "REMOTE_BLOCKED", titleKey: "registration.error.generic.title", detailKey: blocker, recovery: .restartRegistration)
        registrationPhase = .failed
    }
    private func applyRegisteredHost(_ result: PSConsoleHost) {
        var host = result
        if let candidate = (lanCandidates + psnCandidates).first(where: { $0.id == result.id }) {
            host.model = candidate.model
            host.lanAddress = candidate.lanAddress
            host.lastSeenAt = candidate.lastSeenAt
            host.powerState = candidate.powerState
            host.psnDUID = candidate.psnDUID
            host.psnAccountID = candidate.psnAccountID
            host.psnRemotePlayEnabled = candidate.psnRemotePlayEnabled
            host.discoverySource = candidate.discoverySource
        }
        if let index = hosts.firstIndex(where: { $0.id == host.id || sameIdentity($0, host) }) {
            hosts[index].isRegistered = true
            hosts[index].credentialReference = host.credentialReference
            hosts[index].pairingAccountID = host.pairingAccountID
            hosts[index].firmwareTier = host.firmwareTier
            hosts[index].registrationPort = host.registrationPort
            hosts[index].hostIdentifier = host.hostIdentifier
            if !host.ipAddress.isEmpty { hosts[index].ipAddress = host.ipAddress }
            if host.psnDUID != nil {
                hosts[index].psnDUID = host.psnDUID
                hosts[index].psnAccountID = host.psnAccountID
                hosts[index].psnRemotePlayEnabled = host.psnRemotePlayEnabled
            }
            hosts[index].isHidden = false
        } else { hosts.append(host) }
        selectedHostID = hosts.first(where: { $0.id == host.id || sameIdentity($0, host) })?.id
        persist()
    }
    private func reject(_ error: Error) {
        let failedStage = remotePairingStage.map { String($0.rawValue) } ?? "code_\(registrationPhase.rawValue)"
        if case PSRCBridgeError.registrationRejected(let rejection) = error { registrationRejection = rejection }
        else if case PSRCBridgeError.psnServiceRejected(let diagnostic) = error {
            registrationRejection = PSRegistrationRejection(code: "remote_service_\(diagnostic.status)", titleKey: "registration.error.generic.title", detailKey: "host.error.remote_service", recovery: .restartRegistration)
            appendPairingLog(.error, "stage=\(failedStage) \(diagnostic.logSummary)")
        }
        else if (error as? PSRCBridgeError) == .secureStorage {
            registrationRejection = PSRegistrationRejection(code: "SECURE_STORAGE", titleKey: "registration.error.generic.title", detailKey: "account.error.storage", recovery: .restartRegistration)
        }
        else if case PSRCBridgeError.operationFailed(let code) = error, code.hasPrefix("remote_") || code.hasPrefix("pairing_") {
            let detailKey = code.hasPrefix("remote_service_") ? "host.error.remote_service" : "host.error.\(code)"
            registrationRejection = PSRegistrationRejection(code: code, titleKey: "registration.error.generic.title", detailKey: detailKey, recovery: .restartRegistration)
        }
        else if (error as? PSRCBridgeError) == .psnAuthenticationRequired {
            registrationRejection = PSRegistrationRejection(code: "REMOTE_AUTH", titleKey: "registration.error.generic.title", detailKey: "account.error.authorization", recovery: .restartRegistration)
        }
        else { registrationRejection = PSRegistrationRejection(code: "REG_FAILED", titleKey: "registration.error.generic.title", detailKey: "host.error.pairing", recovery: .retryFinalize) }
        registrationPhase = .failed
        appendPairingLog(.error, "stage=\(failedStage) error=\(registrationRejection?.code ?? "REG_FAILED")")
    }
    private func appendPairingLog(_ level: PSSessionLogLevel, _ message: String) {
        pairingLogs.insert(PSSessionLogEntry(level: level, subsystem: "pairing", message: PSTraceRedactor.text(message, hideAddresses: false)), at: 0)
        if pairingLogs.count > 100 { pairingLogs.removeLast(pairingLogs.count - 100) }
        if level == .error { Self.pairingLogger.error("\(message, privacy: .public)") }
        else { Self.pairingLogger.notice("\(message, privacy: .public)") }
    }
    func refreshPSNToken() async { await accountStore.refreshIdentityAndToken(); await refreshPSNRemoteHosts() }
    func clearPSNToken() { accountStore.signOut(); psnGeneration = UUID(); psnCandidates = []; psnSyncStatus = .idle }
    static func maskSensitive(_ value: String, enabled: Bool) -> String {
        guard enabled, !value.isEmpty else { return value }
        let parts = value.split(separator: ".")
        if parts.count == 4 { return "\(parts[0]).\(parts[1]).•••.•••" }
        return value.count <= 4 ? "••••" : "\(value.prefix(4))••••••••"
    }
    static func maskedName(_ name: String, model: PSConsoleModel, enabled: Bool) -> String {
        enabled ? model.badgeText : name
    }
    static func maskedAccountName(_ name: String, enabled: Bool) -> String {
        enabled ? psLocalizedString("account.masked_user") : name
    }
}
