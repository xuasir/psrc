import Foundation
import VideoToolbox

struct PSNativeSessionHandle: Decodable, Sendable {
    let session: UInt64
    let generation: UInt64
    var traceAttempt: String?

    func command(_ action: String, fields: [String: String] = [:]) async throws {
        var request = fields; request["session"] = String(session)
        request["traceAttempt"] = traceAttempt
        let _: Bool = try await PSRCNativeCall.invoke(action, fields: request)
    }
    func close(putToSleep: Bool) async throws {
        try await command("sessionClose", fields: ["sleep": String(putToSleep)])
    }
}

struct PSNativeSessionStatus: Decodable, Equatable, Sendable {
    struct Snapshot: Decodable, Equatable, Sendable {
        struct Recovery: Decodable, Equatable, Sendable {
            let interrupted: Bool
            let resumeAttempt: Int
            let resumeAttemptLimit: Int
            let interruptionReason: String?
        }
        let phase: String
        let controlReady: Bool
        let message: String?
        let recovery: Recovery
    }
    let snapshot: Snapshot
    let loginPinRequested: Bool?
    let paused: Bool
    let displayProhibited: Bool
    let route: String
    let rttMs: Double?
    let bitrateKbps: Double
    let receivedPackets: UInt64
    let lostPackets: UInt64
    let recoveredUnits: UInt64
    let lostFrames: UInt64
    let queueDropped: UInt64
    var idrRequests: UInt64?
    var assemblyFailures: UInt64?
    var referenceFailures: UInt64?
    var bitstreamFailures: UInt64?
    var clockNs: UInt64?
    let protocolDropped: UInt64
    var probeStatus: String?
    var probeSamples: Int?
    var videoBytes: UInt64?
    var videoFrames: UInt64?

    func hasSameControlState(as previous: Self?) -> Bool {
        guard let previous else { return false }
        return snapshot == previous.snapshot && loginPinRequested == previous.loginPinRequested &&
            paused == previous.paused && displayProhibited == previous.displayProhibited && route == previous.route
    }

    var measuredRTT: Double? {
        guard probeStatus == "measured" || probeStatus == "partial",
              let probeSamples, probeSamples > 0, let rttMs, rttMs.isFinite, rttMs >= 0 else { return nil }
        return rttMs
    }
}

/// 生产配置使用已有配对产物，远程授权由账号 Store 提供。
struct PSNativeSessionConfiguration: Encodable, Sendable {
    struct Credential: Codable, Sendable {
        var rpRegistKey: String
        var rpKey: String
        var rpKeyType: UInt32
        var serverMac: String
        var completedAt: String
    }
    struct Video: Encodable, Sendable {
        let width: Int, height: Int, fps: Int, bitrateKbps: Int
        let codec: String
    }
    struct Network: Encodable, Sendable {
        let audioPrefill: Int
        let audioWaitMs: Int
        let videoWaitMs: Int
        let maxReportedLoss: Double?
        let requestIdrOnFecFailure: Bool
    }
    struct Audio: Encodable, Sendable {
        let voiceProcessing: Bool
        let microphoneGain: Double
        let audioBufferMs: Int
    }
    struct Remote: Encodable, Sendable {
        let accountId: String, accessToken: String, device: String?, storageDirectory: String
    }
    let hostId: String, hostName: String, address: String, profile: String
    let sessionPort: Int
    let credential: Credential
    let video: Video
    let avMode: String
    let audio: Audio
    let network: Network
    let remote: Remote?

    static func effectiveVideo(_ requested: PSVideoTargetConfig, host: PSConsoleHost) -> PSVideoTargetConfig {
        var result = requested
        if !host.model.isPS5Family || !VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC) { result.codec = .h264 }
        return result
    }
}

extension PSRCNativeRustBridge {
    func prepareNativeSession(host: PSConsoleHost, video: PSVideoTargetConfig, audio: PSAudioNetworkSettings, remote: PSRemotePairingAuthorization?) async throws -> PSNativeSessionHandle {
        let config = try nativeSessionConfiguration(host: host, video: video, audio: audio, remote: remote)
        var handle: PSNativeSessionHandle = try await PSRCNativeCall.invoke("sessionOpen", fields: ["config": String(decoding: try JSONEncoder().encode(config), as: UTF8.self)])
        handle.traceAttempt = PSTrace.attemptID
        return handle
    }

