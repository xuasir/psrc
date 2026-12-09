import AVFoundation
import SwiftUI
import UIKit

// MARK: - 1. 通用设置（配置档案与 JSON 迁移独立拆分至 .profiles 子页）

struct SettingsGeneralDetailView: View {
    @Bindable var settingsStore: PSRCSettingsStore

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(title: psLocalizedString("settings.general.interface_section")) {
                PSSettingsGroup {
                    PSSettingsPicker(
                        title: psLocalizedString("settings.general.appearance"),
                        systemImage: "circle.lefthalf.filled",
                        options: PSAppearanceMode.allCases,
                        selection: $settingsStore.general.appearance
                    ) { appearanceLabel($0) }

                    PSSettingsPicker(
                        title: psLocalizedString("settings.general.language"),
                        systemImage: "globe",
                        options: PSAppLanguage.allCases,
                        selection: $settingsStore.general.language
                    ) { languageLabel($0) }

                    PSSettingsPicker(
                        title: psLocalizedString("settings.general.startup_tab"),
                        systemImage: "rectangle.3.group",
                        options: PSStartupTab.allCases,
                        selection: $settingsStore.general.startupTab
                    ) { startupTabLabel($0) }

                    PSSettingsToggle(
                        title: psLocalizedString("settings.general.haptics"),
                        systemImage: "hand.tap",
                        isOn: $settingsStore.general.interactionHaptics
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("settings.general.keep_awake"),
                        systemImage: "sun.max",
                        isOn: $settingsStore.general.keepScreenAwake
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("settings.general.streamer_mode"),
                        subtitle: psLocalizedString("settings.general.streamer_mode_hint"),
                        systemImage: "eye.slash",
                        isOn: $settingsStore.general.streamerMode
                    )
                }
            }

            PSSettingsForm(title: psLocalizedString("settings.general.session_section")) {
                PSSettingsGroup {
                    PSSettingsPicker(
                        title: psLocalizedString("settings.general.disconnect_action"),
                        systemImage: "power",
                        options: PSDisconnectAction.allCases,
                        selection: $settingsStore.general.disconnectAction
                    ) { disconnectActionLabel($0) }

                    PSSettingsPicker(
                        title: psLocalizedString("settings.general.suspend_action"),
                        systemImage: "moon.zzz",
                        options: PSSuspendAction.allCases,
                        selection: $settingsStore.general.suspendAction
                    ) { suspendActionLabel($0) }
                }
            }
        }
    }
    private func appearanceLabel(_ mode: PSAppearanceMode) -> String {
        switch mode {
        case .system: return psLocalizedString("appearance.system")
        case .dark: return psLocalizedString("appearance.dark")
        case .light: return psLocalizedString("appearance.light")
        }
    }

    private func languageLabel(_ lang: PSAppLanguage) -> String {
        switch lang {
        case .system: return psLocalizedString("language.system")
        case .zhHans: return "简体中文"
        case .en: return "English"
        }
    }

    private func startupTabLabel(_ tab: PSStartupTab) -> String {
        switch tab {
        case .hosts: return psLocalizedString("tab.hosts")
        case .remote: return psLocalizedString("tab.profile")
        case .controller: return psLocalizedString("tab.controller")
        case .settings: return psLocalizedString("tab.settings")
        }
    }

    private func disconnectActionLabel(_ action: PSDisconnectAction) -> String {
        switch action {
        case .none: return psLocalizedString("settings.disconnect.none")
        case .sleepConsole: return psLocalizedString("settings.disconnect.sleep")
        case .askEveryTime: return psLocalizedString("settings.disconnect.ask")
        }
    }

    private func suspendActionLabel(_ action: PSSuspendAction) -> String {
        switch action {
        case .pauseOnly: return psLocalizedString("settings.suspend.pause")
        case .disconnect: return psLocalizedString("settings.suspend.disconnect")
        case .disconnectAndSleep: return psLocalizedString("settings.suspend.disconnect_sleep")
        }
    }
}

