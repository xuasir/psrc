import SwiftUI
import XCTest
@testable import PSRC

@MainActor
final class PSTraceRuntimeTests: XCTestCase {
    private func rows(_ file: URL) throws -> [PSTraceEnvelope] {
        try Data(contentsOf: file).split(separator: 0x0A).map { try JSONDecoder().decode(PSTraceEnvelope.self, from: $0) }
    }

    func testSessionFailureHealthWindowsAndHistoryAfterRestart() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let writer = PSTraceWriter(rootDirectory: root, profile: .production)
        var trace = PSStreamTrace(writer: writer)
        let attempt = UUID()
        trace.begin(attempt, route: "direct", host: .candidate(name: "SECRET-HOST", address: "192.0.2.50", model: .ps5),
                    video: .defaults(for: .ps5), audio: .init())
        trace.setGeneration(1)
        let snapshot = PSNativeSessionStatus.Snapshot(phase: "streaming", controlReady: true, message: nil,
            recovery: .init(interrupted: false, resumeAttempt: 0, resumeAttemptLimit: 3, interruptionReason: nil))
        func status(_ received: UInt64, _ ns: UInt64) -> PSNativeSessionStatus {
            .init(snapshot: snapshot, loginPinRequested: nil, paused: false, displayProhibited: false,
                  route: "direct", rttMs: nil, bitrateKbps: 4500, receivedPackets: received, lostPackets: 1,
                  recoveredUnits: 1, lostFrames: 0, queueDropped: 0, clockNs: ns, protocolDropped: 0)
        }
        var media = PSMediaStatistics.Snapshot()
        trace.sample(status(10, 1_000_000_000), media, .init())
        media.decoded = 4; media.presented = 3
        media.generatedPresented = 2; media.generatedInEpoch = true; media.generationMode = "30->60"
        media.measuredLatencySumMs = 60; media.measuredLatencyCount = 3; media.flowGPUP95Ms = 2.5
        media.drawableWaitP95Ms = 0
        media.gpuExecutionP95Ms = 2.25
        trace.sample(status(15, 2_000_000_000), media, .init())
        trace.event("videoStalled", .recovery, ["credentials": .object(["token": "SECRET-TOKEN"])])
        trace.setGeneration(2)
        trace.sample(status(2, 3_000_000_000), media, .init())
        trace.event("displayFirstPresent", .presentation)
        trace.end(failed: true, reason: "connection")
        await writer.flush()

