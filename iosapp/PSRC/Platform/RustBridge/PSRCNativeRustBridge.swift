import Foundation
import OSLog

/// 状态与请求使用 JSON，媒体通过二进制租约；协议统一由 Rust 执行。
enum PSRCNativeCall {
    private static let logger = Logger(subsystem: "com.xuasir.psrcc", category: "NativePairing")
    static func invoke<T: Decodable & Sendable>(_ action: String, fields: [String: String] = [:], as type: T.Type = T.self, onProgress: (@MainActor @Sendable (PSRemotePairingStage) -> Void)? = nil) async throws -> T {
        let operationID = UUID().uuidString
        let attempt = fields["traceAttempt"] ?? PSTrace.attemptID
        let domain = PSTrace.domain(for: action)
        let importance: PSTraceImportance = action == "sessionDecoderRejected" ? .debug : .key
        let started = ProcessInfo.processInfo.systemUptime
        PSTrace.record(domain, "requestStarted", .lifecycle, ["action": .string(action)], importance: importance, operation: operationID, attempt: attempt)
        var request = fields
        request["traceAttempt"] = attempt
        request["action"] = action
        request["operationID"] = operationID
        let data = try JSONEncoder().encode(request)
        let input = String(decoding: data, as: UTF8.self)
        let worker = Task.detached(priority: .userInitiated) {
            let recordsPairing = action == "pair" || action == "pairRemote"
            let startedAt = ContinuousClock.now
            if recordsPairing { logger.notice("action=\(action, privacy: .public) phase=begin") }
            defer {
                if recordsPairing { logger.notice("action=\(action, privacy: .public) elapsed=\(String(describing: startedAt.duration(to: .now)), privacy: .public)") }
            }
            try Task.checkCancellation()
            let result = input.withCString { psrc_mobile_call($0) }
            guard let result else { throw PSRCBridgeError.operationFailed("internal") }
            defer { psrc_mobile_free(result) }
            let output = Data(String(cString: result).utf8)
            let envelope: RustEnvelope<T>
            do { envelope = try JSONDecoder().decode(RustEnvelope<T>.self, from: output) }
            catch {
                if recordsPairing { logger.error("action=\(action, privacy: .public) error=pairing_response phase=decode") }
                throw PSRCBridgeError.operationFailed(recordsPairing ? "pairing_response" : "invalid_response")
            }
            if let error = envelope.error {
                if recordsPairing { logger.error("action=\(action, privacy: .public) error=\(PSTrace.reason(error), privacy: .public)") }
                if recordsPairing, let diagnostic = envelope.diagnostic {
                    logger.error("action=\(action, privacy: .public) \(diagnostic.logSummary, privacy: .public)")
                }
                if error == "cancelled" { throw CancellationError() }
                if error == "authorization_rejected" { throw PSRCBridgeError.psnAuthenticationRequired }
                if error.hasPrefix("remote_service_"), let diagnostic = envelope.diagnostic {
                    throw PSRCBridgeError.psnServiceRejected(diagnostic)
                }
                throw PSRCBridgeError.operationFailed(error)
            }
            guard let value = envelope.result else { throw PSRCBridgeError.operationFailed("invalid_response") }
            if recordsPairing { logger.notice("action=\(action, privacy: .public) phase=credential_received") }
            return value
        }
        let observer = onProgress.map { onProgress in
            Task {
                var previous: PSRemotePairingStage?
                while !Task.isCancelled {
                    let stage = operationID.withCString { psrc_mobile_progress($0) }
                    if let stage = PSRemotePairingStage(rawValue: stage), stage != previous {
                        previous = stage
                        PSTrace.record(domain, "pairingStageChanged", .network, ["stage": .count(stage.rawValue)], operation: operationID, attempt: attempt)
                        await onProgress(stage)
                    }
                    try? await Task.sleep(for: .milliseconds(120))
                }
            }
        }
        defer { observer?.cancel() }
        do {
            let value = try await withTaskCancellationHandler {
                let result = try await worker.value
                if Task.isCancelled, let handle = result as? PSNativeSessionHandle {
                    await Task.detached { try? await handle.close(putToSleep: false) }.value
                }
                try Task.checkCancellation()
                return result
            } onCancel: {
                worker.cancel()
                operationID.withCString { psrc_mobile_cancel($0) }
            }
            PSTrace.record(domain, "requestCompleted", .lifecycle, [
                "action": .string(action), "elapsedMs": .measurement((ProcessInfo.processInfo.systemUptime - started) * 1000)
            ], importance: importance, operation: operationID, attempt: attempt)
            return value
        } catch {
            var evidence: PSTraceFields = [
                "action": .string(action), "reason": .string(PSTrace.failureCode(error)),
                "elapsedMs": .measurement((ProcessInfo.processInfo.systemUptime - started) * 1000)
            ]
            if case PSRCBridgeError.psnServiceRejected(let failure) = error {
                evidence["operation"] = .string(failure.operation)
                evidence["httpStatus"] = .count(failure.status)
                evidence["serviceCode"] = failure.serviceCode.map(PSTraceValue.string) ?? .null
                evidence["responseKind"] = .string(failure.responseKind)
            }
            PSTrace.record(domain, error is CancellationError ? "requestCancelled" : "requestFailed", .lifecycle, evidence,
                           importance: .essential, operation: operationID, attempt: attempt)
            throw error
        }
    }
    private struct RustEnvelope<T: Decodable & Sendable>: Decodable, Sendable {
        let result: T?
        let error: String?
        let diagnostic: PSPsnRequestFailure?
    }
}

