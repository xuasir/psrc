import Foundation

// MARK: - 主机与发现领域模型

enum PSConsoleModel: String, CaseIterable, Identifiable, Codable, Sendable {
    case ps5Pro
    case ps5
    case ps4Pro
    case ps4

    var id: String { rawValue }

    var badgeText: String {
        switch self {
        case .ps5Pro: return "PS5 Pro"
        case .ps5: return "PS5"
        case .ps4Pro: return "PS4 Pro"
        case .ps4: return "PS4"
        }
    }

    var isPS5Family: Bool {
        self == .ps5 || self == .ps5Pro
    }
}

enum PSFirmwareTier: String, CaseIterable, Identifiable, Codable, Sendable {
    case ps5
    case ps4AtLeast8
    case ps4_7
    case ps4Below7

    var id: String { rawValue }

    var localizationKey: String {
        switch self {
        case .ps5: return "firmware.ps5"
        case .ps4AtLeast8: return "firmware.ps4_ge_8"
        case .ps4_7: return "firmware.ps4_7"
        case .ps4Below7: return "firmware.ps4_lt_7"
        }
    }

    var protocolVersion: String {
        switch self {
        case .ps5: return "DDP v0300"
        case .ps4AtLeast8: return "DDP v0200"
        case .ps4_7: return "DDP v0200"
        case .ps4Below7: return "DDP v0100"
        }
    }
}

enum PSHostPowerState: String, Codable, Sendable {
    case online
    case standby
    case offline
    case unknown
    var localizationKey: String {
        switch self {
        case .online: "host.power.online"
        case .standby: "host.power.standby"
        case .offline: "host.power.offline"
        case .unknown: "host.power.unknown"
        }
    }
}

enum PSHostDiscoverySource: String, Codable, Sendable {
    case lanDDP
    case manual
    case psnRemote
    case merged

    var localizationKey: String {
        switch self {
        case .lanDDP: return "discovery.source.lan_ddp"
        case .manual: return "discovery.source.manual"
        case .psnRemote: return "discovery.source.psn_remote"
        case .merged: return "discovery.source.merged"
        }
    }
}

enum PSHostConfidence: String, Codable, Sendable {
    case high
    case medium
    case low

    var localizationKey: String {
        switch self {
        case .high: return "discovery.confidence.high"
        case .medium: return "discovery.confidence.medium"
        case .low: return "discovery.confidence.low"
        }
    }
}

struct PSConsoleHost: Identifiable, Hashable, Codable, Sendable {
    var id: String
    var nickname: String
    var model: PSConsoleModel
    var firmwareTier: PSFirmwareTier
    var ipAddress: String
    var hostIdentifier: String
    var powerState: PSHostPowerState
    var isRegistered: Bool
    var isHidden: Bool
    var autoConnect: Bool
    var discoverySource: PSHostDiscoverySource
    var confidence: PSHostConfidence
    var protocolVersion: String
    var runningAppName: String?
    var runningAppTitleID: String?
    var loginPin: String?
    var lastSeenAt: Date

    var lanAddress: String? = nil
    var directAddresses: [String]? = nil
    var psnDUID: String? = nil
    var psnAccountID: String? = nil
    var psnRemotePlayEnabled: Bool? = nil
    var credentialReference: String? = nil
    var pairingAccountID: String? = nil
    var registrationPort: Int = 9295
    /// 用户手动指定非局域网默认地址后设为 true，防止后续 LAN DDP 静默覆盖。
    var preferredDirectAddressLocked: Bool? = nil

    var isDirectAddressLocked: Bool {
        get { preferredDirectAddressLocked ?? false }
        set { preferredDirectAddressLocked = newValue ? true : nil }
    }