// MARK: - 1.5 配置档案与 JSON 迁移独立子页（彻底消除 JSON Sheet 弹窗）

struct SettingsProfilesDetailView: View {
    @Bindable var settingsStore: PSRCSettingsStore
    @State private var newProfileName = ""
    @State private var deletingProfile: PSUserProfile?

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(
                title: psLocalizedString("settings.profiles.section"),
                eyebrow: psLocalizedString("settings.profiles.eyebrow")
            ) {
                PSSettingsGroup {
                    ForEach(settingsStore.profiles) { profile in
                        let isActive = profile.id == settingsStore.activeProfileID
                        HStack(spacing: 10) {
                            Button {
                                settingsStore.switchProfile(id: profile.id)
                            } label: {
                                HStack(spacing: 10) {
                                    Image(systemName: isActive ? "checkmark.circle.fill" : "circle")
                                        .foregroundStyle(isActive ? PSThemePalette.brandAccent : PSThemePalette.icon)
                                    Text(profile.name)
                                        .psFont(.body, weight: isActive ? .semibold : .regular)
                                        .foregroundStyle(PSThemePalette.textPrimary)
                                    Spacer()
                                }
                                .frame(minHeight: PSControlMetrics.minimumHitTarget)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)

                            if settingsStore.profiles.count > 1 {
                                Button {
                                    deletingProfile = profile
                                } label: {
                                    Image(systemName: "trash")
                                        .foregroundStyle(PSThemePalette.danger)
                                        .frame(width: PSControlMetrics.minimumHitTarget, height: PSControlMetrics.minimumHitTarget)
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel(psLocalizedString("common.delete"))
                            }
                        }
                        .padding(.horizontal, PSLayoutPolicy.rowInset)
                    }
                }

                VStack(alignment: .leading, spacing: 10) {
                    PSInputFieldRow(
                        label: psLocalizedString("settings.profiles.new_name"),
                        placeholder: psLocalizedString("settings.profiles.new_placeholder"),
                        text: $newProfileName
                    )
                    Button {
                        settingsStore.createProfile(named: newProfileName)
                        newProfileName = ""
                    } label: {
                        Text(psLocalizedString("common.add"))
                    }
                    .buttonStyle(PSPrimaryButtonStyle(fullWidth: false))
                    .disabled(newProfileName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }

                PSSettingsGroup {
                    NavigationLink {
                        SettingsJSONTransferSubpage(settingsStore: settingsStore)
                    } label: {
                        PSNavigationRow(
                            title: psLocalizedString("settings.profiles.export_import"),
                            subtitle: psLocalizedString("settings.profiles.hint"),
                            systemImage: "square.and.arrow.up.on.square",
                            compact: true,
                            showsSurface: false
                        )
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .confirmationDialog(
            psLocalizedString("common.delete"),
            isPresented: Binding(get: { deletingProfile != nil }, set: { if !$0 { deletingProfile = nil } }),
            titleVisibility: .visible
        ) {
            if let target = deletingProfile {
                Button(psLocalizedString("common.delete"), role: .destructive) {
                    settingsStore.deleteProfile(id: target.id)
                    deletingProfile = nil
                }
            }
            Button(psLocalizedString("common.cancel"), role: .cancel) { deletingProfile = nil }
        } message: {
            if let target = deletingProfile {
                Text(target.name)
            }
        }
    }
}

private struct SettingsJSONTransferSubpage: View {
    @Bindable var settingsStore: PSRCSettingsStore

    @State private var jsonPayload = ""
    @State private var feedbackMessage: String?
    @State private var isError = false

    var body: some View {
        PSPageScroll(spacing: PSLayoutPolicy.groupSpacing, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            TextEditor(text: $jsonPayload)
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(PSThemePalette.textPrimary)
                .scrollContentBackground(.hidden)
                .frame(minHeight: 240)
                .padding(12)
                .psSurface(radius: PSLayoutPolicy.cardRadius)
            if let feedbackMessage {
                Text(feedbackMessage)
                    .psFont(.caption, weight: .semibold)
                    .foregroundStyle(isError ? PSThemePalette.danger : PSThemePalette.success)
            }

            HStack(spacing: 10) {
                Button {
                    UIPasteboard.general.string = jsonPayload
                    feedbackMessage = psLocalizedString("settings.json.copied")
                    isError = false
                } label: {
                    Text(psLocalizedString("common.copy"))
                }
                .buttonStyle(PSSecondaryButtonStyle(fullWidth: true))

                Button {
                    do {
                        try settingsStore.importSettingsJSON(jsonPayload)
                        feedbackMessage = psLocalizedString("settings.json.imported")
                        isError = false
                    } catch {
                        feedbackMessage = psLocalizedString("settings.json.invalid")
                        isError = true
                    }
                } label: {
                    Text(psLocalizedString("settings.json.import_action"))
                }
                .buttonStyle(PSPrimaryButtonStyle(compact: true))
            }
        }
        .psPageToolbar(
            title: psLocalizedString("settings.profiles.export_import"),
            showsBack: true,
            presentation: .navigation
        )
        .psThemeCanvas()
        .onAppear {
            jsonPayload = settingsStore.exportSettingsJSON()
        }
    }
}
// MARK: - 2. 视频与画质（按 PS5 / PS4 / 本地目标独立配置 + MetalFX）

struct SettingsVideoDetailView: View {
    @Bindable var settingsStore: PSRCSettingsStore
    @State private var selectedTarget: PSStreamTargetProfile = .ps5

    private let bitratePresets: [Double] = [10, 15, 24, 35, 50]

    private var configBinding: Binding<PSVideoTargetConfig> {
        Binding(
            get: { settingsStore.videoConfig(for: selectedTarget) },
            set: { settingsStore.updateVideoConfig($0, for: selectedTarget) }
        )
    }

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSegmentedFilter(
                options: PSStreamTargetProfile.allCases,
                selection: $selectedTarget
            ) { targetLabel($0) }

            PSSettingsForm(title: psLocalizedString("settings.video.stream_section")) {
                PSSettingsGroup {
                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.resolution"),
                        systemImage: "aspectratio",
                        options: PSVideoResolution.allCases,
                        selection: configBinding.resolution
                    ) { $0.rawValue }

                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.fps"),
                        systemImage: "speedometer",
                        options: PSVideoFPS.allCases,
                        selection: configBinding.fps
                    ) { "\($0.rawValue) fps" }

                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.codec"),
                        systemImage: "film.stack",
                        options: selectedTarget == .ps4 ? [.h264] : PSVideoCodec.allCases,
                        selection: configBinding.codec
                    ) { $0.rawValue }
                    .psSettingsHint(psLocalizedString("settings.video.codec_hint"))

                    VStack(alignment: .leading, spacing: 10) {
                        PSSliderRow(
                            title: psLocalizedString("settings.video.bitrate"),
                            value: configBinding.bitrateMbps,
                            range: 5...60,
                            step: 1,
                            valueLabel: "\(Int(configBinding.wrappedValue.bitrateMbps)) Mbps"
                        )

                        HStack(spacing: 6) {
                            ForEach(bitratePresets, id: \.self) { mbps in
                                let active = Int(configBinding.wrappedValue.bitrateMbps) == Int(mbps)
                                Button {
                                    configBinding.wrappedValue.bitrateMbps = mbps
                                } label: {
                                    Text("\(Int(mbps))M")
                                        .psFont(.caption, weight: .semibold, monospacedDigits: true)
                                        .foregroundStyle(active ? PSThemePalette.onBrand : PSThemePalette.textSecondary)
                                        .frame(maxWidth: .infinity, minHeight: PSControlMetrics.minimumHitTarget)
                                        .background {
                                            Capsule(style: .continuous)
                                                .fill(active ? PSThemePalette.brand : PSThemePalette.filterTrack)
                                        }
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        .padding(.horizontal, PSLayoutPolicy.rowInset)
                        .padding(.bottom, 10)
                    }
                }
            }

            PSSettingsForm(title: psLocalizedString("settings.video.display_section")) {
                PSSettingsGroup {
                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.aspect"),
                        systemImage: "viewfinder",
                        options: PSVideoAspectMode.allCases,
                        selection: configBinding.aspectMode
                    ) { aspectLabel($0) }

                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.render_preset"),
                        systemImage: "sparkles",
                        options: PSMetalRenderPreset.allCases,
                        selection: configBinding.renderPreset
                    ) { renderPresetLabel($0) }
                    .psSettingsHint(psLocalizedString("settings.video.metalfx_hint"))

                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.deband"),
                        systemImage: "circle.lefthalf.filled",
                        options: PSVideoDebandMode.allCases,
                        selection: configBinding.deband
                    ) { psLocalizedString($0.localizationKey) }
                    .psSettingsHint(psLocalizedString("settings.video.deband_hint"))

                    PSSettingsToggle(
                        title: psLocalizedString("settings.video.display_p3"),
                        subtitle: psLocalizedString("settings.video.display_p3_hint"),
                        systemImage: "paintpalette",
                        isOn: configBinding.displayP3Enabled
                    )

                    PSSettingsPicker(
                        title: psLocalizedString("settings.video.hdr_tone_mapping"),
                        systemImage: "sun.max",
                        options: PSHDRToneMappingMode.allCases,
                        selection: configBinding.hdrToneMapping
                    ) { psLocalizedString($0.localizationKey) }
                    .disabled(configBinding.wrappedValue.codec != .h265HDR)
                    .psSettingsHint(psLocalizedString("settings.video.hdr_tone_mapping_hint"))

                    PSSliderRow(
                        title: psLocalizedString("settings.video.sharpening"),
                        value: configBinding.sharpening,
                        range: 0.0...1.0,
                        valueLabel: "\(Int(configBinding.wrappedValue.sharpening * 100))%"
                    )
                }
            }
        }
        .task { normalizeSelectedCodec() }
        .onChange(of: selectedTarget) { _, _ in normalizeSelectedCodec() }
    }

    private func normalizeSelectedCodec() {
        // PS4 的串流编码使用 H.264；P3 与 HDR 显示策略独立保存。
        if selectedTarget == .ps4, configBinding.wrappedValue.codec != .h264 {
            configBinding.wrappedValue.codec = .h264
        }
    }

    private func targetLabel(_ target: PSStreamTargetProfile) -> String {
        switch target {
        case .ps5: return "PS5"
        case .ps4: return "PS4"
        case .local: return psLocalizedString("settings.video.target.local")
        }
    }

    private func aspectLabel(_ mode: PSVideoAspectMode) -> String {
        switch mode {
        case .fit: return psLocalizedString("video.aspect.fit")
        case .fill: return psLocalizedString("video.aspect.fill")
        case .stretch: return psLocalizedString("video.aspect.stretch")
        case .zoom: return psLocalizedString("video.aspect.zoom")
        }
    }

    private func renderPresetLabel(_ preset: PSMetalRenderPreset) -> String {
        switch preset {
        case .fast: return psLocalizedString("video.render.fast")
        case .balanced: return psLocalizedString("video.render.balanced")
        case .highQuality: return psLocalizedString("video.render.high_quality")
        case .metalFX: return psLocalizedString("video.render.metalfx")
        }
    }
}

