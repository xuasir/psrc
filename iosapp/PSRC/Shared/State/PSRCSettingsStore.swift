import Foundation
import Observation
import SwiftUI
import UIKit

// MARK: - 设置二级路由与跨分组本地搜索目录

enum SettingsSectionRoute: String, PSSecondaryRoute {
    case video
    case audioNetwork
    case profiles
    case consoles
    case general
    case diagnostics
    case about

    var id: String { rawValue }

    var titleKey: String {
        switch self {
        case .general: return "settings.route.general.title"
        case .video: return "settings.route.video.title"
        case .audioNetwork: return "settings.route.audio_network.title"
        case .profiles: return "settings.route.profiles.title"
        case .consoles: return "settings.route.consoles.title"
        case .diagnostics: return "settings.route.diagnostics.title"
        case .about: return "settings.route.about.title"
        }
    }

    var subtitleKey: String {
        switch self {
        case .general: return "settings.route.general.subtitle"
        case .video: return "settings.route.video.subtitle"
        case .audioNetwork: return "settings.route.audio_network.subtitle"
        case .profiles: return "settings.route.profiles.subtitle"
        case .consoles: return "settings.route.consoles.subtitle"
        case .diagnostics: return "settings.route.diagnostics.subtitle"
        case .about: return "settings.route.about.subtitle"
        }
    }

    var systemImage: String {
        switch self {
        case .general: return "slider.horizontal.3"
        case .video: return "sparkles.tv"
        case .audioNetwork: return "waveform.badge.mic"
        case .profiles: return "square.stack.3d.up"
        case .consoles: return "gamecontroller"
        case .diagnostics: return "stethoscope"
        case .about: return "info.circle"
        }
    }
}

struct SettingsSearchEntry: Identifiable, Equatable, Sendable {
    let id: String
    let route: SettingsSectionRoute
    let titleKey: String
    let subtitleKey: String
    let keywords: [String]
}

enum SettingsSearchCatalog: Sendable {
    static let entries: [SettingsSearchEntry] = [
        SettingsSearchEntry(
            id: "general-appearance",
            route: .general,
            titleKey: "settings.general.appearance",
            subtitleKey: "settings.route.general.subtitle",
            keywords: ["appearance", "theme", "dark", "light", "外观", "深色", "浅色", "主题"]
        ),
        SettingsSearchEntry(
            id: "general-language",
            route: .general,
            titleKey: "settings.general.language",
            subtitleKey: "settings.route.general.subtitle",
            keywords: ["language", "zh", "english", "中文", "英文", "语言"]
        ),
        SettingsSearchEntry(
            id: "general-streamer",
            route: .general,
            titleKey: "settings.general.streamer_mode",
            subtitleKey: "settings.general.streamer_mode_hint",
            keywords: ["streamer", "privacy", "mask", "ip", "account", "主播", "隐私", "脱敏"]
        ),
        SettingsSearchEntry(
            id: "general-profiles",
            route: .profiles,
            titleKey: "settings.profiles.section",
            subtitleKey: "settings.profiles.hint",
            keywords: ["profile", "export", "import", "json", "配置", "档案", "导出", "导入"]
        ),
        SettingsSearchEntry(
            id: "video-codec",
            route: .video,
            titleKey: "settings.video.codec",
            subtitleKey: "settings.route.video.subtitle",
            keywords: ["codec", "h264", "h265", "hevc", "hdr", "编解码", "画质", "码率", "bitrate", "fps", "1080p"]
        ),
        SettingsSearchEntry(
            id: "video-metalfx",
            route: .video,
            titleKey: "settings.video.render_preset",
            subtitleKey: "settings.video.metalfx_hint",
            keywords: ["metal", "metalfx", "upscale", "sharp", "aspect", "缩放", "比例", "锐化", "渲染"]
        ),
        SettingsSearchEntry(
            id: "video-frame-generation", route: .video,
            titleKey: "settings.video.frame_generation", subtitleKey: "settings.video.generation_hint",
            keywords: ["frame generation", "interpolation", "ProMotion", "120Hz", "帧生成", "插帧", "前瞻"]
        ),
        SettingsSearchEntry(
            id: "video-deband",
            route: .video,
            titleKey: "settings.video.deband",
            subtitleKey: "settings.video.deband_hint",
            keywords: ["deband", "banding", "gradient", "去色带", "色阶", "渐变", "暗部"]
        ),
        SettingsSearchEntry(
            id: "audio-speech",
            route: .audioNetwork,
            titleKey: "settings.audio.speech_section",
            subtitleKey: "settings.route.audio_network.subtitle",
            keywords: ["audio", "mic", "noise", "echo", "buffer", "音频", "麦克风", "降噪", "回声"]
        ),
        SettingsSearchEntry(
            id: "network-fec",
            route: .audioNetwork,
            titleKey: "settings.network.fec_idr",
            subtitleKey: "settings.network.fec_idr_hint",
            keywords: ["wifi", "fec", "idr", "packet", "loss", "stats", "弱网", "丢包", "网络", "统计"]
        ),
        SettingsSearchEntry(
            id: "consoles-hidden",
            route: .consoles,
            titleKey: "settings.consoles.hidden_section",
            subtitleKey: "settings.route.consoles.subtitle",
            keywords: ["console", "ps5", "ps4", "hidden", "pin", "auto", "主机", "隐藏", "自动连接", "凭据"]
        ),
        SettingsSearchEntry(
            id: "diagnostics-logs",
            route: .diagnostics,
            titleKey: "settings.diagnostics.logs_section",
            subtitleKey: "settings.route.diagnostics.subtitle",
            keywords: ["trace", "history", "capture", "export", "历史", "录制", "导出", "log", "verbose", "sanitize", "videotoolbox", "corehaptics", "诊断", "日志", "脱敏", "硬件"]
        ),
        SettingsSearchEntry(
            id: "about-version",
            route: .about,
            titleKey: "settings.about.license_title",
            subtitleKey: "settings.route.about.subtitle",
            keywords: ["about", "version", "license", "psrc", "关于", "版本", "协议"]
        )
    ]

