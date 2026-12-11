import SwiftUI
import UIKit

/// 控制中心与浮窗共用一个呈现归属，游戏输入门控读取同一状态。
enum PSStreamingControlsSurface: Equatable {
    case hidden, controlCenter, picture, diagnostics, touchLayouts, layoutEditor, logs
}

enum PSStreamingControlAction: Hashable {
    case layout, edit, picture, ratio, audio, microphone, ps, touchpad, metrics, diagnostics, logs, exit, sleep, resume
}

enum PSStreamingControlCenterLayout {
    static func rows(allowsController: Bool, maximumColumns: Int) -> [[PSStreamingControlAction]] {
        let rows: [[PSStreamingControlAction]] = [
            (allowsController ? [.layout, .edit] : []) + [.picture, .ratio, .audio, .microphone],
            (allowsController ? [.ps, .touchpad] : []) + [.metrics, .diagnostics, .logs],
            [.exit, .sleep, .resume]
        ]
        let columns = max(1, maximumColumns)
        return rows.flatMap { row in
            stride(from: 0, to: row.count, by: columns).map {
                Array(row[$0..<min($0 + columns, row.count)])
            }
        }
    }
}

struct PSStreamingControlsOverlay: View {
    @Bindable var streamStore: PSRCStreamStore
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var controllerStore: PSRCControllerStore
    @State private var toastMessage: String?
    @State private var toastTask: Task<Void, Never>?
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @ScaledMetric(relativeTo: .caption) private var commandWidth = 64.0
    @ScaledMetric(relativeTo: .caption) private var commandTitleHeight = 28.0

    var body: some View {
        ZStack {
            if streamStore.controlsSurface == .hidden {
                VStack {
                    HStack {
                        Button { streamStore.controlsSurface = .controlCenter } label: {
                            Image(systemName: "line.3.horizontal")
                                .font(.system(size: 20, weight: .medium))
                                .foregroundStyle(PSThemePalette.darkTextPrimary)
                                .frame(width: 44, height: 44)
                                .background(reduceTransparency ? PSThemePalette.darkCanvas : PSThemePalette.darkCanvas.opacity(0.28), in: Circle())
                                .shadow(color: PSThemePalette.darkCanvas.opacity(0.5), radius: 2)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(psLocalizedString("stream.control.open"))
                        .accessibilityIdentifier("stream-controls-open")
                        Spacer(minLength: 0)
                    }
                    Spacer()
                }.padding(12)
            } else if streamStore.controlsSurface != .layoutEditor {
                PSStreamingOverlayBackdrop(emphasized: streamStore.controlsSurface != .controlCenter)
                    .contentShape(Rectangle())
                    .onTapGesture {
                        streamStore.controlsSurface = streamStore.showsControlsOverlay ? .hidden : .controlCenter
                    }
                    .accessibilityHidden(true)
                switch streamStore.controlsSurface {
                case .controlCenter: controlCenter
                case .picture:
                    PSStreamingOverlayPage(title: psLocalizedString("stream.control.picture"), onClose: resumeCenter) {
                        pictureSettings
                    }.accessibilityIdentifier("stream-picture-panel")
                case .diagnostics:
                    PSStreamingOverlayPage(title: psLocalizedString("stream.rail.diagnostics"), maximumHeight: 430, onClose: resumeCenter) {
                        diagnosticsContent
                    }.accessibilityIdentifier("stream-diagnostics-panel")
                case .touchLayouts:
                    PSStreamingOverlayPage(title: psLocalizedString("stream.control.layout"), maximumHeight: 420, onClose: resumeCenter) {
                        touchLayoutChoices
                    }.accessibilityIdentifier("stream-touch-layout-picker")
                case .logs:
                    PSStreamingOverlayPage(title: psLocalizedString("stream.control.logs"), maximumHeight: 210, onClose: resumeCenter) {
                        PSTraceControls(surface: .stream, attempt: streamStore.traceAttemptID)
                    }.accessibilityIdentifier("stream-logs-panel")
                default: EmptyView()
                }
            }
            if let toastMessage {
                VStack {
                    Text(toastMessage).psFont(.caption, weight: .semibold)
                        .foregroundStyle(PSThemePalette.darkTextPrimary)
                        .padding(.horizontal, 14).padding(.vertical, 8)
                        .shadow(color: PSThemePalette.darkCanvas, radius: 3, y: 1)
                    Spacer()
                }.padding(.top, 18).padding(.horizontal, 64).allowsHitTesting(false)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .environment(\.colorScheme, .dark)
        .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: streamStore.controlsSurface)
        .fullScreenCover(isPresented: Binding(
            get: { streamStore.controlsSurface == .layoutEditor },
            set: { if !$0 && streamStore.controlsSurface == .layoutEditor { resumeCenter() } }
        )) {
            PSVirtualGamepadEditor(controllerStore: controllerStore)
        }
        .accessibilityAction(named: psLocalizedString("stream.control.open")) {
            guard streamStore.controlsSurface == .hidden else { return }
            streamStore.controlsSurface = .controlCenter
        }
        .onDisappear { toastTask?.cancel() }
    }

    private var controlCenter: some View {
        GeometryReader { geometry in
            let portrait = geometry.size.height > geometry.size.width
            let height = portrait && !dynamicTypeSize.isAccessibilitySize ? geometry.size.height / 2 : geometry.size.height
            let width = max(1, min(540, geometry.size.width - 32))
            let columns = max(1, min(dynamicTypeSize.isAccessibilitySize ? 3 : 6,
                Int((width + 6) / (dynamicTypeSize.isAccessibilitySize ? commandWidth + 6 : 50))))
            let cellWidth = max(44, min(commandWidth, (width - CGFloat(columns - 1) * 6) / CGFloat(columns)))
            let rows = PSStreamingControlCenterLayout.rows(allowsController: streamStore.allowsControllerOverlay, maximumColumns: columns)
            let operations = rows.filter { !$0.contains(.exit) && !$0.contains(.sleep) && !$0.contains(.resume) }
            VStack(spacing: 10) {
                ViewThatFits(in: .vertical) {
                    commandRows(operations, width: cellWidth).fixedSize(horizontal: false, vertical: true)
                    ScrollView { commandRows(operations, width: cellWidth).padding(.vertical, 4) }
                        .scrollBounceBehavior(.basedOnSize)
                }
                // 退出与返回固定在滚动区外，辅助字号下仍可直接操作。
                Rectangle().fill(PSThemePalette.darkTextPrimary.opacity(0.14)).frame(height: 0.5)
                    .padding(.horizontal, 24)
                commandRows([[.exit, .sleep, .resume]], width: min(commandWidth, (width - 12) / 3))
            }
            .frame(width: width)
            .frame(maxHeight: max(1, height - 32))
            .position(x: geometry.size.width / 2,
                      y: portrait && !dynamicTypeSize.isAccessibilitySize ? geometry.size.height * 0.75 : geometry.size.height / 2)
            .accessibilityElement(children: .contain)
            .accessibilityAddTraits(.isModal)
            .accessibilityIdentifier("stream-control-center")
            .accessibilityAction(named: psLocalizedString("stream.control.resume")) { streamStore.controlsSurface = .hidden }
        }
    }

    private func commandRows(_ rows: [[PSStreamingControlAction]], width: CGFloat) -> some View {
        VStack(spacing: 10) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(alignment: .top, spacing: 6) {
                    ForEach(row, id: \.self) { command($0, width: width) }
                }
            }
        }.frame(maxWidth: .infinity)
    }