    var preferredDirectAddress: String? {
        ([ipAddress] + (directAddresses ?? []))
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .first { !$0.isEmpty }
    }
    var hasDirectRoute: Bool { preferredDirectAddress != nil }
    var hasNonLANDirectAddress: Bool {
        let candidates = ([ipAddress] + (directAddresses ?? []))
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return candidates.contains { !Self.isPrivateLANAddress($0) }
    }
    func resolvedDirectAddress(preferLAN: Bool) -> String? {
        if preferLAN && hasFreshLAN && !isDirectAddressLocked,
           let lan = lanAddress?.trimmingCharacters(in: .whitespacesAndNewlines), !lan.isEmpty {
            return lan
        }
        if !preferLAN, let preferred = preferredDirectAddress {
            if !Self.isPrivateLANAddress(preferred) { return preferred }
            if let external = (directAddresses ?? [])
                .map({ $0.trimmingCharacters(in: .whitespacesAndNewlines) })
                .first(where: { !$0.isEmpty && !Self.isPrivateLANAddress($0) }) {
                return external
            }
        }
        return preferredDirectAddress
    }
    var hasPSNRoute: Bool {
        guard psnRemotePlayEnabled != false else { return false }
        if model.isPS5Family { return psnDUID != nil }
        // PSN 按账号连接主 PS4，目标身份由已有配对凭据确认。
        return firmwareTier == .ps4AtLeast8 && isRegistered && credentialReference != nil &&
            pairingAccountID.flatMap { Data(base64Encoded: $0) }.map { $0.count == 8 && $0.contains { $0 != 0 } } == true
    }
    var hasFreshLAN: Bool { lanAddress != nil && Date().timeIntervalSince(lastSeenAt) < 90 }
    var primaryActionKind: PSHostPrimaryAction {
        if !isRegistered { return .register }
        if powerState == .standby && hasFreshLAN { return .wakeAndConnect }
        return hasDirectRoute || hasPSNRoute ? .connect : .check
    }
    var routeLabelKey: String { routeLabelKey(psnAvailable: true) }
    func routeLabelKey(psnAvailable: Bool) -> String {
        if hasFreshLAN { return "host.route.lan" }
        if PSStreamConnectionRoute.automatic.usesPSN(for: self, psnAvailable: psnAvailable) && hasPSNRoute {
            return "host.route.psn"
        }
        if hasDirectRoute { return "host.route.direct" }
        return "host.route.psn"
    }
    var videoTarget: PSStreamTargetProfile { videoTarget(for: .automatic) }
    func videoTarget(for route: PSStreamConnectionRoute, directAddress: String? = nil, psnAvailable: Bool = true) -> PSStreamTargetProfile {
        let usesPSN = (hasDirectRoute || hasPSNRoute) && route.usesPSN(for: self, psnAvailable: psnAvailable)
        if usesPSN { return model.isPS5Family ? .ps5 : .ps4 }
        let targetAddress = (directAddress ?? resolvedDirectAddress(preferLAN: hasFreshLAN))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if let targetAddress, !targetAddress.isEmpty {
            // 局域网私有地址（或当前活跃 LAN 地址）统一命中本地局域网画质，不再受 90 秒发现缓存过期限制。
            let normalizedLAN = lanAddress?.trimmingCharacters(in: .whitespacesAndNewlines)
            if Self.isPrivateLANAddress(targetAddress) || (hasFreshLAN && targetAddress == normalizedLAN) {
                return .local
            }
            return model.isPS5Family ? .ps5 : .ps4
        }
        return hasFreshLAN ? .local : (model.isPS5Family ? .ps5 : .ps4)
    }
    static func isPrivateLANAddress(_ raw: String) -> Bool {
        var host = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !host.isEmpty else { return false }
        if host.hasPrefix("["), let close = host.firstIndex(of: "]") {
            host = String(host[host.index(after: host.startIndex)..<close])
        } else if host.filter({ $0 == ":" }).count == 1, let colon = host.firstIndex(of: ":") {
            host = String(host[..<colon])
        }
        if let zone = host.firstIndex(of: "%") { host = String(host[..<zone]) }
        if host == "localhost" || host == "::1" { return true }
        let ipv4 = host.split(separator: ".", omittingEmptySubsequences: false).compactMap { UInt8($0) }
        if ipv4.count == 4 {
            switch (ipv4[0], ipv4[1]) {
            case (10, _), (127, _): return true
            case (172, 16...31): return true
            case (192, 168), (169, 254): return true
            default: return false
            }
        }
        if host.contains(":") {
            let prefix = host.prefix(4)
            if prefix.hasPrefix("fc") || prefix.hasPrefix("fd") { return true }
            if prefix.hasPrefix("fe8") || prefix.hasPrefix("fe9") || prefix.hasPrefix("fea") || prefix.hasPrefix("feb") { return true }
        }
        return false
    }
    static func candidate(name: String, address: String, model: PSConsoleModel) -> PSConsoleHost {
        PSConsoleHost(id: UUID().uuidString, nickname: name.isEmpty ? model.badgeText : name,
            model: model, firmwareTier: model.isPS5Family ? .ps5 : .ps4AtLeast8,
            ipAddress: address, hostIdentifier: "", powerState: .unknown, isRegistered: false,
            isHidden: false, autoConnect: false, discoverySource: .manual, confidence: .low,
            protocolVersion: "", runningAppName: nil, runningAppTitleID: nil, loginPin: nil, lastSeenAt: .distantPast)
    }
    func withIdentity(id: String, identifier: String) -> PSConsoleHost {
        var copy = self
        copy.id = id
        copy.hostIdentifier = identifier
        return copy
    }
}