// MARK: - 3. 音频与网络（软件语音处理、丢包提醒与 FEC）

struct SettingsAudioNetworkDetailView: View {
    @Bindable var settingsStore: PSRCSettingsStore
    @State private var inputRoute = PSNativeAudio.routeDescription(input: true)
    @State private var outputRoute = PSNativeAudio.routeDescription(input: false)

    private struct PSLossLimitOption: Hashable, Identifiable {
        let id: Int
        let label: String
    }

    private var lossLimitChoices: [PSLossLimitOption] {
        let presets = [0, 1, 5, 10, 15]
        let current = settingsStore.activeProfile.audioNetwork.maxReportedPacketLossPercent
        let values = presets.contains(current) ? presets : (presets + [current]).sorted()
        return values.map { value in
            PSLossLimitOption(
                id: value,
                label: value <= 0 ? psLocalizedString("settings.network.loss_auto") : "\(value)%"
            )
        }
    }

    private var lossLimitBinding: Binding<PSLossLimitOption> {
        Binding(
            get: {
                let current = settingsStore.activeProfile.audioNetwork.maxReportedPacketLossPercent
                return lossLimitChoices.first { $0.id == current } ?? lossLimitChoices[0]
            },
            set: { option in
                var audio = settingsStore.activeProfile.audioNetwork
                audio.maxReportedPacketLossPercent = option.id
                settingsStore.updateAudioNetwork(audio)
            }
        )
    }