        let reopened = PSTraceWriter(rootDirectory: root, profile: .off)
        let history = await reopened.diagnosticRecords()
        XCTAssertTrue(history.contains { $0.id == attempt.uuidString && $0.isStream && !$0.isActive && $0.endedAt != nil })
        XCTAssertTrue(history.contains { $0.operation == "videoStalled" })
        let file = try await reopened.export(.latestStream)
        defer { try? FileManager.default.removeItem(at: file) }
        let timeline = try rows(file)
        XCTAssertEqual(timeline.first?.event, "streamRequested")
        XCTAssertEqual(timeline.last?.event, "streamFailed")
        guard case .object(let coverage) = timeline.first?.payload["archive"] else { return XCTFail("archive coverage") }
        XCTAssertEqual(coverage["ended"], true)
        let attachment = XCTAttachment(contentsOfFile: file)
        attachment.name = "psrc-ios-session-smoke.jsonl"
        attachment.lifetime = .keepAlways
        add(attachment)
        XCTAssertTrue(timeline.allSatisfy { $0.schemaVersion == 3 && $0.payload["attemptId"] == .string(attempt.uuidString) })
        XCTAssertTrue(zip(timeline, timeline.dropFirst()).allSatisfy { $0.seq < $1.seq })
        let network = timeline.filter { $0.event == "networkHealthSnapshot" }
        let display = timeline.filter { $0.event == "displayHealthSnapshot" }
        XCTAssertEqual(network.map { $0.payload["sampleId"] }, display.map { $0.payload["sampleId"] })
        XCTAssertEqual(network.map { $0.payload["receivedDelta"] }, [.null, 5, .null])
        XCTAssertEqual(display[1].payload["presentDelta"], 3)
        XCTAssertEqual(display.map { $0.payload["generatedDelta"] }, [.null, 2, .null])
        XCTAssertEqual(display[1].payload["fps"], 3); XCTAssertEqual(display[1].payload["genFPS"], 5)
        XCTAssertEqual(display[1].payload["frameLatencyMs"], 20)
        XCTAssertEqual(display[1].payload["flowGPUP95Ms"], .double(2.5))
        XCTAssertEqual(display[0].payload["gpuExecutionP95Ms"], .null)
        XCTAssertEqual(display[1].payload["drawableWaitP95Ms"], 0)
        XCTAssertEqual(display[1].payload["gpuExecutionP95Ms"], .double(2.25))
        XCTAssertEqual(network[1].payload["rttMs"], .null)
        XCTAssertFalse(try String(contentsOf: file, encoding: .utf8).contains("SECRET"))
        await reopened.clearFiles()
        let empty = await reopened.diagnosticRecords()
        XCTAssertTrue(empty.isEmpty)
    }

    func testModesManualCaptureStableExportAndStorageFailure() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let writer = PSTraceWriter(rootDirectory: root, profile: .off, budgetOverride: .init(maxFileBytes: 3500, maxFiles: 2), lightweight: true)
        func log(_ event: String, _ importance: PSTraceImportance) {
            writer.record(.init(category: .log, domain: "test", event: event, payload: ["sample": .string(String(repeating: "x", count: 320))],
                                dimension: .core, importance: importance, operationID: nil))
        }
        log("disabled", .essential)
        try await writer.startCapture()
        for _ in 0..<15 { log("captureDetail", .raw) }
        let stopped = await writer.stopCapture()
        let record = try XCTUnwrap(stopped)
        XCTAssertFalse(writer.isCapturing)
        let capture = try await writer.export(.record(record.id))
        defer { try? FileManager.default.removeItem(at: capture) }
        XCTAssertEqual(try rows(capture).filter { $0.event == "captureDetail" }.count, 15)
        writer.setProfile(.dev)
        await writer.flush()
        log("sampledOut", .debug)
        log("kept", .key)
        let exported = try await writer.export(.current)
        defer { try? FileManager.default.removeItem(at: exported) }
        let before = try Data(contentsOf: exported)
        writer.setLightweight(false)
        log("devDetail", .debug)
        let all = try await writer.export(.all)
        defer { try? FileManager.default.removeItem(at: all) }
        XCTAssertEqual(try Data(contentsOf: exported), before)
        let events = try rows(all).map(\.event)
        XCTAssertTrue(events.contains("devDetail"))
        XCTAssertFalse(events.contains("disabled") || events.contains("sampledOut"))
        let files = await writer.traceFiles()
        XCTAssertLessThanOrEqual(files.count, 2)
        let invalid = root.appendingPathComponent("occupied")
        try Data([1]).write(to: invalid)
        let broken = PSTraceWriter(rootDirectory: invalid, profile: .production)
        do { _ = try await broken.export(.current); XCTFail("expected storage failure") }
        catch { XCTAssertTrue(error is PSTraceStorageFailure) }
    }

    func testDiagnosticsSettingsRenderAndNativeDiscoveryFailure() async throws {
        let store = PSRCStreamStore()
        store.appendLog(.info, subsystem: "layout-test", message: "LOG_PREVIEW_SENTINEL")
        let view = SettingsDiagnosticsDetailView(hostStore: PSRCHostStore(defaults: .standard), settingsStore: PSRCSettingsStore(), streamStore: store)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let previousWindow = scene.keyWindow
        let host = UIHostingController(rootView: view.dynamicTypeSize(.large))
        window.frame = CGRect(x: 0, y: 0, width: 393, height: 852)
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer {
            window.isHidden = true
            previousWindow?.makeKey()
        }
        for (name, size) in [("standard", DynamicTypeSize.large), ("accessibility", .accessibility1)] {
            host.rootView = view.dynamicTypeSize(size)
            host.view.layoutIfNeeded()
            let image = UIGraphicsImageRenderer(bounds: host.view.bounds).image { _ in
                XCTAssertTrue(host.view.drawHierarchy(in: host.view.bounds, afterScreenUpdates: true))
            }
            let attachment = XCTAttachment(image: image)
            attachment.name = "diagnostics-log-actions-\(name)"
            attachment.lifetime = .keepAlways
            add(attachment)
        }
        await store.startSession(for: .candidate(name: "SECRET-HOST", address: "192.0.2.50", model: .ps5),
                                 videoConfig: .defaults(for: .ps5), audioConfig: .init(), preferredTouchMode: .hidden)
        let attempt = try XCTUnwrap(store.traceAttemptID)
        let failure = try await PSTrace.writer.export(.record(attempt))
        defer { try? FileManager.default.removeItem(at: failure) }
        XCTAssertEqual(try rows(failure).last?.payload["reason"], "credentials")
        do {
            let _: String = try await PSRCNativeCall.invoke("validateAddress", fields: ["address": ""])
            XCTFail("expected validation error")
        } catch {
            let file = try await PSTrace.writer.export(.current)
            defer { try? FileManager.default.removeItem(at: file) }
            XCTAssertTrue(try rows(file).contains { $0.event == "requestFailed" && $0.payload["action"] == "validateAddress" })
        }
    }
}