enum PSHostPrimaryAction: Sendable, Equatable {
    case connect
    case wakeAndConnect
    case register
    case check
}

// MARK: - 主机注册向导状态机（对齐 crates/psengine-registry）

enum PSRegistrationPhase: String, Equatable, Sendable {
    case idle
    case preparing
    case awaitingPin
    case submittingCredentials
    case finalizing
    case completed
    case failed

    var stepIndex: Int {
        switch self {
        case .idle: return 0
        case .preparing: return 1
        case .awaitingPin: return 2
        case .submittingCredentials: return 3
        case .finalizing: return 4
        case .completed: return 5
        case .failed: return 4
        }
    }
}

enum PSRegistrationRecoveryAction: String, Equatable, Sendable {
    case retryFinalize
    case restartRegistration
}

struct PSRegistrationRejection: Equatable, Sendable {
    let code: String
    let titleKey: String
    let detailKey: String
    let recovery: PSRegistrationRecoveryAction
}

struct PSRegistrationDraft: Equatable, Sendable {
    var targetHostID: String?
    var nickname: String = ""
    var hostAddress: String = ""
    var firmwareTier: PSFirmwareTier = .ps5
    var psnAccountIDBase64: String = ""
    var psnOnlineID: String = ""
    var pairingPin8Digits: String = ""
    var consoleLoginPin4Digits: String = ""
    var broadcastDiscoveryFallback: Bool = true
    var registrationPort: Int = 9295
}

// MARK: - PSN 远程账号与 NAT 打洞

enum PSNAccountStatus: String, Codable, Sendable {
    case signedOut
    case valid
    case expiringSoon
    case expired
}

struct PSNAccountProfile: Equatable, Codable, Sendable {
    var status: PSNAccountStatus
    var onlineID: String
    var accountIDBase64: String
    var regionCode: String
    var tokenExpiresAt: Date?
    var autoRegistrationReady: Bool
    var outOfHomeReady: Bool
}

struct PSNATTraversalConfig: Equatable, Codable, Sendable {
    var forceStunPortGuessing: Bool = false
    var portGuessCount: Int = 75
    var portGuessSocketCount: Int = 250
    var activeRouteSummary: String = "LAN Direct + STUN Auto"
}

// MARK: - 设置模型

enum PSAppearanceMode: String, CaseIterable, Identifiable, Codable, Sendable {
    case system
    case dark
    case light

    var id: String { rawValue }
}

enum PSAppLanguage: String, CaseIterable, Identifiable, Codable, Sendable {
    case system
    case zhHans = "zh-Hans"
    case en

    var id: String { rawValue }
}

enum PSStartupTab: String, CaseIterable, Identifiable, Codable, Sendable {
    static var allCases: [Self] { [.hosts, .remote, .controller, .settings] }
    case hosts
    case remote
    case controller
    case settings

    var id: String { rawValue }
}

enum PSDisconnectAction: String, CaseIterable, Identifiable, Codable, Sendable {
    case none
    case sleepConsole
    case askEveryTime

    var id: String { rawValue }
}

enum PSSuspendAction: String, CaseIterable, Identifiable, Codable, Sendable {
    case pauseOnly
    case disconnect
    case disconnectAndSleep