    private var audioBinding: Binding<PSAudioNetworkSettings> {
        Binding(
            get: { settingsStore.activeProfile.audioNetwork },
            set: { settingsStore.updateAudioNetwork($0) }
        )
    }

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(title: psLocalizedString("settings.audio.speech_section")) {
                PSSettingsGroup {
                    PSSettingsPicker(
                        title: psLocalizedString("settings.audio.av_mode"),
                        systemImage: "speaker.wave.2",
                        options: PSAudioVideoMode.allCases,
                        selection: audioBinding.avMode
                    ) { avModeLabel($0) }

                    PSStepperRow(
                        title: psLocalizedString("settings.audio.buffer_ms"),
                        value: audioBinding.audioBufferMs,
                        range: 5...200,
                        step: 5,
                        unit: "ms"
                    )

                    PSSettingsFact(label: psLocalizedString("settings.audio.input_route"), value: inputRoute)
                    PSSettingsFact(label: psLocalizedString("settings.audio.output_route"), value: outputRoute)
                    PSInlineHint(text: psLocalizedString("settings.audio.automatic_input_hint"))

                    PSSliderRow(
                        title: psLocalizedString("settings.audio.microphone_gain"),
                        value: audioBinding.microphoneGain,
                        range: 0...2,
                        valueLabel: "\(Int(audioBinding.wrappedValue.microphoneGain * 100))%"
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("settings.audio.start_mic_unmuted"),
                        systemImage: "mic",
                        isOn: audioBinding.startMicUnmuted
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("settings.audio.voice_processing"),
                        subtitle: psLocalizedString("settings.audio.voice_processing_hint"),
                        systemImage: "waveform",
                        isOn: audioBinding.voiceProcessingEnabled
                    )
                }
            }

