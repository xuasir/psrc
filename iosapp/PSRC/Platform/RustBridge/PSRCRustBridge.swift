import Foundation

// MARK: - 面向 crates/* 的 UniFFI / Rust 领域桥接协议边界

protocol PSRCDiscoveryPort: Sendable {
    func probeHostReady(host: PSConsoleHost) async throws -> Bool
    func scanLANHosts() async throws -> [PSConsoleHost]
    func syncPSNRemoteHosts(account: PSNAccountProfile) async throws -> [PSConsoleHost]
    func sendWakePacket(host: PSConsoleHost) async throws -> PSHostPowerState
}

protocol PSRCRegistryPort: Sendable {
    func prepareRegistration(draft: PSRegistrationDraft) async throws
    func submitRegistrationCredentials(draft: PSRegistrationDraft) async throws
    func finalizeRegistration(draft: PSRegistrationDraft) async throws -> PSConsoleHost
    func pairRemote(host: PSConsoleHost, authorization: PSRemotePairingAuthorization, progress: @escaping @MainActor @Sendable (PSRemotePairingStage) -> Void) async throws -> PSConsoleHost
}

protocol PSRCSessionPort: Sendable {
    func prepareNativeSession(host: PSConsoleHost, video: PSVideoTargetConfig, audio: PSAudioNetworkSettings, remote: PSRemotePairingAuthorization?) async throws -> PSNativeSessionHandle
    func commitSessionCredential(_ packet: PSNativeMediaPacket, host: PSConsoleHost) async throws
    func openSession(host: PSConsoleHost, video: PSVideoTargetConfig) async throws -> PSStreamTelemetry
    func verifyConsoleLoginPin(_ pin: String, host: PSConsoleHost) async throws -> Bool
    func disconnectSession(host: PSConsoleHost, putToSleep: Bool) async
}

protocol PSRCRustBridge: PSRCDiscoveryPort, PSRCRegistryPort, PSRCSessionPort, Sendable {
    var usesNativeStreaming: Bool { get }
    var runtimeModeLabel: String { get }
    var supportsStreaming: Bool { get }
    var supportsAutomaticRemotePairing: Bool { get }
}

enum PSRCBridgeError: Error, Equatable, Sendable {
    case registrationRejected(PSRegistrationRejection)
    case discoveryUnavailable(String)
    case psnAuthenticationRequired
    case networkTimeout
    case capabilityUnavailable
    case secureStorage
    case operationFailed(String)
    case psnServiceRejected(PSPsnRequestFailure)
}

/// Rust 只传递接口名、状态和有限服务错误码，诊断继续使用现有日志模型。
struct PSPsnRequestFailure: Decodable, Equatable, Sendable {
    let operation: String
    let status: UInt16
    let serviceCode: String?
    let responseKind: String

    var logSummary: String {
        "interface=\(operation) http=\(status) service_code=\(serviceCode ?? "unknown") response=\(responseKind)"
    }
}

extension PSRCRustBridge {
    func probeHostReady(host: PSConsoleHost) async throws -> Bool {
        try await scanLANHosts().contains { $0.hostIdentifier == host.hostIdentifier && $0.powerState == .online }
    }
    var usesNativeStreaming: Bool { false }
    func prepareNativeSession(host: PSConsoleHost, video: PSVideoTargetConfig, audio: PSAudioNetworkSettings, remote: PSRemotePairingAuthorization?) async throws -> PSNativeSessionHandle { throw PSRCBridgeError.capabilityUnavailable }
    func commitSessionCredential(_ packet: PSNativeMediaPacket, host: PSConsoleHost) async throws { throw PSRCBridgeError.capabilityUnavailable }
    var supportsStreaming: Bool { false }
    var supportsAutomaticRemotePairing: Bool { false }
    func pairRemote(host: PSConsoleHost, authorization: PSRemotePairingAuthorization, progress: @escaping @MainActor @Sendable (PSRemotePairingStage) -> Void) async throws -> PSConsoleHost {
        throw PSRCBridgeError.capabilityUnavailable
    }
}

struct PSRemotePairingAuthorization: Sendable {
    let accountID: String
    let accessToken: String
}
enum PSRemotePairingStage: UInt8, Sendable {
    case opening = 1, connecting, registering, cleaning
    var titleKey: String {
        switch self {
        case .opening: return "host.remote.opening"
        case .connecting: return "host.remote.connecting"
        case .registering: return "host.remote.registering"
        case .cleaning: return "host.remote.cleaning"
        }
    }
}