    var id: String { rawValue }
}

enum PSStreamTargetProfile: String, CaseIterable, Identifiable, Codable, Sendable {
    case ps5
    case ps4
    case local

    var id: String { rawValue }
}

enum PSVideoResolution: String, CaseIterable, Identifiable, Codable, Sendable {
    case p360 = "360p"
    case p540 = "540p"
    case p720 = "720p"
    case p1080 = "1080p"

    var id: String { rawValue }
}

enum PSVideoFPS: Int, CaseIterable, Identifiable, Codable, Sendable {
    case fps30 = 30
    case fps60 = 60

    var id: Int { rawValue }
}

enum PSVideoCodec: String, CaseIterable, Identifiable, Codable, Sendable {
    case h264 = "H.264"
    case h265 = "H.265"
    case h265HDR = "H.265 HDR"

    var id: String { rawValue }
}

enum PSFrameGenerationPacing: String, CaseIterable, Identifiable, Codable, Sendable {
    case lowLatency, balanced, smooth
    var id: Self { self }
    var cycles: Int {
        switch self { case .lowLatency: 1; case .balanced: 2; case .smooth: 3 }
    }
    /// 锚定原帧所需最小目标周期前瞻；低延迟保留 ≥0.65 周期中点计算窗，避免 0 ms 必过 deadline。
    var leadCycles: Double {
        switch self { case .lowLatency: 1.65; case .balanced: 2.0; case .smooth: 3.0 }
    }
    var localizationKey: String { "video.generation.pacing." + rawValue }
}

enum PSFrameGenerationResolution: String, CaseIterable, Identifiable, Codable, Sendable {
    case automatic, p540, p720, p1080
    var id: Self { self }
    var localizationKey: String { "video.generation.resolution." + rawValue }
}

struct PSVideoTargetConfig: Equatable, Codable, Sendable {
    static let bitrateRangeMbps = 5.0...200.0

    var resolution: PSVideoResolution
    var fps: PSVideoFPS
    var bitrateMbps: Double {
        didSet { bitrateMbps = Self.clampedBitrate(bitrateMbps) }
    }
    var codec: PSVideoCodec
    var aspectMode: PSVideoAspectMode
    var renderPreset: PSMetalRenderPreset
    var displayP3Enabled: Bool
    var sharpening: Double
    var hdrToneMapping: PSHDRToneMappingMode = .automatic
    var deband: PSVideoDebandMode = .off

    var frameGenerationEnabled = false
    var frameGenerationPacing: PSFrameGenerationPacing = .balanced
    var frameGenerationResolution: PSFrameGenerationResolution = .p720

    private enum CodingKeys: String, CodingKey {
        case frameGenerationEnabled, frameGenerationPacing, frameGenerationResolution
        case resolution, fps, bitrateMbps, codec, aspectMode, renderPreset, displayP3Enabled, sharpening, hdrToneMapping, deband
    }

    private static func clampedBitrate(_ mbps: Double) -> Double {
        guard !mbps.isNaN else { return bitrateRangeMbps.lowerBound }
        return min(max(mbps, bitrateRangeMbps.lowerBound), bitrateRangeMbps.upperBound)
    }

    static func defaults(for target: PSStreamTargetProfile) -> PSVideoTargetConfig {
        switch target {
        case .ps5:
            return PSVideoTargetConfig(
                resolution: .p1080,
                fps: .fps60,
                bitrateMbps: 24,
                codec: .h265HDR,
                aspectMode: .fit,
                renderPreset: .metalFX,
                displayP3Enabled: true,
                sharpening: 0.35
            )
        case .ps4:
            return PSVideoTargetConfig(
                resolution: .p1080,
                fps: .fps60,
                bitrateMbps: 15,
                codec: .h264,
                aspectMode: .fit,
                renderPreset: .balanced,
                displayP3Enabled: false,
                sharpening: 0.20
            )
        case .local:
            return PSVideoTargetConfig(
                resolution: .p1080,
                fps: .fps60,
                bitrateMbps: 35,
                codec: .h265HDR,
                aspectMode: .fit,
                renderPreset: .highQuality,
                displayP3Enabled: true,
                sharpening: 0.30
            )
        }
    }
}