            PSSettingsForm(title: psLocalizedString("settings.network.section")) {
                PSSettingsGroup {
                    PSStepperRow(
                        title: psLocalizedString("settings.network.packet_loss_warning_threshold"),
                        value: audioBinding.packetLossWarningPercent,
                        range: 10...80,
                        step: 5,
                        unit: "%"
                    )
                    .psSettingsHint(psLocalizedString("settings.network.packet_loss_warning_hint"))

                    PSSettingsPicker(
                        title: psLocalizedString("settings.network.max_packet_loss"),
                        systemImage: "chart.line.downtrend.xyaxis",
                        options: lossLimitChoices,
                        selection: lossLimitBinding
                    ) { $0.label }

                    PSSettingsToggle(
                        title: psLocalizedString("settings.network.fec_idr"),
                        subtitle: psLocalizedString("settings.network.fec_idr_hint"),
                        systemImage: "bolt.circle",
                        isOn: audioBinding.requestIDROnFECFailure
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("settings.network.show_stats_overlay"),
                        systemImage: "gauge.medium",
                        isOn: audioBinding.showStatsOverlayByDefault
                    )
                }
            }
        }
        .onAppear { refreshRoutes() }
        .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.routeChangeNotification)) { _ in
            refreshRoutes()
        }
    }

    private func refreshRoutes() {
        inputRoute = PSNativeAudio.routeDescription(input: true)
        outputRoute = PSNativeAudio.routeDescription(input: false)
    }

    private func avModeLabel(_ mode: PSAudioVideoMode) -> String {
        switch mode {
        case .audioAndVideo: return psLocalizedString("audio.mode.av")
        case .videoOnly: return psLocalizedString("audio.mode.video_only")
        case .audioOnly: return psLocalizedString("audio.mode.audio_only")
        }
    }
}

