import SwiftUI

@main
struct PSRCApp: App {
    @State private var hostStore = PSRCHostStore(defaults: .standard)
    @State private var settingsStore = PSRCSettingsStore()
    @State private var controllerStore = PSRCControllerStore()
    @State private var streamStore = PSRCStreamStore()

    init() { PSTrace.install() }

    var body: some Scene {
        WindowGroup {
            AppRootView(
                hostStore: hostStore,
                settingsStore: settingsStore,
                controllerStore: controllerStore,
                streamStore: streamStore
            )
            .preferredColorScheme(settingsStore.preferredColorScheme)
            .environment(\.locale, settingsStore.resolvedLocale)
            .tint(PSThemePalette.brandAccent)
        }
    }
}