extension PSVideoTargetConfig {
    init(from decoder: any Decoder) throws {
        let values = try decoder.container(keyedBy: CodingKeys.self)
        resolution = try values.decode(PSVideoResolution.self, forKey: .resolution)
        fps = try values.decode(PSVideoFPS.self, forKey: .fps)
        bitrateMbps = Self.clampedBitrate(try values.decode(Double.self, forKey: .bitrateMbps))
        codec = try values.decode(PSVideoCodec.self, forKey: .codec)
        aspectMode = try values.decode(PSVideoAspectMode.self, forKey: .aspectMode)
        renderPreset = try values.decode(PSMetalRenderPreset.self, forKey: .renderPreset)
        displayP3Enabled = try values.decode(Bool.self, forKey: .displayP3Enabled)
        sharpening = try values.decode(Double.self, forKey: .sharpening)
        // 旧档案保留原画质配置，新增显示处理采用明确默认值。
        hdrToneMapping = try values.decodeIfPresent(PSHDRToneMappingMode.self, forKey: .hdrToneMapping) ?? .automatic
        deband = try values.decodeIfPresent(PSVideoDebandMode.self, forKey: .deband) ?? .off
        frameGenerationEnabled = try values.decodeIfPresent(Bool.self, forKey: .frameGenerationEnabled) ?? false
        frameGenerationPacing = try values.decodeIfPresent(PSFrameGenerationPacing.self, forKey: .frameGenerationPacing) ?? .balanced
        frameGenerationResolution = try values.decodeIfPresent(PSFrameGenerationResolution.self, forKey: .frameGenerationResolution) ?? .p720
    }
}

enum PSAudioVideoMode: String, CaseIterable, Identifiable, Codable, Sendable {
    case audioAndVideo
    case videoOnly
    case audioOnly

    var id: String { rawValue }
}

struct PSAudioNetworkSettings: Equatable, Codable, Sendable {
    var avMode: PSAudioVideoMode = .audioAndVideo
    var audioBufferMs: Int = 24
    var startMicUnmuted: Bool = false
    var voiceProcessingEnabled: Bool = true
    var microphoneGain: Double = 1
    var packetLossWarningPercent: Int = 35
    var maxReportedPacketLossPercent: Int = 15
    var requestIDROnFECFailure: Bool = true
    var showStatsOverlayByDefault: Bool = false

    init() {}

}

struct PSUserProfile: Identifiable, Equatable, Codable, Sendable {
    let id: String
    var name: String
    var createdAt: Date
    var ps5Video: PSVideoTargetConfig
    var ps4Video: PSVideoTargetConfig
    var localVideo: PSVideoTargetConfig
    var audioNetwork: PSAudioNetworkSettings
}

struct PSGeneralSettings: Equatable, Codable, Sendable {
    var appearance: PSAppearanceMode = .system
    var language: PSAppLanguage = .system
    var startupTab: PSStartupTab = .hosts
    var interactionHaptics: Bool = true
    var keepScreenAwake: Bool = true
    var streamerMode: Bool = false
    var disconnectAction: PSDisconnectAction = .askEveryTime
    var suspendAction: PSSuspendAction = .pauseOnly
    var traceProfile: PSTraceProfile?
    var traceLightweight: Bool?
    var verboseLogging: Bool = false
    var recordingProfile: PSTraceProfile {
        get { traceProfile ?? (verboseLogging ? .dev : PSTracePolicy.defaultProfile) }
        set { traceProfile = newValue; verboseLogging = newValue == .dev }
    }
    var sanitizeLogs: Bool = true
}

// MARK: - 控制器与触屏模型

enum PSTouchOverlayMode: String, CaseIterable, Identifiable, Codable, Sendable {
    case fullGamepad
    case touchpadOnly
    case hidden

    var id: String { rawValue }
}

enum PSVirtualGamepadStyle: String, CaseIterable, Identifiable, Codable, Sendable {
    case dualSense, fusion

    var id: String { rawValue }
    var titleKey: String {
        switch self {
        case .dualSense: "controller.layout.preset.dualSense"
        case .fusion: "controller.layout.fusion"
        }
    }
}