    func nativeSessionConfiguration(host: PSConsoleHost, video: PSVideoTargetConfig, audio: PSAudioNetworkSettings, remote: PSRemotePairingAuthorization?) throws -> PSNativeSessionConfiguration {
        guard host.isRegistered, let reference = host.credentialReference,
              let data = try vault.read("pairing.\(reference)") else { throw PSRCBridgeError.operationFailed("invalid_credential") }
        let artifact = try JSONDecoder().decode(PairingArtifact.self, from: data)
        let credential = PSNativeSessionConfiguration.Credential(rpRegistKey: artifact.rpRegistKey, rpKey: artifact.rpKey, rpKeyType: artifact.rpKeyType, serverMac: artifact.serverMac, completedAt: ISO8601DateFormatter().string(from: Date()))
        let remoteConfig: PSNativeSessionConfiguration.Remote?
        if let remote {
            guard host.hasPSNRoute, host.pairingAccountID == remote.accountID,
                  host.psnAccountID == nil || host.psnAccountID == remote.accountID,
                  host.psnRemotePlayEnabled != false else { throw PSRCBridgeError.operationFailed("remote_identity") }
            let device: String?
            if host.model.isPS5Family {
                guard host.psnAccountID == remote.accountID, let duid = host.psnDUID,
                      duid.count == 64, duid.utf8.allSatisfy({ (48...57).contains($0) || (65...70).contains($0) || (97...102).contains($0) }) else { throw PSRCBridgeError.operationFailed("remote_identity") }
                device = duid
            } else { device = nil }
            let directory = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true).appendingPathComponent("PSRC/RemotePairing", isDirectory: true)
            remoteConfig = .init(accountId: remote.accountID, accessToken: remote.accessToken, device: device, storageDirectory: directory.path)
        } else { remoteConfig = nil }
        let effective = PSNativeSessionConfiguration.effectiveVideo(video, host: host)
        let dimensions: (Int, Int) = switch effective.resolution {
        case .p360: (640, 360)
        case .p540: (960, 540)
        case .p720: (1280, 720)
        case .p1080: (1920, 1080)
        }
        let profile = switch host.firmwareTier { case .ps5: "ps5V1"; case .ps4AtLeast8: "ps4V10"; case .ps4_7: "ps4V9"; case .ps4Below7: "ps4V8" }
        let codec = switch effective.codec { case .h264: "h264"; case .h265: "hevc"; case .h265HDR: "hevcHdr" }
        return PSNativeSessionConfiguration(hostId: host.id, hostName: host.nickname, address: host.ipAddress, profile: profile, sessionPort: host.registrationPort, credential: credential,
            video: .init(width: dimensions.0, height: dimensions.1, fps: effective.fps.rawValue, bitrateKbps: Int((effective.bitrateMbps * 1000).rounded()), codec: codec),
            avMode: audio.avMode.rawValue, audio: .init(voiceProcessing: audio.voiceProcessingEnabled, microphoneGain: audio.microphoneGain, audioBufferMs: audio.audioBufferMs), network: .init(audioPrefill: 1, audioWaitMs: 12, videoWaitMs: 50, maxReportedLoss: audio.maxReportedPacketLossPercent > 0 ? Double(audio.maxReportedPacketLossPercent) / 100 : nil, requestIdrOnFecFailure: audio.requestIDROnFECFailure), remote: remoteConfig)
    }

    func commitSessionCredential(_ packet: PSNativeMediaPacket, host: PSConsoleHost) async throws {
        struct Envelope: Decodable { let hostID: String; let record: PSNativeSessionConfiguration.Credential }
        let envelope = try packet.decodeMetadata(Envelope.self)
        guard envelope.hostID == host.id, let reference = host.credentialReference else { throw PSRCBridgeError.operationFailed("remote_identity") }
        let artifact = PairingArtifact(rpRegistKey: envelope.record.rpRegistKey, rpKey: envelope.record.rpKey, serverMac: envelope.record.serverMac, rpKeyType: envelope.record.rpKeyType)
        let key = "pairing.\(reference)"
        guard let previousData = try vault.read(key) else { throw PSRCBridgeError.secureStorage }
        let previous = try JSONDecoder().decode(PairingArtifact.self, from: previousData)
        func mac(_ value: String) -> String { value.replacingOccurrences(of: ":", with: "").replacingOccurrences(of: "-", with: "").lowercased() }
        let expectedMAC = mac(previous.serverMac), receivedMAC = mac(artifact.serverMac)
        guard expectedMAC.count == 12, expectedMAC.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }), expectedMAC == receivedMAC else {
            throw PSRCBridgeError.operationFailed("remote_console_mismatch")
        }
        try vault.write(try JSONEncoder().encode(artifact), key: key)
        guard let saved = try vault.read(key), try JSONDecoder().decode(PairingArtifact.self, from: saved).rpKey == artifact.rpKey else { throw PSRCBridgeError.secureStorage }
    }
}