    @ViewBuilder
    private func command(_ action: PSStreamingControlAction, width: CGFloat) -> some View {
        switch action {
        case .layout:
            commandButton("gamecontroller", "stream.control.layout", "stream-touch-layout-open", width: width) {
                streamStore.controlsSurface = .touchLayouts
            }
        case .edit:
            commandButton("hand.draw", "stream.control.edit", "stream-touch-layout-adjust", width: width) {
                streamStore.controlsSurface = .layoutEditor
            }
        case .picture:
            commandButton("slider.horizontal.3", "stream.control.picture", "stream-picture-settings", width: width) {
                streamStore.controlsSurface = .picture
            }
        case .ratio:
            commandButton("arrow.up.left.and.arrow.down.right", "stream.rail.aspect", "stream-aspect-toggle", width: width, value: aspectLabel(streamStore.aspectMode)) {
                let all = PSVideoAspectMode.allCases
                if let index = all.firstIndex(of: streamStore.aspectMode) {
                    let next = all[(index + 1) % all.count]
                    streamStore.aspectMode = next
                    persistVideoChange { $0.aspectMode = next }
                    showToast(aspectLabel(next))
                }
            }
        case .audio:
            commandButton(streamStore.isAudioMuted ? "speaker.slash.fill" : "speaker.wave.2.fill", "stream.control.audio", "stream-audio-toggle", width: width, active: streamStore.isAudioMuted, value: psLocalizedString(streamStore.isAudioMuted ? "stream.control.audio_muted" : "stream.control.audio_live")) {
                streamStore.toggleAudio()
                showToast(psLocalizedString(streamStore.isAudioMuted ? "stream.control.audio_muted" : "stream.control.audio_live"))
            }.disabled(streamStore.runtime == nil || streamStore.activeAVMode == .videoOnly)
        case .microphone:
            commandButton(streamStore.isMicMuted ? "mic.slash" : "mic.fill", "stream.control.microphone", "stream-microphone-toggle", width: width,
                          active: !streamStore.isMicMuted || streamStore.microphoneRequestPending,
                          value: psLocalizedString(streamStore.microphoneRequestPending ? "stream.control.microphone_pending" : (streamStore.isMicMuted ? "stream.rail.mic_muted" : "stream.rail.mic_live"))) {
                Task {
                    await streamStore.toggleMicrophone()
                    showToast(psLocalizedString(streamStore.microphoneErrorKey ?? (streamStore.isMicMuted ? "stream.rail.mic_muted" : "stream.rail.mic_live")))
                }
            }
        case .ps:
            commandButton("playstation.logo", "stream.control.ps", "stream-ps", width: width) { streamStore.controlsSurface = .hidden; controllerStore.pulseVirtualButton(.ps) }
        case .touchpad:
            commandButton("rectangle.and.hand.point.up.left", "stream.control.touchpad", "stream-touchpad", width: width) { streamStore.controlsSurface = .hidden; controllerStore.pulseVirtualButton(.touchpadClick) }
        case .metrics:
            commandButton("chart.bar.xaxis", "stream.control.metrics", "stream-metrics-toggle", width: width, active: settingsStore.activeProfile.audioNetwork.showStatsOverlayByDefault) {
                var next = settingsStore.activeProfile.audioNetwork
                next.showStatsOverlayByDefault.toggle(); settingsStore.updateAudioNetwork(next)
            }
        case .diagnostics:
            commandButton("waveform.path.ecg", "stream.rail.diagnostics", "stream-diagnostics-open", width: width) { streamStore.controlsSurface = .diagnostics }
        case .logs:
            commandButton("square.and.arrow.up", "stream.control.logs", "stream-logs-open", width: width) { streamStore.controlsSurface = .logs }
        case .exit:
            commandButton("rectangle.portrait.and.arrow.right", "stream.rail.disconnect", "stream-exit", width: width, destructive: true) {
                Task { await streamStore.requestDisconnect(policy: settingsStore.general.disconnectAction) }
            }
        case .sleep:
            commandButton("moon.zzz.fill", "stream.rail.sleep_disconnect", "stream-sleep", width: width, destructive: true) {
                Task { await streamStore.disconnect(putToSleep: true) }
            }
        case .resume:
            commandButton("xmark", "stream.control.resume", "stream-controls-close", width: width) { streamStore.controlsSurface = .hidden }
        }
    }