struct PSRCNativeRustBridge: PSRCRustBridge {
    let usesNativeStreaming = true
    let supportsStreaming = true
    let supportsAutomaticRemotePairing = true
    let runtimeModeLabel = "Rust Native"
    let vault: PSRCSecureVault
    init(vault: PSRCSecureVault = PSRCSecureVault()) { self.vault = vault }

    func scanLANHosts() async throws -> [PSConsoleHost] {
        let facts: [LANFact] = try await PSRCNativeCall.invoke("scan")
        return facts.map { fact in
            var host = PSConsoleHost.candidate(name: fact.nickname, address: fact.ipAddress, model: fact.model)
            host = host.withIdentity(id: fact.id, identifier: fact.hostIdentifier)
            host.powerState = fact.powerState
            host.firmwareTier = fact.firmwareTier
            host.protocolVersion = fact.protocolVersion
            host.registrationPort = fact.registrationPort
            host.runningAppName = fact.runningAppName
            host.runningAppTitleID = fact.runningAppTitleID
            host.discoverySource = .lanDDP
            host.lanAddress = fact.ipAddress
            host.lastSeenAt = Date()
            return host
        }
    }
    func probeHostReady(host: PSConsoleHost) async throws -> Bool {
        try await PSRCNativeCall.invoke("probeReady", fields: ["address": host.ipAddress, "platform": host.model.isPS5Family ? "ps5" : "ps4"])
    }
    func syncPSNRemoteHosts(account: PSNAccountProfile) async throws -> [PSConsoleHost] {
        // 账号 Store 持有授权并通过共享服务查询，此端口保留兼容边界。
        throw PSRCBridgeError.psnAuthenticationRequired
    }
    func sendWakePacket(host: PSConsoleHost) async throws -> PSHostPowerState {
        guard let ref = host.credentialReference, let bytes = try vault.read("pairing.\(ref)") else { throw PSRCBridgeError.operationFailed("invalid_credential") }
        let artifact = try JSONDecoder().decode(PairingArtifact.self, from: bytes)
        let _: Bool = try await PSRCNativeCall.invoke("wake", fields: ["address": host.ipAddress, "platform": host.model.isPS5Family ? "ps5" : "ps4", "key": artifact.rpRegistKey])
        // 唤醒只确认提交，电源状态由下一次发现确认。
        return host.powerState
    }
    func prepareRegistration(draft: PSRegistrationDraft) async throws {
        let _: String = try await PSRCNativeCall.invoke("validateAddress", fields: ["address": draft.hostAddress])
    }
    func submitRegistrationCredentials(draft: PSRegistrationDraft) async throws {
        guard draft.pairingPin8Digits.count == 8, draft.pairingPin8Digits.utf8.allSatisfy({ (48...57).contains($0) }) else { throw PSRCBridgeError.operationFailed("invalid_pin") }
        if draft.firmwareTier == .ps4Below7 || draft.firmwareTier == .ps4_7 {
            guard !draft.psnOnlineID.isEmpty else { throw PSRCBridgeError.operationFailed("account_required") }
        } else {
            guard Data(base64Encoded: draft.psnAccountIDBase64)?.count == 8 else { throw PSRCBridgeError.operationFailed("account_required") }
        }
    }
    func finalizeRegistration(draft: PSRegistrationDraft) async throws -> PSConsoleHost {
        let id = draft.targetHostID ?? UUID().uuidString
        let oldPS4 = draft.firmwareTier == .ps4Below7 || draft.firmwareTier == .ps4_7
        let profile: String = switch draft.firmwareTier { case .ps5: "ps5V1"; case .ps4AtLeast8: "ps4V10"; case .ps4_7: "ps4V9"; case .ps4Below7: "ps4V8" }
        let request = RustPairingDraft(hostId: id, hostName: draft.nickname, address: draft.hostAddress, platform: draft.firmwareTier == .ps5 ? "ps5" : "ps4", mode: "lanPin", profile: profile, registrationPort: draft.registrationPort, sessionPort: draft.registrationPort, accountKind: oldPS4 ? "onlineId" : "accountId")
        let encoded = String(decoding: try JSONEncoder().encode(request), as: UTF8.self)
        let artifact: PairingArtifact = try await PSRCNativeCall.invoke("pair", fields: ["draft": encoded, "pin": draft.pairingPin8Digits, "account": oldPS4 ? draft.psnOnlineID : draft.psnAccountIDBase64])
        try Task.checkCancellation()
        guard !artifact.rpKey.isEmpty, !artifact.rpRegistKey.isEmpty, !artifact.serverMac.isEmpty else { throw PSRCBridgeError.operationFailed("pairing_failed") }
        var host = PSConsoleHost.candidate(name: draft.nickname, address: draft.hostAddress, model: draft.firmwareTier == .ps5 ? .ps5 : .ps4)
        host = host.withIdentity(id: id, identifier: artifact.serverMac)
        host.firmwareTier = draft.firmwareTier
        host.pairingAccountID = oldPS4 ? draft.psnOnlineID : draft.psnAccountIDBase64
        host.isRegistered = true
        host.registrationPort = draft.registrationPort
        return try persistPairing(artifact, host: host)
    }
    func pairRemote(host: PSConsoleHost, authorization: PSRemotePairingAuthorization, progress: @escaping @MainActor @Sendable (PSRemotePairingStage) -> Void) async throws -> PSConsoleHost {
        guard host.model.isPS5Family, let device = host.psnDUID, host.psnAccountID == authorization.accountID, host.psnRemotePlayEnabled != false else { throw PSRCBridgeError.operationFailed("remote_identity") }
        let directory = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true).appendingPathComponent("PSRC/RemotePairing", isDirectory: true)
        let artifact: PairingArtifact = try await PSRCNativeCall.invoke("pairRemote", fields: ["hostID": host.id, "device": device, "account": authorization.accountID, "accessToken": authorization.accessToken, "storageDirectory": directory.path], onProgress: progress)
        try Task.checkCancellation()
        var result = host
        result.hostIdentifier = artifact.serverMac
        result.pairingAccountID = authorization.accountID
        result.isRegistered = true
        return try persistPairing(artifact, host: result)
    }
    private func persistPairing(_ artifact: PairingArtifact, host: PSConsoleHost) throws -> PSConsoleHost {
        guard !artifact.rpKey.isEmpty, !artifact.rpRegistKey.isEmpty, !artifact.serverMac.isEmpty else { throw PSRCBridgeError.operationFailed("pairing_failed") }
        let reference = UUID().uuidString
        let key = "pairing.\(reference)"
        do {
            try vault.write(try JSONEncoder().encode(artifact), key: key)
            guard let saved = try vault.read(key), try JSONDecoder().decode(PairingArtifact.self, from: saved).rpKey == artifact.rpKey else { throw PSRCBridgeError.secureStorage }
        } catch { try? vault.delete(key); throw error }
        var result = host
        result.credentialReference = reference
        return result
    }
    func openSession(host: PSConsoleHost, video: PSVideoTargetConfig) async throws -> PSStreamTelemetry { throw PSRCBridgeError.capabilityUnavailable }
    func verifyConsoleLoginPin(_ pin: String, host: PSConsoleHost) async throws -> Bool { throw PSRCBridgeError.capabilityUnavailable }
    func disconnectSession(host: PSConsoleHost, putToSleep: Bool) async {}

    private struct LANFact: Decodable, Sendable {
        let id: String, nickname: String, ipAddress: String, hostIdentifier: String, protocolVersion: String
        let model: PSConsoleModel
        let firmwareTier: PSFirmwareTier
        let powerState: PSHostPowerState
        let registrationPort: Int
        let runningAppName: String?, runningAppTitleID: String?
    }
    private struct RustPairingDraft: Encodable {
        let hostId: String, hostName: String, address: String, platform: String, mode: String, profile: String
        let registrationPort: Int, sessionPort: Int
        let accountKind: String
    }
    struct PairingArtifact: Codable, Sendable {
        let rpRegistKey: String, rpKey: String, serverMac: String
        let rpKeyType: UInt32
    }
}