// MARK: - 4. 主机与凭据管理（自动连接、PIN、恢复隐藏主机）

private struct PSAutoConnectOption: Hashable, Identifiable {
    let id: String
    let label: String
}

struct SettingsConsolesDetailView: View {
    @Bindable var hostStore: PSRCHostStore
    @Bindable var settingsStore: PSRCSettingsStore
    var onOpenHostDetail: ((String) -> Void)? = nil

    private var streamerMode: Bool { settingsStore.general.streamerMode }

    private var autoConnectOptions: [PSAutoConnectOption] {
        let disabled = PSAutoConnectOption(id: "", label: psLocalizedString("settings.consoles.auto_connect_off"))
        let registered = hostStore.visibleHosts.filter(\.isRegistered).map { host in
            PSAutoConnectOption(
                id: host.id,
                label: PSRCHostStore.maskedName(host.nickname, model: host.model, enabled: streamerMode)
            )
        }
        return [disabled] + registered
    }

    private var autoConnectBinding: Binding<PSAutoConnectOption> {
        Binding(
            get: {
                let activeID = hostStore.visibleHosts.first(where: { $0.autoConnect && $0.isRegistered })?.id ?? ""
                return autoConnectOptions.first(where: { $0.id == activeID }) ?? autoConnectOptions[0]
            },
            set: { option in
                if option.id.isEmpty {
                    if let active = hostStore.hosts.first(where: \.autoConnect) {
                        hostStore.setAutoConnect(false, for: active.id)
                    }
                } else {
                    hostStore.setAutoConnect(true, for: option.id)
                }
            }
        )
    }

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(title: psLocalizedString("hosts.discovery.section")) {
                PSSettingsGroup {
                    PSSettingsToggle(
                        title: psLocalizedString("hosts.discovery.lan_toggle"),
                        subtitle: psLocalizedString("hosts.discovery.lan_subtitle"),
                        systemImage: "wifi.router",
                        isOn: $hostStore.isLANDiscoveryEnabled
                    )

                    PSSettingsPicker(
                        title: psLocalizedString("settings.consoles.auto_connect"),
                        systemImage: "bolt.circle",
                        options: autoConnectOptions,
                        selection: autoConnectBinding
                    ) { $0.label }
                    .psSettingsHint(psLocalizedString("settings.consoles.auto_connect_hint"))
                }
            }