    private func commandButton(_ icon: String, _ titleKey: String, _ identifier: String, width: CGFloat,
                               active: Bool = false, destructive: Bool = false, value: String = "", action: @escaping () -> Void) -> some View {
        Button(action: action) {
            VStack(spacing: 5) {
                Image(systemName: icon).font(.system(size: 21, weight: .medium))
                    .foregroundStyle(destructive ? PSThemePalette.darkDanger : (active ? PSThemePalette.darkBrandAccent : PSThemePalette.darkTextPrimary))
                    .frame(width: 44, height: 44)
                    .background(reduceTransparency ? PSThemePalette.darkCanvas : (active ? PSThemePalette.darkBrandAccent.opacity(0.18) : PSThemePalette.darkCanvas.opacity(0.28)), in: Circle())
                Text(psLocalizedString(titleKey)).psFont(.caption, weight: .medium)
                    .foregroundStyle(destructive ? PSThemePalette.darkDanger : PSThemePalette.darkTextPrimary)
                    .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                    .frame(minHeight: commandTitleHeight, alignment: .top)
            }
            .shadow(color: PSThemePalette.darkCanvas.opacity(0.9), radius: 2, y: 1)
            .frame(width: width).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel(psLocalizedString(titleKey)).accessibilityValue(value)
        .accessibilityAddTraits(active ? .isSelected : []).accessibilityIdentifier(identifier)
    }

    private var touchLayoutChoices: some View {
        VStack(spacing: 0) {
            ForEach(PSVirtualGamepadStyle.allCases) { style in
                PSStreamingOptionRow(title: psLocalizedString(style.titleKey), icon: style == .fusion ? "hand.point.up.left" : "gamecontroller",
                                     selected: streamStore.touchOverlayMode == .fullGamepad && controllerStore.preferences.gamepadStyle == style) {
                    controllerStore.preferences.gamepadStyle = style
                    controllerStore.preferences.touchOverlayMode = .fullGamepad
                    streamStore.touchOverlayMode = .fullGamepad
                    streamStore.controlsSurface = .hidden
                }
            }
            ForEach([PSTouchOverlayMode.touchpadOnly, .hidden]) { mode in
                PSStreamingOptionRow(title: psLocalizedString(mode == .touchpadOnly ? "controller.touch.mode.touchpad_only" : "controller.touch.mode.hidden"),
                                     icon: mode == .touchpadOnly ? "rectangle.and.hand.point.up.left" : "eye.slash", selected: streamStore.touchOverlayMode == mode) {
                    controllerStore.preferences.touchOverlayMode = mode
                    streamStore.touchOverlayMode = mode
                    streamStore.controlsSurface = .hidden
                }
            }
        }
    }

    private func resumeCenter() { streamStore.controlsSurface = streamStore.isStreaming ? .controlCenter : .hidden }

    private func persistVideoChange(_ update: (inout PSVideoTargetConfig) -> Void) {
        let target = streamStore.activeVideoTarget
        var config = settingsStore.videoConfig(for: target)
        update(&config)
        settingsStore.updateVideoConfig(config, for: target)
    }

    private var pictureSettings: some View {
        VStack(alignment: .leading, spacing: 24) {
            pictureSection("stream.rail.aspect") {
                ForEach(PSVideoAspectMode.allCases) { mode in
                    PSStreamingOptionRow(title: aspectLabel(mode), selected: streamStore.aspectMode == mode) {
                        streamStore.aspectMode = mode
                        persistVideoChange { $0.aspectMode = mode }
                    }
                }
            }
            pictureSection("settings.video.render_preset") {
                ForEach(PSMetalRenderPreset.allCases) { preset in
                    PSStreamingOptionRow(title: renderPresetLabel(preset), selected: streamStore.renderPreset == preset) {
                        streamStore.renderPreset = preset
                        persistVideoChange { $0.renderPreset = preset }
                    }
                }
            }
            PSStreamingOptionRow(title: psLocalizedString("settings.video.frame_generation"), icon: "square.2.layers.3d",
                                 selected: streamStore.frameGenerationEnabled) {
                let next = !streamStore.frameGenerationEnabled
                streamStore.frameGenerationEnabled = next
                persistVideoChange { $0.frameGenerationEnabled = next }
            }.accessibilityIdentifier("stream-frame-generation")
            if showsFrameGeneration120Hint {
                Text(psLocalizedString("settings.video.generation_120_hint"))
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.darkTextSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if streamStore.frameGenerationEnabled {
                pictureSection("settings.video.generation_pacing") {
                    ForEach(PSFrameGenerationPacing.allCases) { pacing in
                        PSStreamingOptionRow(title: psLocalizedString(pacing.localizationKey), selected: pacing == streamStore.frameGenerationPacing) {
                            streamStore.frameGenerationPacing = pacing
                            persistVideoChange { $0.frameGenerationPacing = pacing }
                        }
                    }
                }
                pictureSection("settings.video.generation_resolution") {
                    ForEach(PSFrameGenerationResolution.allCases) { resolution in
                        PSStreamingOptionRow(title: psLocalizedString(resolution.localizationKey), selected: resolution == streamStore.frameGenerationResolution) {
                            streamStore.frameGenerationResolution = resolution
                            persistVideoChange { $0.frameGenerationResolution = resolution }
                        }
                    }
                }
            }
            pictureSection("settings.video.deband") {
                ForEach(PSVideoDebandMode.allCases) { mode in
                    PSStreamingOptionRow(title: psLocalizedString(mode.localizationKey), selected: streamStore.deband == mode) {
                        streamStore.deband = mode
                        persistVideoChange { $0.deband = mode }
                    }.accessibilityIdentifier("stream-deband-\(mode.rawValue)")
                }
            }
        }
    }

    private var showsFrameGeneration120Hint: Bool {
        guard streamStore.metricContent().target.fps == .fps60 else { return false }
        let screen = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow?.screen }.first
        return screen.map { $0.maximumFramesPerSecond < 120 } ?? false
    }

    private func pictureSection<Content: View>(_ titleKey: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(psLocalizedString(titleKey)).psFont(.caption, weight: .semibold)
                .foregroundStyle(PSThemePalette.darkBrandAccent)
            VStack(spacing: 0, content: content)
        }
    }