// MARK: - 预览与离线交互桥接实现（真实状态机，待后续 UniFFI 适配器替换）

struct LocalPreviewPSRCBridge: PSRCRustBridge {
    let supportsStreaming = true
    let runtimeModeLabel = "Local Preview Bridge (UniFFI Ready)"
    let simulatedLatencyMs: UInt64

    init(simulatedLatencyMs: UInt64 = 180) {
        self.simulatedLatencyMs = simulatedLatencyMs
    }

    func scanLANHosts() async throws -> [PSConsoleHost] {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        let now = Date()
        return [
            PSConsoleHost(
                id: "host-ps5-pro-livingroom",
                nickname: "客厅 PS5 Pro",
                model: .ps5Pro,
                firmwareTier: .ps5,
                ipAddress: "192.168.1.48",
                hostIdentifier: "C8:63:F1:4A:90:12",
                powerState: .online,
                isRegistered: true,
                isHidden: false,
                autoConnect: false,
                discoverySource: .lanDDP,
                confidence: .high,
                protocolVersion: "DDP v0300",
                runningAppName: "Astro Bot",
                runningAppTitleID: "PPSA21564",
                loginPin: nil,
                lastSeenAt: now
            ),
            PSConsoleHost(
                id: "host-ps5-study",
                nickname: "书房 PS5",
                model: .ps5,
                firmwareTier: .ps5,
                ipAddress: "192.168.1.62",
                hostIdentifier: "C8:63:F1:82:11:09",
                powerState: .standby,
                isRegistered: true,
                isHidden: false,
                autoConnect: false,
                discoverySource: .merged,
                confidence: .high,
                protocolVersion: "DDP v0300",
                runningAppName: nil,
                runningAppTitleID: nil,
                loginPin: "0421",
                lastSeenAt: now.addingTimeInterval(-30)
            ),
            PSConsoleHost(
                id: "host-ps4-pro-bedroom",
                nickname: "卧室 PS4 Pro",
                model: .ps4Pro,
                firmwareTier: .ps4AtLeast8,
                ipAddress: "192.168.1.91",
                hostIdentifier: "70:9E:29:C4:38:FA",
                powerState: .online,
                isRegistered: false,
                isHidden: false,
                autoConnect: false,
                discoverySource: .lanDDP,
                confidence: .medium,
                protocolVersion: "DDP v0200",
                runningAppName: "Bloodborne",
                runningAppTitleID: "CUSA00900",
                loginPin: nil,
                lastSeenAt: now.addingTimeInterval(-60)
            )
        ].map { host in var copy = host; copy.lanAddress = host.ipAddress; return copy }
    }

    func syncPSNRemoteHosts(account: PSNAccountProfile) async throws -> [PSConsoleHost] {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        guard account.status == .valid || account.status == .expiringSoon else {
            throw PSRCBridgeError.psnAuthenticationRequired
        }
        return [
            PSConsoleHost(
                id: "host-ps5-pro-livingroom",
                nickname: "客厅 PS5 Pro",
                model: .ps5Pro,
                firmwareTier: .ps5,
                ipAddress: "192.168.1.48",
                hostIdentifier: "C8:63:F1:4A:90:12",
                powerState: .online,
                isRegistered: true,
                isHidden: false,
                autoConnect: false,
                discoverySource: .merged,
                confidence: .high,
                protocolVersion: "DDP v0300",
                runningAppName: "Astro Bot",
                runningAppTitleID: "PPSA21564",
                loginPin: nil,
                lastSeenAt: Date()
            )
        ]
    }

    func sendWakePacket(host: PSConsoleHost) async throws -> PSHostPowerState {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        return .online
    }

    func prepareRegistration(draft: PSRegistrationDraft) async throws {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        let trimmedAddress = draft.hostAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedAddress.isEmpty else {
            throw PSRCBridgeError.registrationRejected(
                PSRegistrationRejection(
                    code: "REG_EMPTY_HOST",
                    titleKey: "registration.error.invalid_host.title",
                    detailKey: "registration.error.invalid_host.detail",
                    recovery: .restartRegistration
                )
            )
        }
    }