enum PSVirtualLayoutOrientation: String, CaseIterable, Identifiable, Codable, Sendable {
    case portrait, landscape
    var id: String { rawValue }
}

enum PSVirtualLayoutPreset: String, CaseIterable, Identifiable, Codable, Sendable {
    case dualSense, compact, sticksFirst
    var id: String { rawValue }
}

/// 位置相对安全区归一化；横竖屏各自维护位置与显隐。
struct PSVirtualControlPlacement: Equatable, Codable, Sendable {
    var x: Double?
    var y: Double?
    var hidden: Bool = false
}

struct PSVirtualGamepadLayout: Equatable, Codable, Sendable {
    var preset: PSVirtualLayoutPreset = .dualSense
    var controls: [String: PSVirtualControlPlacement] = [:]
}

struct PSVirtualGamepadLayouts: Equatable, Codable, Sendable {
    var portrait = PSVirtualGamepadLayout()
    var landscape = PSVirtualGamepadLayout()

    subscript(_ orientation: PSVirtualLayoutOrientation) -> PSVirtualGamepadLayout {
        get { orientation == .portrait ? portrait : landscape }
        set {
            if orientation == .portrait { portrait = newValue }
            else { landscape = newValue }
        }
    }
}

/// 一次拖动或滑杆调整作为一个撤销步骤，保存前始终保留独立草稿。
struct PSVirtualLayoutEditHistory {
    private struct Snapshot: Equatable {
        var layouts: PSVirtualGamepadLayouts
        var scale: Double
        var opacity: Double
    }
    private var current: Snapshot
    private var undoStack: [Snapshot] = []
    private var redoStack: [Snapshot] = []
    private var pending: Snapshot?
    var draft: PSVirtualGamepadLayouts { current.layouts }
    var scale: Double { current.scale }
    var opacity: Double { current.opacity }
    var canUndo: Bool { !undoStack.isEmpty }
    var canRedo: Bool { !redoStack.isEmpty }

    init(_ layouts: PSVirtualGamepadLayouts, scale: Double = 1, opacity: Double = 0.78) {
        current = .init(layouts: layouts, scale: scale, opacity: opacity)
    }
    mutating func beginChange() { if pending == nil { pending = current } }
    mutating func update(_ layout: PSVirtualGamepadLayout, orientation: PSVirtualLayoutOrientation) { current.layouts[orientation] = layout }
    mutating func updateScale(_ value: Double) { current.scale = value }
    mutating func updateOpacity(_ value: Double) { current.opacity = value }
    // 布局和全局参数一起提交，保存时保持单次配置发布。
    func applying(to preferences: PSControllerPreferences, style: PSVirtualGamepadStyle = .dualSense) -> PSControllerPreferences {
        var result = preferences
        switch style {
        case .dualSense: result.touchLayouts = draft
        case .fusion: result.fusionTouchLayouts = draft
        }
        result.touchScale = scale
        result.touchOpacity = opacity
        return result
    }
    mutating func endChange() {
        if let pending, pending != current {
            undoStack.append(pending)
            if undoStack.count > 50 { undoStack.removeFirst() }
            redoStack.removeAll()
        }
        pending = nil
    }
    mutating func undo() {
        endChange()
        guard let previous = undoStack.popLast() else { return }
        redoStack.append(current); current = previous
    }
    mutating func redo() {
        endChange()
        guard let next = redoStack.popLast() else { return }
        undoStack.append(current); current = next
    }
}

enum PSRumbleIntensity: String, CaseIterable, Identifiable, Codable, Sendable {
    case off
    case veryWeak
    case weak
    case standard
    case strong
    case veryStrong

    var id: String { rawValue }
}

enum PSDualSenseButton: String, CaseIterable, Identifiable, Codable, Sendable {
    case cross
    case circle
    case square
    case triangle
    case dpadUp
    case dpadDown
    case dpadLeft
    case dpadRight
    case l1
    case r1
    case l2
    case r2
    case l3
    case r3
    case create
    case options
    case ps
    case touchpadClick

    var id: String { rawValue }