    static func search(_ rawQuery: String) -> [SettingsSearchEntry] {
        let query = rawQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !query.isEmpty else { return [] }
        return entries.filter { entry in
            let title = psLocalizedString(entry.titleKey).lowercased()
            let subtitle = psLocalizedString(entry.subtitleKey).lowercased()
            if title.contains(query) || subtitle.contains(query) {
                return true
            }
            return entry.keywords.contains { $0.lowercased().contains(query) }
        }
    }
}

// MARK: - 设置持久化容器

private struct PSRCSettingsSnapshot: Codable, Sendable {
    var general: PSGeneralSettings
    var profiles: [PSUserProfile]
    var activeProfileID: String
}

@MainActor
@Observable
final class PSRCSettingsStore {
    nonisolated static let storageKey = "com.xuasir.psrc.ios.settings.v2"
    private let defaults: UserDefaults

    var general: PSGeneralSettings {
        didSet {
            applyRuntimePreferences()
            persist()
        }
    }

    var profiles: [PSUserProfile] {
        didSet { persist() }
    }

    var activeProfileID: String {
        didSet { persist() }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        if let data = defaults.data(forKey: Self.storageKey),
           let decoded = try? JSONDecoder().decode(PSRCSettingsSnapshot.self, from: data),
           !decoded.profiles.isEmpty {
            self.general = decoded.general
            self.profiles = decoded.profiles
            self.activeProfileID = decoded.profiles.contains(where: { $0.id == decoded.activeProfileID })
                ? decoded.activeProfileID
                : decoded.profiles[0].id
        } else {
            let defaultProfile = Self.makeDefaultProfile()
            self.general = PSGeneralSettings()
            self.profiles = [defaultProfile]
            self.activeProfileID = defaultProfile.id
        }
        applyRuntimePreferences()
    }

    private static func makeDefaultProfile(name: String = "Default") -> PSUserProfile {
        PSUserProfile(
            id: "profile-default",
            name: name,
            createdAt: Date(),
            ps5Video: .defaults(for: .ps5),
            ps4Video: .defaults(for: .ps4),
            localVideo: .defaults(for: .local),
            audioNetwork: PSAudioNetworkSettings()
        )
    }

    var activeProfile: PSUserProfile {
        profiles.first(where: { $0.id == activeProfileID }) ?? profiles[0]
    }