    func submitRegistrationCredentials(draft: PSRegistrationDraft) async throws {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        let pin = draft.pairingPin8Digits.filter(\.isNumber)
        guard pin.count == 8 else {
            throw PSRCBridgeError.registrationRejected(
                PSRegistrationRejection(
                    code: "REG_PIN_LENGTH",
                    titleKey: "registration.error.invalid_pin.title",
                    detailKey: "registration.error.invalid_pin.detail",
                    recovery: .retryFinalize
                )
            )
        }

        // 约定测试用 PIN "00000000" 触发可重试拒绝，便于验证错误恢复链路与单元测试。
        if pin == "00000000" {
            throw PSRCBridgeError.registrationRejected(
                PSRegistrationRejection(
                    code: "REG_PIN_REJECTED",
                    titleKey: "registration.error.pin_rejected.title",
                    detailKey: "registration.error.pin_rejected.detail",
                    recovery: .retryFinalize
                )
            )
        }

        // 约定测试用 PIN "99999999" 触发协议会话重置拒绝。
        if pin == "99999999" {
            throw PSRCBridgeError.registrationRejected(
                PSRegistrationRejection(
                    code: "REG_HANDSHAKE_EXPIRED",
                    titleKey: "registration.error.handshake_expired.title",
                    detailKey: "registration.error.handshake_expired.detail",
                    recovery: .restartRegistration
                )
            )
        }

        let accountID = draft.psnAccountIDBase64.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !accountID.isEmpty else {
            throw PSRCBridgeError.registrationRejected(
                PSRegistrationRejection(
                    code: "REG_ACCOUNT_REQUIRED",
                    titleKey: "registration.error.account_required.title",
                    detailKey: "registration.error.account_required.detail",
                    recovery: .restartRegistration
                )
            )
        }
    }

    func finalizeRegistration(draft: PSRegistrationDraft) async throws -> PSConsoleHost {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        let hostAddress = draft.hostAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedModel: PSConsoleModel = draft.firmwareTier == .ps5 ? .ps5 : .ps4Pro
        let resolvedName = draft.nickname.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "\(resolvedModel.badgeText) (\(hostAddress))"
            : draft.nickname.trimmingCharacters(in: .whitespacesAndNewlines)

        return PSConsoleHost(
            id: draft.targetHostID ?? "host-registered-\(UUID().uuidString.prefix(8))",
            nickname: resolvedName,
            model: resolvedModel,
            firmwareTier: draft.firmwareTier,
            ipAddress: hostAddress,
            hostIdentifier: "PS-\(UUID().uuidString.prefix(8).uppercased())",
            powerState: .online,
            isRegistered: true,
            isHidden: false,
            autoConnect: false,
            discoverySource: .manual,
            confidence: .high,
            protocolVersion: draft.firmwareTier.protocolVersion,
            runningAppName: nil,
            runningAppTitleID: nil,
            loginPin: draft.consoleLoginPin4Digits.isEmpty ? nil : draft.consoleLoginPin4Digits,
            lastSeenAt: Date()
        )
    }

    func openSession(host: PSConsoleHost, video: PSVideoTargetConfig) async throws -> PSStreamTelemetry {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        return PSStreamTelemetry(
            fps: Double(video.fps.rawValue),
            bitrateMbps: video.bitrateMbps,
            rttMs: host.discoverySource == .psnRemote ? 28.5 : 7.6,
            packetLossPercent: 0.08,
            droppedFrames: 0,
            lostFrames: 0,
            decodeQueueDepth: 1,
            pendingFrameAgeMs: 2.9,
            codecLabel: video.codec.rawValue,
            resolutionLabel: video.resolution.rawValue
        )
    }

    func verifyConsoleLoginPin(_ pin: String, host: PSConsoleHost) async throws -> Bool {
        if simulatedLatencyMs > 0 {
            try await Task.sleep(for: .milliseconds(simulatedLatencyMs))
        }
        let digits = pin.filter(\.isNumber)
        if let expected = host.loginPin, !expected.isEmpty {
            return digits == expected
        }
        return digits.count == 4
    }

    func disconnectSession(host: PSConsoleHost, putToSleep: Bool) async {
        if simulatedLatencyMs > 0 {
            try? await Task.sleep(for: .milliseconds(min(simulatedLatencyMs, 80)))
        }
    }
}
