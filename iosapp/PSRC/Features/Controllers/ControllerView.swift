import SwiftUI

enum ControllerSectionRoute: String, PSSecondaryRoute {
    case connection
    case touch
    case mapping
    case haptics
    case shortcuts

    var id: String { rawValue }

    var titleKey: String {
        switch self {
        case .connection: return "controller.route.connection.title"
        case .touch: return "controller.route.touch.title"
        case .mapping: return "controller.route.mapping.title"
        case .haptics: return "controller.route.haptics.title"
        case .shortcuts: return "controller.route.shortcuts.title"
        }
    }

    var subtitleKey: String {
        switch self {
        case .connection: return "controller.route.connection.subtitle"
        case .touch: return "controller.route.touch.subtitle"
        case .mapping: return "controller.route.mapping.subtitle"
        case .haptics: return "controller.route.haptics.subtitle"
        case .shortcuts: return "controller.route.shortcuts.subtitle"
        }
    }

    var systemImage: String {
        switch self {
        case .connection: return "gamecontroller"
        case .touch: return "hand.tap"
        case .mapping: return "slider.horizontal.3"
        case .haptics: return "waveform.path"
        case .shortcuts: return "command"
        }
    }
}

/// 手柄根页：手机端展示 DualSense 产品概览 + 分组轻容器路由；iPad 宽屏侧栏精简为无图设备摘要，避免与右侧测试舞台重复。
struct ControllerView: View {
    @Bindable var controllerStore: PSRCControllerStore
    @State private var selectedRoute: ControllerSectionRoute = .connection

    var body: some View {
        AdaptiveSectionNavigation(
            pageTitle: psLocalizedString("tab.controller"),
            routes: ControllerSectionRoute.allCases,
            selectedRoute: $selectedRoute,
            rootSection: .controller,
            compactRows: false
        ) {
            controllerOverviewHeader
        } wideHeader: {
            compactWideOverviewHeader
        } detail: { route, _ in
            switch route {
            case .connection:
                ControllerConnectionDetailView(controllerStore: controllerStore)
            case .touch:
                ControllerTouchDetailView(controllerStore: controllerStore)
            case .mapping:
                ControllerMappingDetailView(controllerStore: controllerStore)
            case .haptics:
                ControllerHapticsDetailView(controllerStore: controllerStore)
            case .shortcuts:
                ControllerShortcutsDetailView(controllerStore: controllerStore)
            }
        }
    }

    private var controllerOverviewHeader: some View {
        let connected = controllerStore.selectedController
        return VStack(alignment: .leading, spacing: 12) {
            Image("DualSenseProduct")
                .resizable()
                .scaledToFit()
                .frame(maxWidth: .infinity)
                .frame(height: 132)
                .shadow(color: .black.opacity(0.20), radius: 12, x: 0, y: 6)
                .accessibilityHidden(true)

            overviewStatusBlock(connected: connected)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// iPad 宽屏左侧 220pt 侧栏仅显示紧凑设备摘要，彻底消除与右侧 DualSense 交互测试图的重复堆叠。
    private var compactWideOverviewHeader: some View {
        let connected = controllerStore.selectedController
        return VStack(alignment: .leading, spacing: 6) {
            PSEyebrow(text: "DUALSENSE")
            overviewStatusBlock(connected: connected)
        }
        .padding(.horizontal, 12)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private func overviewStatusBlock(connected: PSConnectedControllerInfo?) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(connected?.productName ?? psLocalizedString("controller.overview.title"))
                .psFont(.headline, weight: .semibold)
                .foregroundStyle(PSThemePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)

            if controllerStore.hasPhysicalControllerConnected {
                HStack(spacing: 6) {
                    Circle()
                        .fill(PSThemePalette.success)
                        .frame(width: 6, height: 6)
                        .accessibilityHidden(true)
                    Text(
                        psLocalizedFormat(
                            "controller.overview.connected_count_format",
                            Int64(controllerStore.connectedControllers.count)
                        )
                    )
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
            } else {
                Text(psLocalizedString("controller.overview.empty_subtitle"))
                    .psFont(.caption)
                    .foregroundStyle(PSThemePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}
