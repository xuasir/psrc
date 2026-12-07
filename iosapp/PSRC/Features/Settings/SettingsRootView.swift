import SwiftUI

/// 设置根页：胶囊搜索栏 + 三大清晰分组轻容器路由行 + 宽屏 220pt 侧栏（宽屏搜索结果展示在右侧主阅读区）。
struct SettingsRootView: View {
    @Environment(\.psUsesSideNavigation) private var usesSideNavigation
    @Bindable var settingsStore: PSRCSettingsStore
    @Bindable var hostStore: PSRCHostStore
    @Bindable var streamStore: PSRCStreamStore
    @Binding var requestedRoute: SettingsSectionRoute?
    var onOpenHostDetail: ((String) -> Void)? = nil

    @State private var selectedRoute: SettingsSectionRoute = .video
    @State private var searchText: String = ""

    private var trimmedQuery: String {
        searchText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var searchResults: [SettingsSearchEntry] {
        SettingsSearchCatalog.search(searchText)
    }

    private var routeGroups: [[SettingsSectionRoute]] {
        [
            [.video, .audioNetwork],
            [.profiles, .consoles],
            [.general, .diagnostics, .about]
        ]
    }

    private var groupTitles: [String] {
        [
            psLocalizedString("settings.group.play"),
            psLocalizedString("settings.group.consoles_profiles"),
            psLocalizedString("settings.group.app")
        ]
    }

    var body: some View {
        AdaptiveSectionNavigation(
            pageTitle: psLocalizedString("tab.settings"),
            routes: SettingsSectionRoute.allCases,
            selectedRoute: $selectedRoute,
            compactRows: true,
            routeGroups: routeGroups,
            groupTitles: groupTitles,
            showsRouteList: usesSideNavigation || trimmedQuery.isEmpty,
            externalRouteRequest: $requestedRoute
        ) {
            VStack(alignment: .leading, spacing: 12) {
                PSContentSearch(
                    placeholder: psLocalizedString("settings.search.placeholder"),
                    text: $searchText
                )
                .accessibilityIdentifier("settings-search")

                if !trimmedQuery.isEmpty {
                    searchResultsSection
                }
            }
        } wideHeader: {
            PSContentSearch(
                placeholder: psLocalizedString("settings.search.placeholder"),
                text: $searchText
            )
            .accessibilityIdentifier("settings-search")
        } detail: { route in
            if usesSideNavigation && !trimmedQuery.isEmpty {
                PSPageScroll(spacing: 16, maxWidth: PSLayoutPolicy.readableDetailMaxWidth) {
                    searchResultsSection
                }
            } else {
                switch route {
                case .general:
                    SettingsGeneralDetailView(settingsStore: settingsStore)
                case .video:
                    SettingsVideoDetailView(settingsStore: settingsStore)
                case .audioNetwork:
                    SettingsAudioNetworkDetailView(settingsStore: settingsStore)
                case .profiles:
                    SettingsProfilesDetailView(settingsStore: settingsStore)
                case .consoles:
                    SettingsConsolesDetailView(hostStore: hostStore, settingsStore: settingsStore, onOpenHostDetail: onOpenHostDetail)
                case .diagnostics:
                    SettingsDiagnosticsDetailView(hostStore: hostStore, settingsStore: settingsStore, streamStore: streamStore)
                case .about:
                    SettingsAboutDetailView()
                }
            }
        }
    }

    private var searchResultsSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            if searchResults.isEmpty {
                Text(psLocalizedString("settings.search.empty"))
                    .psFont(.subheadline)
                    .foregroundStyle(PSThemePalette.textSecondary)
                    .padding(.vertical, 8)
                    .accessibilityIdentifier("settings-search-empty")
            } else {
                PSSettingsGroup {
                    ForEach(searchResults) { entry in
                        Button {
                            requestedRoute = entry.route
                            if usesSideNavigation {
                                searchText = ""
                            }
                        } label: {
                            HStack(spacing: 12) {
                                Image(systemName: entry.route.systemImage)
                                    .font(.system(size: 16, weight: .regular))
                                    .foregroundStyle(PSThemePalette.brandAccent)
                                    .frame(width: 24)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(psLocalizedString(entry.titleKey))
                                        .psFont(.body, weight: .medium)
                                        .foregroundStyle(PSThemePalette.textPrimary)
                                    Text(psLocalizedString(entry.route.titleKey))
                                        .psFont(.caption)
                                        .foregroundStyle(PSThemePalette.textSecondary)
                                }
                                Spacer(minLength: 8)
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(PSThemePalette.textSecondary.opacity(0.75))
                            }
                            .padding(.horizontal, 16)
                            .padding(.vertical, 10)
                            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("settings-search-result-\(entry.id)")
                    }
                }
            }
        }
    }
}