    private var diagnosticsContent: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            VStack(spacing: 0) {
                ForEach(streamStore.metricContent().rows) { row in
                    diagnosticFact(label: psLocalizedString(row.id), value: row.value, tone: row.tone)
                }
            }
        }
    }

    private func diagnosticFact(label: String, value: String, tone: PSStatusTone = .neutral) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(label).psFont(.caption).foregroundStyle(PSThemePalette.darkTextSecondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Text(value).psFont(.subheadline, weight: .semibold, monospacedDigits: true)
                .foregroundStyle(tone == .neutral ? PSThemePalette.darkTextPrimary : tone.foreground(forceDark: true))
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 12)
        .overlay(alignment: .bottom) { Rectangle().fill(PSThemePalette.darkTextPrimary.opacity(0.1)).frame(height: 0.5) }
    }

    private func showToast(_ text: String) {
        toastTask?.cancel(); toastMessage = text
        toastTask = Task { @MainActor in
            try? await Task.sleep(for: .seconds(1.8))
            guard !Task.isCancelled else { return }
            toastMessage = nil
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

/// 蒙层覆盖整幅画面，柔和压低亮度以承托文字，保持连续的视觉边界。
struct PSStreamingOverlayBackdrop: View {
    var emphasized = false
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    var body: some View {
        Group {
            if reduceTransparency {
                PSThemePalette.darkCanvas.opacity(emphasized ? 1 : 0.94)
            } else if emphasized {
                LinearGradient(colors: [PSThemePalette.darkCanvas.opacity(0.46), PSThemePalette.darkCanvas.opacity(0.88), PSThemePalette.darkCanvas.opacity(0.7)],
                               startPoint: .top, endPoint: .bottom)
            } else {
                PSThemePalette.darkCanvas.opacity(0.16)
            }
        }.ignoresSafeArea()
    }
}

/// 串流子页共用透明标题栏，关闭入口固定，内容按可用高度滚动。
struct PSStreamingOverlayPage<Content: View>: View {
    let title: String
    var maximumWidth: CGFloat = 440
    var maximumHeight: CGFloat = 540
    let onClose: () -> Void
    @ViewBuilder let content: () -> Content

    var body: some View {
        GeometryReader { geometry in
            VStack(alignment: .leading, spacing: 16) {
                HStack(alignment: .center, spacing: 16) {
                    Text(title).psFont(.headline, weight: .semibold)
                        .foregroundStyle(PSThemePalette.darkTextPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    Button(action: onClose) {
                        Image(systemName: "xmark").font(.system(size: 17, weight: .medium))
                            .foregroundStyle(PSThemePalette.darkTextSecondary)
                            .frame(width: 44, height: 44).contentShape(Circle())
                    }.buttonStyle(.plain).accessibilityLabel(psLocalizedString("common.close"))
                }
                ScrollView {
                    content().frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, 12)
                }.scrollBounceBehavior(.basedOnSize)
            }
            .shadow(color: PSThemePalette.darkCanvas.opacity(0.8), radius: 2, y: 1)
            .frame(width: max(1, min(maximumWidth, geometry.size.width - 48)),
                   height: max(1, min(maximumHeight, geometry.size.height - 32)))
            .position(x: geometry.size.width / 2, y: geometry.size.height / 2)
            .accessibilityElement(children: .contain).accessibilityAddTraits(.isModal)
            .accessibilityAction(.escape, onClose)
        }
    }
}

struct PSStreamingOptionRow: View {
    let title: String
    var icon: String? = nil
    var selected = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 14) {
                if let icon {
                    Image(systemName: icon).font(.system(size: 19, weight: .regular))
                        .foregroundStyle(PSThemePalette.darkBrandAccent).frame(width: 28)
                }
                Text(title).psFont(.body, weight: selected ? .semibold : .regular)
                    .foregroundStyle(PSThemePalette.darkTextPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Image(systemName: "checkmark").font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(PSThemePalette.darkBrandAccent).opacity(selected ? 1 : 0)
            }
            .padding(.vertical, 12).frame(minHeight: 48).contentShape(Rectangle())
            .overlay(alignment: .bottom) { Rectangle().fill(PSThemePalette.darkTextPrimary.opacity(0.1)).frame(height: 0.5) }
        }.buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct PSStreamingTextButtonStyle: ButtonStyle {
    var prominent = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label.psFont(.body, weight: prominent ? .semibold : .medium)
            .foregroundStyle(prominent ? PSThemePalette.darkBrandAccent : PSThemePalette.darkTextSecondary)
            .padding(.horizontal, 12).frame(minHeight: 44)
            .opacity(configuration.isPressed ? 0.6 : 1)
            .contentShape(Rectangle())
    }
}