    var preferredColorScheme: ColorScheme? {
        switch general.appearance {
        case .system: return nil
        case .dark: return .dark
        case .light: return .light
        }
    }

    var resolvedLocale: Locale {
        switch general.language {
        case .system: return .autoupdatingCurrent
        case .zhHans: return Locale(identifier: "zh-Hans")
        case .en: return Locale(identifier: "en")
        }
    }

    func videoConfig(for target: PSStreamTargetProfile) -> PSVideoTargetConfig {
        switch target {
        case .ps5: return activeProfile.ps5Video
        case .ps4: return activeProfile.ps4Video
        case .local: return activeProfile.localVideo
        }
    }

    func updateVideoConfig(_ config: PSVideoTargetConfig, for target: PSStreamTargetProfile) {
        guard let index = profiles.firstIndex(where: { $0.id == activeProfileID }) else { return }
        switch target {
        case .ps5: profiles[index].ps5Video = config
        case .ps4: profiles[index].ps4Video = config
        case .local: profiles[index].localVideo = config
        }
    }

    func updateAudioNetwork(_ config: PSAudioNetworkSettings) {
        guard let index = profiles.firstIndex(where: { $0.id == activeProfileID }) else { return }
        var validated = config
        validated.microphoneGain = config.microphoneGain.isFinite ? min(2, max(0, config.microphoneGain)) : 1
        validated.audioBufferMs = min(200, max(5, config.audioBufferMs))
        profiles[index].audioNetwork = validated
    }

    @discardableResult
    func createProfile(named rawName: String) -> PSUserProfile {
        let trimmed = rawName.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = trimmed.isEmpty ? "Profile \(profiles.count + 1)" : trimmed
        let base = activeProfile
        let created = PSUserProfile(
            id: "profile-\(UUID().uuidString.prefix(8))",
            name: name,
            createdAt: Date(),
            ps5Video: base.ps5Video,
            ps4Video: base.ps4Video,
            localVideo: base.localVideo,
            audioNetwork: base.audioNetwork
        )
        profiles.append(created)
        activeProfileID = created.id
        return created
    }

    func switchProfile(id: String) {
        guard profiles.contains(where: { $0.id == id }) else { return }
        activeProfileID = id
    }

    func deleteProfile(id: String) {
        guard profiles.count > 1 else { return }
        profiles.removeAll { $0.id == id }
        if activeProfileID == id, let first = profiles.first {
            activeProfileID = first.id
        }
    }

    func exportSettingsJSON() -> String {
        let snapshot = PSRCSettingsSnapshot(
            general: general,
            profiles: profiles,
            activeProfileID: activeProfileID
        )
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        guard let data = try? encoder.encode(snapshot),
              let string = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return string
    }

    func importSettingsJSON(_ json: String) throws {
        guard let data = json.data(using: .utf8) else {
            throw NSError(domain: "PSRCSettingsStore", code: 1)
        }
        let decoded = try JSONDecoder().decode(PSRCSettingsSnapshot.self, from: data)
        guard !decoded.profiles.isEmpty else {
            throw NSError(domain: "PSRCSettingsStore", code: 2)
        }
        general = decoded.general
        profiles = decoded.profiles
        activeProfileID = decoded.profiles.contains(where: { $0.id == decoded.activeProfileID })
            ? decoded.activeProfileID
            : decoded.profiles[0].id
    }

    private func applyRuntimePreferences() {
        if defaults === UserDefaults.standard {
            PSTrace.writer.setProfile(general.recordingProfile)
            PSTrace.writer.setLightweight(general.traceLightweight ?? false)
        }
        switch general.language {
        case .system:
            PSLocalizationRuntime.shared.setLanguageCode(nil)
        case .zhHans:
            PSLocalizationRuntime.shared.setLanguageCode("zh-Hans")
        case .en:
            PSLocalizationRuntime.shared.setLanguageCode("en")
        }
    }

    private func persist() {
        let snapshot = PSRCSettingsSnapshot(
            general: general,
            profiles: profiles,
            activeProfileID: activeProfileID
        )
        if let data = try? JSONEncoder().encode(snapshot) {
            defaults.set(data, forKey: Self.storageKey)
        }
    }
}