    var symbolLabel: String {
        switch self {
        case .cross: return "×"
        case .circle: return "○"
        case .square: return "□"
        case .triangle: return "△"
        case .dpadUp: return "↑"
        case .dpadDown: return "↓"
        case .dpadLeft: return "←"
        case .dpadRight: return "→"
        case .l1: return "L1"
        case .r1: return "R1"
        case .l2: return "L2"
        case .r2: return "R2"
        case .l3: return "L3"
        case .r3: return "R3"
        case .create: return "Create"
        case .options: return "Options"
        case .ps: return "PS"
        case .touchpadClick: return "Touchpad"
        }
    }
}

struct PSConnectedControllerInfo: Identifiable, Equatable, Sendable {
    let id: String
    let productName: String
    let vendorCategory: String
    let batteryLevel: Float?
    let supportsHaptics: Bool
    let supportsAdaptiveTriggers: Bool
    let supportsMotion: Bool
    let supportsTouchpad: Bool
}

struct PSControllerInputSnapshot: Equatable, Sendable {
    var pressedButtons: Set<PSDualSenseButton> = []
    var leftStickX: Double = 0
    var leftStickY: Double = 0
    var rightStickX: Double = 0
    var rightStickY: Double = 0
    var l2Pressure: Double = 0
    var r2Pressure: Double = 0
    var touchpadActive: Bool = false
    var touchpadX: Double = 0.5
    var touchpadY: Double = 0.5
    var touches: [PSControllerTouch] = []
    var gyro: [Float] = [0, 0, 0]
    var accel: [Float] = [0, 1, 0]
    var orientation: [Float] = [0, 0, 0, 1]
}

struct PSControllerTouch: Equatable, Sendable {
    let id: UInt8
    let x: Double
    let y: Double
}

extension PSControllerInputSnapshot {
    /// Swift 保持标准轴方向（向上为正）；协议 Y 轴采用向下为正。
    var nativeVirtualInput: PSRCVirtualInput {
        var result = PSRCVirtualInput()
        let order: [PSDualSenseButton] = [.cross, .circle, .square, .triangle, .dpadLeft, .dpadRight, .dpadUp, .dpadDown, .l1, .r1, .l3, .r3, .options, .create, .touchpadClick, .ps]
        for (index, button) in order.enumerated() where pressedButtons.contains(button) { result.buttons |= UInt16(1 << index) }
        func axis(_ value: Double) -> Int16 { Int16((min(1, max(-1, value.isFinite ? value : 0)) * 32767).rounded()) }
        func trigger(_ value: Double, _ button: PSDualSenseButton) -> UInt8 {
            UInt8((max(pressedButtons.contains(button) ? 1 : 0, min(1, max(0, value.isFinite ? value : 0))) * 255).rounded())
        }
        result.l2 = trigger(l2Pressure, .l2); result.r2 = trigger(r2Pressure, .r2)
        result.left_x = axis(leftStickX); result.left_y = axis(-leftStickY)
        result.right_x = axis(rightStickX); result.right_y = axis(-rightStickY)
        func touch(_ value: PSControllerTouch) -> PSRCVirtualTouch {
            var output = PSRCVirtualTouch(); output.active = 1; output.id = value.id & 127
            output.x = UInt16((min(1, max(0, value.x)) * 1920).rounded())
            output.y = UInt16((min(1, max(0, value.y)) * 942).rounded())
            return output
        }
        if let first = touches.first { result.touch1 = touch(first) }
        else if touchpadActive { result.touch1 = touch(.init(id: 0, x: touchpadX, y: touchpadY)) }
        if touches.count > 1 { result.touch2 = touch(touches[1]) }
        return result
    }
}

extension PSDualSenseButton {
    static let protocolOrder: [Self] = [.cross, .circle, .square, .triangle, .dpadLeft, .dpadRight, .dpadUp, .dpadDown, .l1, .r1, .l3, .r3, .options, .create, .touchpadClick, .ps, .l2, .r2]
}
extension PSControllerInputSnapshot {
    func nativeRawInput(source: UInt8, deviceGeneration: UInt64, enabled: Bool) -> PSRCControllerInput {
        var result = PSRCControllerInput(); result.size = UInt32(MemoryLayout<PSRCControllerInput>.size); result.version = 1
        result.source = source; result.enabled = enabled ? 1 : 0; result.device_generation = deviceGeneration
        result.timestamp_ns = psrc_mobile_clock_ns()
        var analog = self; analog.pressedButtons.remove(.l2); analog.pressedButtons.remove(.r2)
        result.controls = analog.nativeVirtualInput
        result.gyro_x = gyro[0]; result.gyro_y = gyro[1]; result.gyro_z = gyro[2]
        result.accel_x = accel[0]; result.accel_y = accel[1]; result.accel_z = accel[2]
        result.orientation_x = orientation[0]; result.orientation_y = orientation[1]; result.orientation_z = orientation[2]; result.orientation_w = orientation[3]
        return result
    }
}