            if !hostStore.hiddenHosts.isEmpty {
                PSSettingsForm(title: psLocalizedString("settings.consoles.hidden_section")) {
                    PSSettingsGroup {
                        ForEach(hostStore.hiddenHosts) { host in
                            HStack(spacing: 12) {
                                PSConsoleGlyph(model: host.model, size: 32, tint: PSThemePalette.icon)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(PSRCHostStore.maskedName(host.nickname, model: host.model, enabled: streamerMode))
                                        .psFont(.body, weight: .medium)
                                        .foregroundStyle(PSThemePalette.textPrimary)
                                    Text(PSRCHostStore.maskSensitive(host.ipAddress, enabled: streamerMode))
                                        .psFont(.caption, monospacedDigits: true)
                                        .foregroundStyle(PSThemePalette.textSecondary)
                                }
                                Spacer()
                                Button {
                                    hostStore.unhideHost(id: host.id)
                                } label: {
                                    Text(psLocalizedString("settings.consoles.unhide"))
                                }
                                .buttonStyle(PSPrimaryButtonStyle(fullWidth: false, compact: true))
                            }
                            .padding(.horizontal, PSLayoutPolicy.rowInset)
                            .padding(.vertical, 10)
                        }
                    }
                }
            }

            PSSettingsForm(title: psLocalizedString("settings.consoles.saved_section")) {
                if hostStore.visibleHosts.isEmpty {
                    Text(psLocalizedString("settings.consoles.no_registered"))
                        .psFont(.subheadline)
                        .foregroundStyle(PSThemePalette.textSecondary)
                        .padding(14)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .psSurface(radius: PSLayoutPolicy.cardRadius)
                } else {
                    PSSettingsGroup {
                        ForEach(hostStore.visibleHosts) { host in
                            let pairStatus = psLocalizedString(host.isRegistered ? "host.paired" : "host.pending_pairing")
                            let powerStatus = psLocalizedString(host.powerState.localizationKey)
                            let autoSuffix = host.autoConnect ? " · \(psLocalizedString("settings.consoles.auto_connect"))" : ""
                            PSSettingsNavigationLink(
                                title: PSRCHostStore.maskedName(host.nickname, model: host.model, enabled: streamerMode),
                                subtitle: "\(pairStatus) · \(powerStatus)\(autoSuffix)",
                                systemImage: "playstation.logo"
                            ) {
                                onOpenHostDetail?(host.id)
                            }
                        }
                    }
                }
            }
        }
    }
}

// MARK: - 5. 诊断、硬件能力探测与脱敏日志

struct SettingsDiagnosticsDetailView: View {
    @Bindable var hostStore: PSRCHostStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var streamStore: PSRCStreamStore

    @State private var copiedNotice = false
    private let capabilities = ApplePlatformStreamingRuntime().probeHardwareCapabilities()

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            PSSettingsForm(
                title: psLocalizedString("settings.diagnostics.hardware_section"),
                eyebrow: psLocalizedString("settings.diagnostics.eyebrow")
            ) {
                PSFactGroup {
                    PSSettingsFact(
                        label: "VideoToolbox (H.264 / HEVC)",
                        value: capabilities.videoToolboxAvailable ? psLocalizedString("common.supported") : psLocalizedString("common.unavailable"),
                        valueTone: capabilities.videoToolboxAvailable ? .success : .warning
                    )
                    PSSettingsFact(
                        label: "Metal GPU",
                        value: capabilities.metalDeviceName
                    )
                    PSSettingsFact(
                        label: "CoreHaptics",
                        value: capabilities.coreHapticsSupported ? psLocalizedString("common.supported") : psLocalizedString("common.unavailable"),
                        valueTone: capabilities.coreHapticsSupported ? .success : .neutral
                    )
                    PSSettingsFact(
                        label: "GameController",
                        value: capabilities.gameControllerFrameworkReady ? psLocalizedString("common.ready") : psLocalizedString("common.unavailable"),
                        valueTone: .success
                    )
                    PSSettingsFact(
                        label: psLocalizedString("settings.diagnostics.local_network"),
                        value: capabilities.localNetworkDeclared ? psLocalizedString("common.configured") : psLocalizedString("common.unavailable"),
                        valueTone: capabilities.localNetworkDeclared ? .success : .warning
                    )
                }
            }

