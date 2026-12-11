import SwiftUI
import UIKit

private struct PSTraceShareFile: Identifiable {
    let url: URL
    var id: URL { url }
}

private struct PSTraceShareSheet: UIViewControllerRepresentable {
    let file: URL
    func makeUIViewController(context: Context) -> UIActivityViewController {
        let controller = UIActivityViewController(activityItems: [file], applicationActivities: nil)
        controller.completionWithItemsHandler = { _, _, _, _ in try? FileManager.default.removeItem(at: file) }
        return controller
    }
    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}

struct PSTraceControls: View {
    enum Surface { case settings, stream, failure }
    let surface: Surface
    var attempt: String?
    var onCopy: (() -> Void)?
    var onClear: () -> Void = {}
    @State private var records: [PSTraceRecord] = []
    @State private var health: PSTraceWriterStatus?
    @State private var busy = false
    @State private var share: PSTraceShareFile?
    @State private var errorKey: String?
    @State private var confirmsClear = false
    @State private var copied = false
    private var capture: PSTraceRecord? { records.first { !$0.isStream && $0.operation == nil && $0.isActive } }

    var body: some View {
        VStack(alignment: .leading, spacing: surface == .settings ? PSLayoutPolicy.settingsRowSpacing : 4) {
            if surface == .settings {
                fileActions
            }
            if surface != .failure {
                action(capture == nil ? "trace.capture.start" : "trace.capture.stop", icon: capture == nil ? "record.circle" : "stop.circle") {
                    if let capture {
                        _ = await PSTrace.writer.stopCapture()
                        try await export(.record(capture.id))
                    } else { try await PSTrace.writer.startCapture() }
                }
                if let capture {
                    TimelineView(.periodic(from: .now, by: 1)) { tick in
                        let remaining = max(0, 300 - Int(tick.date.timeIntervalSince(capture.startedAt)))
                        Text(verbatim: String(format: "%d:%02d", remaining / 60, remaining % 60))
                            .psFont(.caption, monospacedDigits: true).accessibilityLabel(psLocalizedString("trace.capture.remaining"))
                    }
                }
            }
            if surface == .settings {
                if let health, health.storageFailures > 0 || health.droppedRows > 0 || health.storageDroppedRows > 0 {
                    PSSettingsFact(label: psLocalizedString("trace.health.loss"), value: String(health.droppedRows + health.storageDroppedRows), valueTone: .warning)
                    PSSettingsFact(label: psLocalizedString("trace.health.storage"), value: String(health.storageFailures), valueTone: .warning)
                }
                PSSettingsForm(title: psLocalizedString("trace.history")) {
                    if records.isEmpty {
                        Text(psLocalizedString("trace.history.empty")).psFont(.caption)
                            .foregroundStyle(PSThemePalette.textSecondary)
                    }
                    ForEach(records) { record in
                        let kind = record.isStream ? "trace.kind.stream" : record.operation != nil ? "trace.kind.issue" : "trace.kind.manual"
                        let state = record.isActive ? "trace.state.active" : record.endedAt == nil ? "trace.state.interrupted" : "trace.state.finished"
                        let label = [psLocalizedString(kind), psLocalizedString(state), record.startedAt.formatted(date: .abbreviated, time: .standard)].joined(separator: " · ")
                        PSSettingsActionButton(title: label, subtitle: record.trimmedParts > 0 ? psLocalizedString("trace.history.trimmed") : record.partialStart ? psLocalizedString("trace.history.partial") : nil,
                                               systemImage: "square.and.arrow.up") {
                            run { try await export(.record(record.id)) }
                        }
                    }
                }
            } else {
                action("trace.export.session", icon: "square.and.arrow.up") {
                    try await export(attempt.map(PSTraceExportSelection.record) ?? .latestStream)
                }
            }
        }
        .disabled(busy)
        .task { await refresh() }
        .onReceive(NotificationCenter.default.publisher(for: .psTraceHistoryChanged).receive(on: RunLoop.main)) { _ in
            Task { await refresh() }
        }
        .confirmationDialog(psLocalizedString("trace.clear.confirm"), isPresented: $confirmsClear, titleVisibility: .visible) {
            Button(psLocalizedString("settings.diagnostics.clear_logs"), role: .destructive) {
                run { await PSTrace.writer.clearFiles(); onClear() }
            }
            Button(psLocalizedString("common.cancel"), role: .cancel) {}
        }
        .sheet(item: $share) { file in PSTraceShareSheet(file: file.url) }
        .alert(psLocalizedString(errorKey ?? "trace.error.storage"),
               isPresented: Binding(get: { errorKey != nil }, set: { if !$0 { errorKey = nil } })) {
            Button(psLocalizedString("common.close")) { errorKey = nil }
        }
    }

    private var fileActions: some View {
        PSSettingsGroup {
            action("trace.export.latest", icon: "clock.arrow.circlepath") { try await export(.latestStream) }
            action("trace.export.current", icon: "doc.text") { try await export(.current) }
            action("trace.export.all", icon: "doc.on.doc") { try await export(.all) }
            if let onCopy {
                PSSettingsActionButton(title: psLocalizedString(copied ? "settings.diagnostics.copied" : "settings.diagnostics.copy_text"),
                                       systemImage: copied ? "checkmark" : "doc.on.clipboard") {
                    onCopy()
                    copied = true
                }
            }
            PSSettingsActionButton(title: psLocalizedString("settings.diagnostics.clear_logs"), systemImage: "trash", role: .destructive) {
                confirmsClear = true
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("diagnostic-log-actions")
    }

    private func refresh() async {
        records = await PSTrace.writer.diagnosticRecords()
        if surface == .settings { health = await PSTrace.writer.status() }
    }

    private func export(_ selection: PSTraceExportSelection) async throws {
        share = PSTraceShareFile(url: try await PSTrace.writer.export(selection))
    }

    private func run(_ operation: @escaping @MainActor () async throws -> Void) {
        guard !busy else { return }
        copied = false
        busy = true
        Task { @MainActor in
            defer { busy = false }
            do { try await operation() }
            catch { errorKey = (error as? CocoaError)?.code == .fileNoSuchFile ? "trace.error.empty" : "trace.error.storage" }
            await refresh()
        }
    }

    @ViewBuilder private func action(_ key: String, icon: String, perform: @escaping @MainActor () async throws -> Void) -> some View {
        if surface == .settings {
            PSSettingsActionButton(title: psLocalizedString(key), systemImage: icon) { run(perform) }
        } else {
            Button { run(perform) } label: {
                Label(psLocalizedString(key), systemImage: icon).frame(maxWidth: .infinity, alignment: .leading)
            }.buttonStyle(PSStreamingTextButtonStyle(prominent: true))
        }
    }
}