struct PSControllerPreferences: Equatable, Codable, Sendable {
    var touchOverlayMode: PSTouchOverlayMode = .fullGamepad
    var touchOpacity: Double = 0.78
    var touchScale: Double = 1.0
    var touchLayouts: PSVirtualGamepadLayouts?
    var touchGamepadStyle: PSVirtualGamepadStyle?
    var fusionTouchLayouts: PSVirtualGamepadLayouts?
    var touchButtonHaptics: Bool = true
    var touchpadTapToClick: Bool = true
    var swapCrossAndCircle: Bool = false
    var mapButtonsByPosition: Bool = true
    var buttonRemapping: [PSDualSenseButton: PSDualSenseButton] = [:]
    var rumbleIntensity: PSRumbleIntensity = .standard
    var enhancedControllerHaptics: Bool = true
    var adaptiveTriggerFollowConsole: Bool = true
    var adaptiveTriggerStrength: Double = 0.85
    var gyroscopeEnabled: Bool = true
    var stickDeadzone: Double = 0.08
    var streamMenuShortcutEnabled: Bool = true
    var streamMenuCombo: [PSDualSenseButton] = [.l1, .r1, .l3, .r3]
    var dpadTouchpadEmulationEnabled: Bool = false
    var dpadTouchpadToggleCombo: [PSDualSenseButton] = [.l1, .r1, .dpadUp]

    var gamepadStyle: PSVirtualGamepadStyle {
        get { touchGamepadStyle ?? .dualSense }
        set { touchGamepadStyle = newValue }
    }

    func layouts(for style: PSVirtualGamepadStyle) -> PSVirtualGamepadLayouts {
        (style == .fusion ? fusionTouchLayouts : touchLayouts) ?? .init()
    }
}

// MARK: - 串流状态与遥测

enum PSStreamConnectionRoute: Sendable, Equatable {
    case automatic, direct, psn
    func usesPSN(for host: PSConsoleHost, psnAvailable: Bool = true) -> Bool {
        switch self {
        case .psn: return true
        case .direct: return false
        case .automatic:
            // 当前局域网可达优先走本地直连；离开局域网且未配置公网直连地址时，优先自动切 PSN。
            if host.hasFreshLAN { return false }
            if !host.hasDirectRoute { return true }
            return host.hasPSNRoute && psnAvailable && !host.hasNonLANDirectAddress
        }
    }
}

enum PSStreamLifecycleState: Equatable, Sendable {
    case idle
    case waking(hostName: String)
    case connecting(hostName: String)
    case loginPinRequired(hostName: String)
    case streaming(hostName: String)
    case interrupted(reason: String)
    case disconnected(summary: String)
}

enum PSSessionLogLevel: String, Codable, Sendable {
    case info
    case warning
    case error
}

struct PSSessionLogEntry: Identifiable, Equatable, Codable, Sendable {
    let id: UUID
    let timestamp: Date
    let level: PSSessionLogLevel
    let subsystem: String
    let message: String

    init(
        id: UUID = UUID(),
        timestamp: Date = Date(),
        level: PSSessionLogLevel,
        subsystem: String,
        message: String
    ) {
        self.id = id
        self.timestamp = timestamp
        self.level = level
        self.subsystem = subsystem
        self.message = message
    }
}

struct PSHardwareCapabilities: Equatable, Sendable {
    let videoToolboxAvailable: Bool
    let metalDeviceName: String
    let coreHapticsSupported: Bool
    let gameControllerFrameworkReady: Bool
    let localNetworkDeclared: Bool
}