            PSSettingsForm(title: psLocalizedString("settings.diagnostics.logs_section")) {
                PSSettingsGroup {
                    PSSettingsToggle(
                        title: psLocalizedString("settings.diagnostics.verbose"),
                        systemImage: "text.alignleft",
                        isOn: $settingsStore.general.verboseLogging
                    )

                    PSSettingsToggle(
                        title: psLocalizedString("settings.diagnostics.sanitize"),
                        subtitle: psLocalizedString("settings.diagnostics.sanitize_hint"),
                        systemImage: "lock.shield",
                        isOn: $settingsStore.general.sanitizeLogs
                    )
                }
                let exportedText = streamStore.exportLogs(
                    sanitized: settingsStore.general.sanitizeLogs,
                    streamerMode: settingsStore.general.streamerMode,
                    additional: hostStore.pairingLogs
                )

                HStack(spacing: 10) {
                    ShareLink(item: exportedText) {
                        Label(psLocalizedString("settings.diagnostics.share_logs"), systemImage: "square.and.arrow.up")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(PSPrimaryButtonStyle(compact: true))

                    Button {
                        UIPasteboard.general.string = exportedText
                        copiedNotice = true
                    } label: {
                        Text(psLocalizedString("common.copy"))
                    }
                    .buttonStyle(PSSecondaryButtonStyle(fullWidth: true))
                }

                if copiedNotice {
                    Text(psLocalizedString("settings.diagnostics.copied"))
                        .psFont(.caption, weight: .semibold)
                        .foregroundStyle(PSThemePalette.success)
                }

                VStack(alignment: .leading, spacing: 8) {
                    let entries = (hostStore.pairingLogs + streamStore.logs).sorted { $0.timestamp > $1.timestamp }
                    if entries.isEmpty {
                        Text(psLocalizedString("settings.diagnostics.empty_logs"))
                            .psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    } else {
                        ForEach(entries.prefix(20)) { entry in
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    Text("[\(entry.subsystem)]")
                                        .psFont(.caption, weight: .bold, design: .monospaced)
                                        .foregroundStyle(PSThemePalette.brandAccent)
                                    Spacer()
                                    Text(entry.timestamp.formatted(date: .omitted, time: .standard))
                                        .psFont(.caption, monospacedDigits: true)
                                        .foregroundStyle(PSThemePalette.textSecondary)
                                }
                                Text(
                                    settingsStore.general.sanitizeLogs || settingsStore.general.streamerMode
                                        ? entry.message.replacingOccurrences(
                                            of: #"\b\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b"#,
                                            with: "•••.•••.•••.•••",
                                            options: .regularExpression
                                        )
                                        : entry.message
                                )
                                .psFont(.caption, design: .monospaced)
                                .foregroundStyle(PSThemePalette.textPrimary)
                            }
                            .padding(.vertical, 4)
                        }
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .psSurface(radius: PSLayoutPolicy.cardRadius)

                PSSettingsActionButton(
                    title: psLocalizedString("settings.diagnostics.clear_logs"),
                    systemImage: "trash",
                    role: .destructive
                ) {
                    streamStore.clearLogs()
                    hostStore.pairingLogs.removeAll()
                    copiedNotice = false
                }
            }
        }
    }
}

// MARK: - 6. 关于

struct SettingsAboutDetailView: View {
    private var appVersion: String {
        let short = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.1.0"
        let build = Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "1"
        return "\(short) (\(build))"
    }

    var body: some View {
        PSPageScroll(spacing: 24, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 14) {
                    PSBrandEmblem(size: 52)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("PSRC")
                            .psFont(.sectionTitle, weight: .bold)
                            .foregroundStyle(PSThemePalette.textPrimary)
                        Text(psLocalizedString("settings.about.tagline"))
                            .psFont(.subheadline)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    }
                }
                Text(psLocalizedString("settings.about.summary"))
                    .psFont(.subheadline)
                    .foregroundStyle(PSThemePalette.textSecondary)
            }
            .padding(18)
            .psBrandHeroSurface(radius: PSLayoutPolicy.heroRadius)

            PSFactGroup {
                PSSettingsFact(
                    label: psLocalizedString("settings.about.version"),
                    value: appVersion,
                    monospacedDigits: true
                )
            }

            VStack(alignment: .leading, spacing: 8) {
                Text(psLocalizedString("settings.about.license_title"))
                    .psFont(.headline, weight: .semibold)
                    .foregroundStyle(PSThemePalette.textPrimary)
                Text(psLocalizedString("settings.about.license_body"))
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.textSecondary)
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .psSurface(radius: PSLayoutPolicy.cardRadius)
        }
    }
}
