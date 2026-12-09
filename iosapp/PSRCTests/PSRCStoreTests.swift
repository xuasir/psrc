import Foundation
import XCTest
@testable import PSRC

@MainActor
final class PSRCStoreTests: XCTestCase {
    func testVirtualLayoutDraftHistoryPersistenceAndMigration() throws {
        let name = "PSRC.LayoutTests.\(UUID())", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let store = PSRCControllerStore(defaults: defaults)
        var history = PSVirtualLayoutEditHistory(store.preferences.touchLayouts ?? .init(),
                                                scale: store.preferences.touchScale, opacity: store.preferences.touchOpacity)
        history.beginChange()
        var landscape = history.draft.landscape
        landscape.controls["cross"] = .init(x: 0.7, y: 0.8, hidden: true)
        history.update(landscape, orientation: .landscape)
        history.updateScale(1.3); history.updateOpacity(0.5)
        history.endChange()
        XCTAssertNil(store.preferences.touchLayouts, "草稿保留在编辑器内")
        XCTAssertEqual(store.preferences.touchScale, 1)
        XCTAssertEqual(store.preferences.touchOpacity, 0.78)
        XCTAssertEqual(history.draft.portrait, .init())
        history.undo(); XCTAssertEqual(history.draft.landscape, .init())
        XCTAssertEqual(history.scale, 1); XCTAssertEqual(history.opacity, 0.78)
        history.redo(); XCTAssertEqual(history.draft.landscape, landscape)
        XCTAssertEqual(history.scale, 1.3); XCTAssertEqual(history.opacity, 0.5)
        store.preferences = history.applying(to: store.preferences)
        let restored = PSRCControllerStore(defaults: defaults)
        XCTAssertEqual(restored.preferences.touchLayouts?.landscape, landscape)
        XCTAssertEqual(restored.preferences.touchLayouts?.portrait, .init())
        XCTAssertEqual(restored.preferences.touchScale, 1.3)
        XCTAssertEqual(restored.preferences.touchOpacity, 0.5)
        var old = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(store.preferences)) as? [String: Any])
        old.removeValue(forKey: "touchLayouts"); old["touchOpacity"] = 0.6
        defaults.set(try JSONSerialization.data(withJSONObject: old), forKey: "com.xuasir.psrc.ios.controller.v2")
        let migrated = PSRCControllerStore(defaults: defaults)
        XCTAssertNil(migrated.preferences.touchLayouts)
        XCTAssertEqual(migrated.preferences.touchOpacity, 0.6)
    }

    func testFusionLayoutSelectionAndEditsAreStoredSeparately() throws {
        let name = "PSRC.FusionLayout.\(UUID())", defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let store = PSRCControllerStore(defaults: defaults)
        var classic = PSVirtualGamepadLayouts()
        classic.landscape.preset = .compact
        classic.portrait.controls["cross"] = .init(x: 0.8, y: 0.7)
        store.preferences.touchLayouts = classic

        let restored = PSRCControllerStore(defaults: defaults)
        XCTAssertEqual(restored.preferences.gamepadStyle, .dualSense)
        XCTAssertEqual(restored.preferences.layouts(for: .dualSense), classic)
        restored.preferences.gamepadStyle = .fusion
        var history = PSVirtualLayoutEditHistory(restored.preferences.layouts(for: .fusion))
        var portrait = history.draft.portrait
        portrait.controls["r2"] = .init(x: 0.9, y: 0.8)
        history.update(portrait, orientation: .portrait)
        XCTAssertEqual(restored.preferences.layouts(for: .fusion), .init())
        restored.preferences = history.applying(to: restored.preferences, style: .fusion)

        let saved = PSRCControllerStore(defaults: defaults)
        XCTAssertEqual(saved.preferences.gamepadStyle, .fusion)
        XCTAssertEqual(saved.preferences.layouts(for: .fusion).portrait, portrait)
        XCTAssertEqual(saved.preferences.layouts(for: .fusion).landscape, .init())
        saved.preferences.gamepadStyle = .dualSense
        XCTAssertEqual(saved.preferences.layouts(for: .dualSense), classic)
        XCTAssertEqual(saved.preferences.layouts(for: .fusion).portrait, portrait)
    }

    func testVirtualLayoutEditingMovesControlsAndReleasesHeldInput() throws {
        let surface = PSVirtualGamepadSurfaceView()
        surface.frame = CGRect(x: 0, y: 0, width: 852, height: 393)
        surface.mode = .fullGamepad; surface.hapticsEnabled = false
        surface.setNeedsLayout(); surface.layoutIfNeeded()
        var events: [PSControllerInputSnapshot] = []
        surface.onInput = { events.append($0) }
        let pointer = NSObject()
        let cross = try XCTUnwrap(surface.controls.first { $0.id == "cross" })
        let center = CGPoint(x: cross.frame.midX, y: cross.frame.midY)
        surface.beginPointer(ObjectIdentifier(pointer), at: center, timestamp: 0)
        XCTAssertEqual(events.last?.pressedButtons, [.cross])
        surface.cancelAll(); surface.editing = true
        XCTAssertEqual(events.last, .init())
        surface.onEditControl = { id, value in surface.layouts.landscape.controls[id] = value }
        surface.beginPointer(ObjectIdentifier(pointer), at: center, timestamp: 1)
        surface.movePointer(ObjectIdentifier(pointer), to: CGPoint(x: center.x - 90, y: center.y - 40))
        surface.setNeedsLayout(); surface.layoutIfNeeded()
        surface.endPointer(ObjectIdentifier(pointer), timestamp: 2)
        let moved = try XCTUnwrap(surface.controls.first { $0.id == "cross" })
        XCTAssertEqual(moved.frame.midX, center.x - 90, accuracy: 0.01)
        XCTAssertEqual(moved.frame.midY, center.y - 40, accuracy: 0.01)
        XCTAssertEqual(events.last, .init())
        surface.editing = false
        surface.layouts.landscape.controls["cross"]?.hidden = true
        surface.setNeedsLayout(); surface.layoutIfNeeded()
        XCTAssertFalse(surface.controls.contains { $0.id == "cross" })
        surface.layouts.landscape.controls.removeValue(forKey: "cross")
        surface.setNeedsLayout(); surface.layoutIfNeeded()
        XCTAssertEqual(surface.controls.first { $0.id == "cross" }?.frame, cross.frame)
    }

    @MainActor
    func testRawControllerABIAndPreferenceMigration() throws {
        XCTAssertEqual(MemoryLayout<PSRCControllerInput>.size, 88)
        var snapshot = PSControllerInputSnapshot(); snapshot.pressedButtons = [.l2, .cross]; snapshot.l2Pressure = 0.25
        snapshot.touches = [.init(id: 1, x: 0.5, y: 0.5), .init(id: 2, x: 1, y: 0)]
        let raw = snapshot.nativeRawInput(source: 1, deviceGeneration: 9, enabled: true)
        XCTAssertEqual(raw.controls.l2, 64); XCTAssertEqual(raw.controls.buttons, 1)
        XCTAssertEqual(raw.controls.touch1.id, 1); XCTAssertEqual(raw.controls.touch2.id, 2)
        XCTAssertEqual(raw.device_generation, 9); XCTAssertEqual(raw.orientation_w, 1)
        let name = "PSRC.ControllerMigration.\(UUID().uuidString)"; let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer {defaults.removePersistentDomain(forName: name)}
        var old = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(PSControllerPreferences())) as? [String: Any])
        old.removeValue(forKey: "stickDeadzone"); old["swapCrossAndCircle"] = true
        defaults.set(try JSONSerialization.data(withJSONObject: old), forKey: "com.xuasir.psrc.ios.controller.v2")
        let store = PSRCControllerStore(defaults: defaults)
        XCTAssertTrue(store.preferences.swapCrossAndCircle); XCTAssertEqual(store.preferences.stickDeadzone, 0.08)
    }

    private func previewHostStore(_ bridge: LocalPreviewPSRCBridge) -> PSRCHostStore {
        let account = PSNAccountStore(vault: PSRCSecureVault(service: "PSRC.Tests.\(UUID().uuidString)"))
        return PSRCHostStore(bridge: bridge, accountStore: account)
    }

    private func nativeStreamingStatus(pin: Bool? = nil, paused: Bool = false) -> PSNativeSessionStatus {
        .init(snapshot: .init(phase: "streaming", controlReady: true, message: nil, recovery: .init(interrupted: false, resumeAttempt: 0, resumeAttemptLimit: 3, interruptionReason: nil)), loginPinRequested: pin, paused: paused, displayProhibited: false, route: "direct", rttMs: nil, bitrateKbps: 0, receivedPackets: 0, lostPackets: 0, recoveredUnits: 0, lostFrames: 0, queueDropped: 0, protocolDropped: 0)
    }

    func testVirtualMappingPreservesSharedTargetsAndWireAxes() throws {
        let suite = "PSRC.VirtualTests.\(UUID())"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let controller = PSRCControllerStore(defaults: defaults)
        var events: [PSControllerInputSnapshot] = []
        controller.onVirtualInput = { events.append($0) }
        controller.remap(source: .cross, to: .l2)
        controller.remap(source: .circle, to: .l2)
        controller.setSimulatedButton(.cross, pressed: true)
        controller.setSimulatedButton(.circle, pressed: true)
        controller.setSimulatedButton(.cross, pressed: false)
        XCTAssertEqual(controller.virtualInputSnapshot.nativeVirtualInput.l2, 255)
        controller.setSimulatedButton(.circle, pressed: false)
        XCTAssertEqual(controller.virtualInputSnapshot.nativeVirtualInput.l2, 0)
        controller.updateSimulatedSticks(leftX: -1, leftY: 1, rightX: 2, rightY: -2)
        let wire = controller.virtualInputSnapshot.nativeVirtualInput
        XCTAssertEqual(wire.left_x, -32767); XCTAssertEqual(wire.left_y, -32767)
        XCTAssertEqual(wire.right_x, 32767); XCTAssertEqual(wire.right_y, 32767)
        controller.resetVirtualInput()
        XCTAssertEqual(events.last, .init())
        controller.onVirtualInput = nil
    }

    func testVirtualSurfaceSupportsHeldChordDualSticksTouchAndCancellation() throws {
        let surface = PSVirtualGamepadSurfaceView()
        surface.frame = CGRect(x: 0, y: 0, width: 852, height: 393)
        surface.mode = .fullGamepad; surface.hapticsEnabled = false
        surface.setNeedsLayout(); surface.layoutIfNeeded()
        var snapshot = PSControllerInputSnapshot()
        surface.onInput = { snapshot = $0 }
        let pointers = (0..<6).map { _ in NSObject() }
        func frame(_ kind: PSVirtualGamepadGeometry.Kind) throws -> CGRect {
            try XCTUnwrap(surface.controls.first { $0.kind == kind }).frame
        }
        func center(_ frame: CGRect) -> CGPoint { CGPoint(x: frame.midX, y: frame.midY) }
        let l2 = try frame(.button(.l2)), cross = try frame(.button(.cross))
        surface.beginPointer(ObjectIdentifier(pointers[0]), at: center(l2), timestamp: 0)
        surface.beginPointer(ObjectIdentifier(pointers[1]), at: center(cross), timestamp: 0)
        XCTAssertTrue(snapshot.pressedButtons.isSuperset(of: [.l2, .cross]))
        let left = try frame(.stick(left: true)), right = try frame(.stick(left: false))
        surface.beginPointer(ObjectIdentifier(pointers[2]), at: center(left), timestamp: 0)
        surface.movePointer(ObjectIdentifier(pointers[2]), to: CGPoint(x: left.maxX, y: left.midY))
        surface.beginPointer(ObjectIdentifier(pointers[3]), at: CGPoint(x: right.midX, y: right.minY), timestamp: 0)
        XCTAssertEqual(snapshot.leftStickX, 1); XCTAssertEqual(snapshot.rightStickY, 1)
        let pad = try frame(.touchpad)
        surface.beginPointer(ObjectIdentifier(pointers[4]), at: center(pad), timestamp: 0)
        surface.beginPointer(ObjectIdentifier(pointers[5]), at: CGPoint(x: pad.minX + 2, y: pad.minY + 2), timestamp: 0)
        XCTAssertEqual(snapshot.touches.count, 2)
        XCTAssertNotEqual(snapshot.touches[0].id, snapshot.touches[1].id)
        surface.endPointer(ObjectIdentifier(pointers[1]), timestamp: 1)
        XCTAssertTrue(snapshot.pressedButtons.contains(.l2)); XCTAssertFalse(snapshot.pressedButtons.contains(.cross))
        surface.endPointer(ObjectIdentifier(pointers[2]), timestamp: 1, cancelled: true)
        XCTAssertEqual(snapshot.leftStickX, 0); XCTAssertEqual(snapshot.rightStickY, 1)
        surface.cancelAll()
        XCTAssertEqual(snapshot, .init())
    }

    func testVirtualSessionGateAndModeChangesReleaseInput() {
        let controller = PSRCControllerStore()
        let stream = PSRCStreamStore()
        stream.state = .streaming(hostName: "Fixture")
        stream.showsControlsOverlay = false
        stream.bindVirtualController(controller)
        XCTAssertTrue(stream.allowsControllerOverlay)
        XCTAssertTrue(stream.virtualControlsEnabled)
        let feedbackStops = controller.feedbackStopCount
        for _ in 0..<10 { stream.state = .streaming(hostName: "Fixture") }
        XCTAssertEqual(controller.feedbackStopCount, feedbackStops, "重复状态发布应保留正在执行的震动和扳机")
        controller.setSimulatedButton(.cross, pressed: true)
        stream.showsControlsOverlay = true
        XCTAssertEqual(controller.feedbackStopCount, feedbackStops + 1)
        XCTAssertFalse(stream.virtualControlsEnabled)
        XCTAssertEqual(controller.virtualInputSnapshot, .init())
        stream.showsControlsOverlay = false
        controller.setSimulatedButton(.l2, pressed: true)
        stream.touchOverlayMode = .hidden
        XCTAssertEqual(controller.virtualInputSnapshot, .init())
        controller.setSimulatedButton(.cross, pressed: true)
        stream.state = .connecting(hostName: "Fixture")
        XCTAssertEqual(controller.virtualInputSnapshot, .init())
        stream.unbindVirtualController()
    }

    func testFusionTouchesKeepTheirOwnersAndAimReturnsToCenter() async throws {
        let surface = PSVirtualGamepadSurfaceView()
        surface.frame = CGRect(x: 0, y: 0, width: 852, height: 393)
        surface.mode = .fullGamepad
        surface.style = .fusion
        surface.hapticsEnabled = false
        surface.tapToClick = false
        surface.setNeedsLayout()
        surface.layoutIfNeeded()
        var snapshot = PSControllerInputSnapshot()
        surface.onInput = { snapshot = $0 }
        let fingers = (0..<8).map { _ in NSObject() }
        func key(_ index: Int) -> ObjectIdentifier { ObjectIdentifier(fingers[index]) }
        func control(_ id: String) throws -> PSVirtualGamepadGeometry.Control {
            try XCTUnwrap(surface.controls.first { $0.id == id })
        }
        let l = try XCTUnwrap(control("leftStick").inputRegion)
        let r = try XCTUnwrap(control("rightStick").inputRegion)
        let left = CGPoint(x: l.midX + 30, y: l.minY + 16)
        let right = CGPoint(x: r.midX - 30, y: r.minY + 16)
        let trigger = try control("r2").frame
        let pad = try control("touchpad").frame
        let r2 = CGPoint(x: trigger.midX, y: trigger.midY)

        surface.beginPointer(key(0), at: r2, timestamp: 1)
        surface.beginPointer(key(1), at: left, timestamp: 1)
        surface.beginPointer(key(2), at: right, timestamp: 1)
        XCTAssertEqual(snapshot.leftStickX, 0)
        XCTAssertEqual(snapshot.rightStickX, 0)
        surface.movePointer(key(1), to: CGPoint(x: left.x + 42, y: left.y), timestamp: 1.016)
        surface.movePointer(key(2), to: CGPoint(x: right.x + 8, y: right.y - 4), timestamp: 1.016)
        XCTAssertEqual(snapshot.leftStickX, 1)
        XCTAssertGreaterThan(snapshot.rightStickX, 0)
        XCTAssertGreaterThan(snapshot.rightStickY, 0)
        XCTAssertEqual(snapshot.pressedButtons, [.r2])

        surface.beginPointer(key(3), at: right, timestamp: 1.017)
        surface.beginPointer(key(4), at: r2, timestamp: 1.017)
        let padCenter = CGPoint(x: pad.midX, y: pad.midY)
        surface.beginPointer(key(5), at: padCenter, timestamp: 1.017)
        surface.beginPointer(key(6), at: padCenter, timestamp: 1.017)
        surface.movePointer(key(5), to: CGPoint(x: pad.midX - 15, y: pad.midY), timestamp: 1.018)
        surface.movePointer(key(6), to: CGPoint(x: pad.midX + 15, y: pad.midY), timestamp: 1.018)
        surface.beginPointer(key(7), at: CGPoint(x: surface.bounds.midX, y: right.y), timestamp: 1.017)
        surface.movePointer(key(0), to: right, timestamp: 1.018)
        surface.endPointer(key(0), timestamp: 1.019)
        XCTAssertEqual(snapshot.pressedButtons, [.r2])
        XCTAssertEqual(snapshot.touches.count, 1)
        try await Task.sleep(for: .milliseconds(80))
        XCTAssertEqual(snapshot.rightStickX, 0)
        XCTAssertEqual(snapshot.rightStickY, 0)
        XCTAssertEqual(snapshot.leftStickX, 1)
        XCTAssertEqual(snapshot.pressedButtons, [.r2])
        XCTAssertEqual(snapshot.touches.count, 1)

        surface.endPointer(key(2), timestamp: 1.1)
        surface.movePointer(key(3), to: CGPoint(x: right.x - 20, y: right.y), timestamp: 1.12)
        surface.movePointer(key(7), to: right, timestamp: 1.12)
        XCTAssertEqual(snapshot.rightStickX, 0)
        surface.style = .dualSense
        surface.setNeedsLayout()
        surface.layoutIfNeeded()
        XCTAssertEqual(snapshot, .init())
    }

    func testFusionTouchpadPointRecognizesDoubleTapAndDrag() throws {
        let surface = PSVirtualGamepadSurfaceView()
        surface.frame = CGRect(x: 0, y: 0, width: 852, height: 393)
        surface.mode = .fullGamepad
        surface.style = .fusion
        surface.hapticsEnabled = false
        surface.tapToClick = false
        surface.setNeedsLayout()
        surface.layoutIfNeeded()
        var snapshot = PSControllerInputSnapshot()
        surface.onInput = { snapshot = $0 }
        let finger = NSObject(), key = ObjectIdentifier(finger)
        let pad = try XCTUnwrap(surface.controls.first { $0.kind == .touchpadPoint })
        let center = CGPoint(x: pad.frame.midX, y: pad.frame.midY)

        func tap(at time: TimeInterval) {
            surface.beginPointer(key, at: center, timestamp: time)
            surface.endPointer(key, timestamp: time + 0.06)
        }

        tap(at: 1)
        XCTAssertEqual(snapshot, .init())
        tap(at: 1.2)
        XCTAssertEqual(snapshot.pressedButtons, [.touchpadClick])
        XCTAssertTrue(snapshot.touches.isEmpty)
        surface.cancelAll()
        XCTAssertEqual(snapshot, .init())

        tap(at: 2)
        tap(at: 2.5)
        XCTAssertEqual(snapshot, .init())
        surface.beginPointer(key, at: center, timestamp: 2.65)
        surface.movePointer(key, to: CGPoint(x: center.x + 3, y: center.y), timestamp: 2.66)
        XCTAssertTrue(snapshot.touches.isEmpty)
        surface.movePointer(key, to: CGPoint(x: center.x + 12, y: center.y), timestamp: 2.67)
        let start = try XCTUnwrap(snapshot.touches.first)
        XCTAssertEqual(start.x, 0.5)
        XCTAssertEqual(start.y, 0.5)
        surface.movePointer(key, to: CGPoint(x: center.x + 50, y: center.y - 26), timestamp: 2.68)
        let moved = try XCTUnwrap(snapshot.touches.first)
        XCTAssertEqual(moved.id, start.id)
        XCTAssertGreaterThan(moved.x, start.x)
        XCTAssertLessThan(moved.y, start.y)
        XCTAssertTrue(snapshot.pressedButtons.isEmpty)
        surface.endPointer(key, timestamp: 2.7)
        XCTAssertEqual(snapshot, .init())

        tap(at: 3)
        surface.cancelAll()
        tap(at: 3.2)
        XCTAssertEqual(snapshot, .init())
    }

    func testAutomaticConnectionUsesSavedAddressAndKeepsExplicitPSN() {
        var host = PSConsoleHost.candidate(name: "PS5", address: "10.0.0.116", model: .ps5)
        host.psnDUID = String(repeating: "ab", count: 32)
        host.lastSeenAt = .distantPast
        XCTAssertFalse(PSStreamConnectionRoute.automatic.usesPSN(for: host))
        XCTAssertTrue(PSStreamConnectionRoute.psn.usesPSN(for: host))
        XCTAssertFalse(PSStreamConnectionRoute.direct.usesPSN(for: host))
        host.ipAddress = ""
        host.directAddresses = ["  ", " ps5.example.test\n"]
        XCTAssertEqual(host.preferredDirectAddress, "ps5.example.test")
        XCTAssertFalse(PSStreamConnectionRoute.automatic.usesPSN(for: host))
        host.directAddresses = []
        XCTAssertTrue(PSStreamConnectionRoute.automatic.usesPSN(for: host))
    }

    func testNativePSNConfigurationUsesPrimaryPS4AndRequiresMatchingAccount() throws {
        let vault = PSRCSecureVault(service: "PSRC.Tests.\(UUID().uuidString)")
        let reference = "native-remote-test", key = "pairing.\(reference)"
        defer { try? vault.delete(key) }
        let artifact = PSRCNativeRustBridge.PairingArtifact(rpRegistKey: "0123456789abcdef", rpKey: String(repeating: "11", count: 16), serverMac: "001122334455", rpKeyType: 0)
        try vault.write(try JSONEncoder().encode(artifact), key: key)
        let bridge = PSRCNativeRustBridge(vault: vault)
        var host = PSConsoleHost.candidate(name: "PS4", address: "192.168.1.10", model: .ps4)
        host.isRegistered = true; host.credentialReference = reference; host.pairingAccountID = "AQAAAAAAAAA="
        let authorization = PSRemotePairingAuthorization(accountID: "AQAAAAAAAAA=", accessToken: "fixture")
        func configuration(_ remote: PSRemotePairingAuthorization?) throws -> PSNativeSessionConfiguration {
            try bridge.nativeSessionConfiguration(host: host, video: .defaults(for: .ps5), audio: .init(), remote: remote)
        }
        XCTAssertTrue(host.hasPSNRoute)
        let ps4 = try configuration(authorization)
        XCTAssertEqual(ps4.profile, "ps4V10")
        XCTAssertEqual(ps4.video.codec, "h264")
        XCTAssertNil(try XCTUnwrap(ps4.remote).device)
        XCTAssertEqual(ps4.remote?.accountId, host.pairingAccountID)
        XCTAssertThrowsError(try configuration(.init(accountID: "AgAAAAAAAAA=", accessToken: "other-account")))
        host.psnRemotePlayEnabled = false
        XCTAssertThrowsError(try configuration(authorization))
        host.psnRemotePlayEnabled = nil
        for tier: PSFirmwareTier in [.ps4_7, .ps4Below7] {
            host.firmwareTier = tier
            XCTAssertFalse(host.hasPSNRoute)
            XCTAssertThrowsError(try configuration(authorization))
            XCTAssertNil(try configuration(nil).remote)
        }
        host.model = .ps5; host.firmwareTier = .ps5; host.psnAccountID = authorization.accountID
        XCTAssertThrowsError(try configuration(authorization))
        host.psnDUID = String(repeating: "ab", count: 32)
        XCTAssertEqual(try configuration(authorization).remote?.device, host.psnDUID)
        host.psnDUID = "invalid"
        XCTAssertThrowsError(try configuration(authorization))
    }

    func testRemoteCredentialCommitPreservesKeysForAnotherConsole() async throws {
        let vault = PSRCSecureVault(service: "PSRC.Tests.\(UUID().uuidString)")
        let reference = "native-commit-test", key = "pairing.\(reference)"
        defer { try? vault.delete(key) }
        let original = PSRCNativeRustBridge.PairingArtifact(rpRegistKey: "original-registration", rpKey: String(repeating: "11", count: 16), serverMac: "00:11:22:33:44:AA", rpKeyType: 0)
        let saved = try JSONEncoder().encode(original)
        try vault.write(saved, key: key)
        let bridge = PSRCNativeRustBridge(vault: vault)
        var host = PSConsoleHost.candidate(name: "PS4", address: "192.168.1.10", model: .ps4)
        host.credentialReference = reference
        func packet(mac: String, hostID: String? = nil) throws -> PSNativeMediaPacket {
            let data = try JSONSerialization.data(withJSONObject: ["hostID": hostID ?? host.id, "record": ["rpRegistKey": "new-registration", "rpKey": String(repeating: "22", count: 16), "serverMac": mac, "rpKeyType": 0, "completedAt": "2026-12-05T00:00:00Z"]])
            // 包装器复制元数据；此测试只消费元数据，二进制租约为空。
            return try String(decoding: data, as: UTF8.self).withCString { metadata in
                var raw = PSRCMediaPacket(); raw.kind = 6; raw.generation = 1; raw.metadata = metadata
                return try PSNativeMediaPacket(raw)
            }
        }
        for mac in ["0011223344bb", "invalid"] {
            do { try await bridge.commitSessionCredential(packet(mac: mac), host: host); XCTFail("异主机凭据提交成功") }
            catch { XCTAssertEqual(error as? PSRCBridgeError, .operationFailed("remote_console_mismatch")) }
            XCTAssertEqual(try vault.read(key), saved)
        }
        do { try await bridge.commitSessionCredential(packet(mac: "0011223344aa", hostID: "another-host"), host: host); XCTFail("异主机标识提交成功") }
        catch { XCTAssertEqual(error as? PSRCBridgeError, .operationFailed("remote_identity")) }
        XCTAssertEqual(try vault.read(key), saved)
        try await bridge.commitSessionCredential(packet(mac: "00-11-22-33-44-aa"), host: host)
        let committed = try JSONDecoder().decode(PSRCNativeRustBridge.PairingArtifact.self, from: XCTUnwrap(vault.read(key)))
        XCTAssertEqual(committed.rpKey, String(repeating: "22", count: 16))
        XCTAssertEqual(committed.rpRegistKey, "new-registration")
    }

    func testTerminalMediaFailureRejectsLateEventsAndSupportsFreshRetry() async {
        let store = PSRCStreamStore(bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0))
        store.activeHost = .candidate(name: "PS5", address: "127.0.0.1", model: .ps5)
        await store.consume(.generation(2))
        await store.consume(.mediaFailed(generation: 1, message: "旧代次"))
        XCTAssertEqual(store.state, .connecting(hostName: "PS5"))
        await store.consume(.mediaFailed(generation: 2, message: "硬件解码器不可用"))
        let failed = PSStreamLifecycleState.interrupted(reason: psLocalizedString("stream.error.media_failed"))
        XCTAssertEqual(store.state, failed)
        await store.consume(.status(nativeStreamingStatus(), .init(), .init()))
        await store.consume(.firstVideo(2))
        await store.consume(.generation(3))
        await store.consume(.ended)
        XCTAssertEqual(store.state, failed)
        await store.retrySession()
        XCTAssertTrue(store.isStreaming)
        await store.disconnect(putToSleep: false)
    }

    func testFirstPlaybackDeadlineRestartsAfterPausePINAndGeneration() async {
        var time = ContinuousClock().now
        let store = PSRCStreamStore(now: { time })
        store.activeHost = .candidate(name: "PS5", address: "127.0.0.1", model: .ps5)
        await store.consume(.status(nativeStreamingStatus(), .init(), .init()))
        time += .seconds(9)
        await store.consume(.status(nativeStreamingStatus(paused: true), .init(), .init()))
        time += .seconds(30)
        await store.consume(.status(nativeStreamingStatus(pin: false), .init(), .init()))
        time += .seconds(30)
        await store.consume(.generation(2))
        await store.consume(.status(nativeStreamingStatus(), .init(), .init()))
        time += .seconds(9)
        await store.consume(.status(nativeStreamingStatus(), .init(), .init()))
        XCTAssertEqual(store.state, .connecting(hostName: "PS5"))
        time += .seconds(1)
        await store.consume(.status(nativeStreamingStatus(), .init(), .init()))
        XCTAssertEqual(store.state, .interrupted(reason: psLocalizedString("stream.error.media_timeout")))
        await store.consume(.firstVideo(2))
        XCTAssertFalse(store.isStreaming)
        await store.disconnect(putToSleep: false)
    }

    // MARK: - 注册状态机与结构化拒绝恢复测试

    func testRegistrationStateMachineSuccessAndRecovery() async {
        let bridge = LocalPreviewPSRCBridge(simulatedLatencyMs: 0)
        let store = previewHostStore(bridge)

        store.beginRegistration()
        store.registrationDraft.hostAddress = "192.168.1.120"
        store.registrationDraft.nickname = "Media Room PS5"
        store.registrationDraft.firmwareTier = .ps5
        store.registrationDraft.psnAccountIDBase64 = "AQAAAAAAAAA="

        await store.prepareRegistration()
        XCTAssertEqual(store.registrationPhase, .awaitingPin)
        XCTAssertNil(store.registrationRejection)

        // 触发可重试 PIN 拒绝
        store.registrationDraft.pairingPin8Digits = "00000000"
        await store.submitRegistration()
        XCTAssertEqual(store.registrationPhase, .failed)
        XCTAssertEqual(store.registrationRejection?.recovery, .retryFinalize)

        // 修正 8 位 PIN 后执行 retryFinalizeRegistration 完成注册
        store.registrationDraft.pairingPin8Digits = "12345678"
        await store.retryFinalizeRegistration()
        XCTAssertEqual(store.registrationPhase, .completed)
        XCTAssertNil(store.registrationRejection)
        XCTAssertTrue(store.hosts.contains { $0.ipAddress == "192.168.1.120" && $0.isRegistered })

        // 验证握手过期需重启恢复路径
        store.beginRegistration()
        store.registrationDraft.hostAddress = "192.168.1.121"
        store.registrationDraft.psnAccountIDBase64 = "AQAAAAAAAAA="
        await store.prepareRegistration()
        store.registrationDraft.pairingPin8Digits = "99999999"
        await store.submitRegistration()
        XCTAssertEqual(store.registrationPhase, .failed)
        XCTAssertEqual(store.registrationRejection?.recovery, .restartRegistration)

        store.restartRegistration()
        XCTAssertEqual(store.registrationPhase, .idle)
        XCTAssertEqual(store.registrationDraft.pairingPin8Digits, "")
        XCTAssertNil(store.registrationRejection)
    }

    // MARK: - 手动添加、隐藏与恢复主机测试

    func testManualHostAddHideUnhideAndDelete() throws {
        let store = previewHostStore(LocalPreviewPSRCBridge(simulatedLatencyMs: 0))

        let added = try store.addManualHost(
            nickname: "Studio PS5",
            ipAddress: "10.0.0.42",
            model: .ps5
        )
        XCTAssertEqual(store.visibleHosts.count, 1)
        XCTAssertEqual(store.selectedHost?.id, added.id)
        XCTAssertFalse(added.isRegistered)
        XCTAssertEqual(added.powerState, .unknown)

        store.hideHost(id: added.id)
        XCTAssertTrue(store.visibleHosts.isEmpty)
        XCTAssertEqual(store.hiddenHosts.count, 1)

        store.unhideHost(id: added.id)
        XCTAssertEqual(store.visibleHosts.count, 1)
        XCTAssertTrue(store.hiddenHosts.isEmpty)

        store.deleteHost(id: added.id)
        XCTAssertTrue(store.hosts.isEmpty)
    }

    func testDiscoveryKeepsCandidatesSeparateAndManualAddressRequiresRealAssociation() async throws {
        let store = previewHostStore(LocalPreviewPSRCBridge(simulatedLatencyMs: 0))
        await store.refreshLANDiscovery()
        XCTAssertTrue(store.hosts.isEmpty)
        XCTAssertEqual(store.candidates.count, 3)
        let selected = try store.saveCandidate(store.candidates[0])
        XCTAssertFalse(selected.isRegistered)
        XCTAssertEqual(store.hosts.count, 1)
        XCTAssertEqual(store.candidates.count, 2)
        XCTAssertThrowsError(try store.addManualHost(nickname: "Direct", ipAddress: "example.com", model: .ps5, existingHostID: selected.id))
        store.beginRegistration(for: selected)
        store.registrationDraft.psnAccountIDBase64 = "AQAAAAAAAAA="
        store.registrationDraft.pairingPin8Digits = "12345678"
        await store.prepareRegistration()
        await store.submitRegistration()
        XCTAssertEqual(store.registrationPhase, .completed)
        let associated = try store.addManualHost(nickname: "Direct", ipAddress: "console.example.com", model: .ps5, existingHostID: selected.id)
        XCTAssertEqual(associated.id, selected.id)
        XCTAssertTrue(associated.isRegistered)
        XCTAssertEqual(associated.directAddresses, ["console.example.com"])
        XCTAssertEqual(store.hosts.count, 1)
        store.clearPSNToken()
        XCTAssertTrue(store.selectedHost!.isRegistered)
        XCTAssertEqual(store.selectedHost!.primaryActionKind, .connect)
    }

    func testNativeAddressValidationAndStreamingGate() async throws {
        let store = PSRCHostStore()
        let address = try await store.validateAddress("Console.Example.com")
        XCTAssertEqual(address, "console.example.com")
        do { _ = try await store.validateAddress("https://example.com/path"); XCTFail("Expected invalid address") } catch {}
        let stream = PSRCStreamStore()
        await stream.startSession(for: .candidate(name: "PS5", address: "192.168.1.8", model: .ps5), videoConfig: .defaults(for: .ps5), audioConfig: PSAudioNetworkSettings(), preferredTouchMode: .hidden)
        XCTAssertFalse(stream.isPresentingSession)
        XCTAssertFalse(stream.isStreaming)
    }

    func testNativeStreamWaitsForMediaAndUsesConsolePINAndGenerationFacts() async {
        let store = PSRCStreamStore()
        let host = PSConsoleHost.candidate(name: "PS5", address: "127.0.0.1", model: .ps5)
        store.activeHost = host
        func status(pin: Bool? = nil, paused: Bool = false) -> PSNativeSessionStatus {
            .init(snapshot: .init(phase: "streaming", controlReady: true, message: nil, recovery: .init(interrupted: false, resumeAttempt: 0, resumeAttemptLimit: 3, interruptionReason: nil)), loginPinRequested: pin, paused: paused, displayProhibited: false, route: "direct", rttMs: nil, bitrateKbps: 0, receivedPackets: 0, lostPackets: 0, recoveredUnits: 0, lostFrames: 0, queueDropped: 0, protocolDropped: 0)
        }
        await store.consume(.status(status(), .init(), .init()))
        XCTAssertEqual(store.state, .connecting(hostName: "PS5"))
        XCTAssertEqual(store.telemetry.fps, 0)
        await store.consume(.status(status(pin: false), .init(), .init()))
        XCTAssertEqual(store.state, .loginPinRequired(hostName: "PS5"))
        XCTAssertNil(store.loginPinErrorKey)
        await store.consume(.status(status(pin: true), .init(), .init()))
        XCTAssertEqual(store.loginPinErrorKey, "stream.pin.invalid")
        await store.consume(.firstVideo(1))
        XCTAssertEqual(store.state, .loginPinRequired(hostName: "PS5"))
        await store.consume(.status(status(), .init(), .init()))
        XCTAssertTrue(store.isStreaming)
        await store.consume(.generation(2))
        await store.consume(.firstVideo(1))
        XCTAssertEqual(store.state, .connecting(hostName: "PS5"))
        await store.consume(.status(status(), .init(), .init()))
        await store.consume(.firstVideo(2))
        XCTAssertTrue(store.isStreaming)
        await store.consume(.status(status(paused: true), .init(), .init()))
        XCTAssertFalse(store.isStreaming)
    }

    func testPSNAutomaticIdentityPersistenceDuplicateCallbackAndDeviceFailure() async throws {
        let vault = PSRCSecureVault(service: "PSRC.Tests.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account") }
        let port = TestPSNAuthorization()
        let account = PSNAccountStore(port: port, vault: vault)
        XCTAssertEqual(account.profile.status, .signedOut)
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)
        let callback = try XCTUnwrap(URL(string: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture&state=\(request.state)"))
        account.receiveCallback(callback, request: request)
        account.receiveCallback(callback, request: request)
        await account.waitForCurrentTask()
        XCTAssertEqual(account.profile.accountIDBase64, "AQAAAAAAAAA=")
        XCTAssertEqual(account.profile.onlineID, "Test_Player")
        XCTAssertNil(account.browserRequest)
        let exchangeCount = await port.exchanges
        XCTAssertEqual(exchangeCount, 1)
        do { _ = try await account.fetchDevices(); XCTFail("Expected query failure") } catch {}
        XCTAssertTrue(account.hasIdentity)
        XCTAssertFalse(account.profile.outOfHomeReady)
        let restored = PSNAccountStore(port: port, vault: vault)
        XCTAssertEqual(restored.profile.accountIDBase64, account.profile.accountIDBase64)
        account.signOut()
        XCTAssertEqual(account.profile.status, .signedOut)
        XCTAssertNil(try vault.read("psn.account"))
    }

    func testPSNDeviceAuthorizationRefreshesOnceAndPreservesServiceRejection() async throws {
        let cases: [[PSRCBridgeError]] = [[.psnAuthenticationRequired], [.psnAuthenticationRequired, .psnAuthenticationRequired], [.operationFailed("http_403")]]
        for errors in cases {
            let vault = PSRCSecureVault(service: "PSRC.AuthRecovery.\(UUID().uuidString)")
            defer { try? vault.delete("psn.account") }
            let port = TestPSNAuthorization(deviceFailure: false, deviceErrors: errors)
            let account = PSNAccountStore(port: port, vault: vault)
            try await signIn(account)
            do {
                let devices = try await account.fetchDevices()
                XCTAssertEqual(errors, [.psnAuthenticationRequired])
                XCTAssertEqual(devices.count, 1)
            } catch {
                XCTAssertEqual(error as? PSRCBridgeError, errors.last)
            }
            let refreshes = await port.refreshes, requests = await port.deviceRequests
            XCTAssertEqual(refreshes, errors.first == .psnAuthenticationRequired ? 1 : 0)
            XCTAssertEqual(requests, errors.first == .psnAuthenticationRequired ? 2 : 1)
            XCTAssertTrue(account.hasIdentity)
            XCTAssertNil(account.browserRequest)
            XCTAssertEqual(account.profile.status, errors.count == 2 ? .expired : .valid)
            XCTAssertEqual(account.errorKey, errors.count == 2 ? "account.error.authorization" : nil)
            let restored = PSNAccountStore(port: port, vault: vault)
            XCTAssertEqual(restored.profile.status, account.profile.status)
        }
    }

    func testPSNIdentityFailurePreservesSecureTokensAndCanResume() async throws {
        let vault = PSRCSecureVault(service: "PSRC.Tests.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account") }
        let account = PSNAccountStore(port: TestPSNAuthorization(identityFailures: 1), vault: vault)
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)
        account.receiveCallback(URL(string: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture")!, request: request)
        await account.waitForCurrentTask()
        XCTAssertTrue(account.hasPendingIdentity)
        XCTAssertFalse(account.hasIdentity)
        XCTAssertNotNil(try vault.read("psn.account"))
        await account.refreshIdentityAndToken()
        XCTAssertTrue(account.hasIdentity)
        XCTAssertNil(account.browserRequest)
    }

    func testPSNCancellationDiscardsLateCallback() async throws {
        let vault = PSRCSecureVault(service: "PSRC.Tests.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account") }
        let account = PSNAccountStore(port: TestPSNAuthorization(), vault: vault)
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)
        account.cancelAuthorization()
        account.receiveCallback(URL(string: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture")!, request: request)
        XCTAssertEqual(account.phase, .signedOut)
        XCTAssertFalse(account.hasIdentity)
    }

    func testPSNManualSafariCallbackValidationAndExchange() async throws {
        let vault = PSRCSecureVault(service: "PSRC.ManualCallback.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account") }
        let port = TestPSNAuthorization()
        let account = PSNAccountStore(port: port, vault: vault)
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)

        XCTAssertFalse(account.submitManualCallback("   ", request: request))
        XCTAssertEqual(account.manualCallbackErrorKey, "account.safari.error.invalid_callback")
        XCTAssertEqual(account.phase, .browsing)

        XCTAssertFalse(account.submitManualCallback("https://evil.example/remoteplay/redirect?code=fixture&state=\(request.state)", request: request))
        XCTAssertEqual(account.manualCallbackErrorKey, "account.safari.error.invalid_callback")

        XCTAssertFalse(account.submitManualCallback("https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture&state=other-state", request: request))
        XCTAssertEqual(account.manualCallbackErrorKey, "account.safari.error.state_mismatch")

        XCTAssertFalse(account.submitManualCallback("https://remoteplay.dl.playstation.net/remoteplay/redirect?error=access_denied&state=\(request.state)", request: request))
        XCTAssertEqual(account.manualCallbackErrorKey, "account.error.authorization")

        XCTAssertTrue(account.submitManualCallback("  https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture&state=\(request.state)\n", request: request))
        XCTAssertNil(account.manualCallbackErrorKey)
        await account.waitForCurrentTask()
        XCTAssertTrue(account.hasIdentity)
        XCTAssertNil(account.browserRequest)
        let exchanges = await port.exchanges
        XCTAssertEqual(exchanges, 1)
    }

    func testRemoteDiscoveryPairingRetryAndSecurePersistence() async throws {
        let vault = PSRCSecureVault(service: "PSRC.RemoteTests.\(UUID().uuidString)")
        let suite = "PSRC.RemoteTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite); try? vault.delete("psn.account"); try? vault.delete("pairing.remote-test") }
        let port = TestPSNAuthorization(deviceFailure: false)
        let account = PSNAccountStore(port: port, vault: vault)
        try await signIn(account)
        let bridge = TestRemotePairingBridge(vault: vault, rejectsAuthorizationOnce: true)
        let store = PSRCHostStore(bridge: bridge, accountStore: account, defaults: defaults, vault: vault)
        await store.refreshAllSources()
        XCTAssertEqual(store.lanDiscoveryCandidates.count, 3)
        let target = try XCTUnwrap(store.psnDiscoveryCandidates.first)
        let progress = PSAddHostProgress()
        progress.select(target, in: store)
        XCTAssertEqual(progress.pairingMethod, .remote)
        XCTAssertNil(store.remotePairingBlocker(for: target))
        var mismatch = target; mismatch.psnAccountID = "AgAAAAAAAAA="
        XCTAssertEqual(store.remotePairingBlocker(for: mismatch), "host.remote.account_mismatch")
        var disabled = target; disabled.psnRemotePlayEnabled = false
        XCTAssertEqual(store.remotePairingBlocker(for: disabled), "host.remote.enable_remote_play")
        await store.pairRemote(target)
        XCTAssertEqual(store.registrationPhase, .completed)
        let calls = await bridge.calls, refreshes = await port.refreshes
        XCTAssertEqual(calls, 2)
        XCTAssertEqual(refreshes, 1)
        XCTAssertTrue(try XCTUnwrap(store.selectedHost).isRegistered)
        XCTAssertEqual(store.psnDiscoveryCandidates.count, 0)
        XCTAssertNotNil(try vault.read("pairing.remote-test"))
        let restored = PSRCHostStore(bridge: bridge, accountStore: account, defaults: defaults, vault: vault)
        XCTAssertTrue(try XCTUnwrap(restored.hosts.first).isRegistered)
        XCTAssertEqual(restored.hosts.first?.psnDUID, target.psnDUID)
        progress.chooseAgain()
        XCTAssertEqual(progress.step, 1)
        XCTAssertNil(progress.target)
        progress.select(store.lanDiscoveryCandidates[0], in: store)
        XCTAssertEqual(progress.pairingMethod, .code)
    }

    func testRemotePairingServiceRejectionKeepsDiagnosticAndValidAccount() async throws {
        let vault = PSRCSecureVault(service: "PSRC.RemoteRejection.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account"); try? vault.delete("pairing.remote-test") }
        let port = TestPSNAuthorization(deviceFailure: false)
        let account = PSNAccountStore(port: port, vault: vault)
        try await signIn(account)
        let diagnostic = try JSONDecoder().decode(PSPsnRequestFailure.self, from: Data(#"{"operation":"create_session","status":403,"serviceCode":"2182118","responseKind":"json"}"#.utf8))
        let bridge = TestRemotePairingBridge(vault: vault, failure: .psnServiceRejected(diagnostic))
        let store = PSRCHostStore(bridge: bridge, accountStore: account, vault: vault)
        await store.refreshPSNRemoteHosts()
        let target = try XCTUnwrap(store.psnDiscoveryCandidates.first)
        await store.pairRemote(target)
        XCTAssertEqual(store.registrationPhase, .failed)
        XCTAssertEqual(store.registrationRejection?.code, "remote_service_403")
        XCTAssertEqual(store.registrationRejection?.detailKey, "host.error.remote_service")
        XCTAssertEqual(account.profile.status, .valid)
        let refreshes = await port.refreshes
        XCTAssertEqual(refreshes, 0)
        XCTAssertTrue(store.pairingLogs.contains { $0.message.contains(diagnostic.logSummary) })
        XCTAssertNil(try vault.read("pairing.remote-test"))
    }

    func testRemotePairingCancellationDiscardsLateCredential() async throws {
        let vault = PSRCSecureVault(service: "PSRC.RemoteCancel.\(UUID().uuidString)")
        defer { try? vault.delete("psn.account"); try? vault.delete("pairing.remote-test") }
        let account = PSNAccountStore(port: TestPSNAuthorization(deviceFailure: false), vault: vault)
        try await signIn(account)
        let bridge = TestRemotePairingBridge(vault: vault, holdsResult: true)
        let store = PSRCHostStore(bridge: bridge, accountStore: account, vault: vault)
        await store.refreshPSNRemoteHosts()
        let target = try XCTUnwrap(store.psnDiscoveryCandidates.first)
        store.beginRegistration(for: target)
        let pairing = Task { await store.pairRemote(target) }
        await bridge.waitUntilStarted()
        XCTAssertTrue(store.isRemotePairing)
        XCTAssertEqual(store.remotePairingStage, .opening)
        store.cancelRegistration()
        await bridge.release()
        await pairing.value
        XCTAssertEqual(store.registrationPhase, .idle)
        XCTAssertFalse(store.isRemotePairing)
        XCTAssertTrue(store.hosts.isEmpty)
        XCTAssertNil(try vault.read("pairing.remote-test"))
    }

    func testDiscoveryDisabledAndPendingDirectAddressSave() async throws {
        let store = previewHostStore(LocalPreviewPSRCBridge(simulatedLatencyMs: 0))
        await store.refreshLANDiscovery()
        store.isLANDiscoveryEnabled = false
        await store.refreshLANDiscovery()
        XCTAssertTrue(store.lanDiscoveryCandidates.isEmpty)
        var pending = PSConsoleHost.candidate(name: "Pending PS5", address: "", model: .ps5)
        _ = try store.saveCandidate(pending)
        pending.ipAddress = "console.example.com"
        let updated = try store.saveCandidate(pending)
        XCTAssertEqual(updated.ipAddress, "console.example.com")
        XCTAssertEqual(store.hosts.count, 1)
        XCTAssertFalse(updated.isRegistered)
    }

    private func signIn(_ account: PSNAccountStore) async throws {
        account.startAuthorization()
        await account.waitForCurrentTask()
        let request = try XCTUnwrap(account.browserRequest)
        account.receiveCallback(URL(string: "https://remoteplay.dl.playstation.net/remoteplay/redirect?code=fixture")!, request: request)
        await account.waitForCurrentTask()
        XCTAssertTrue(account.hasIdentity)
    }

    // MARK: - 设置跨分组搜索目录与配置 JSON 导入导出

    func testVideoDebandProfilesRoundTripAndLegacyDefaults() throws {
        let suite = "PSRC.DebandSettings.\(UUID())", defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = PSRCSettingsStore(defaults: defaults)
        let cases: [(PSStreamTargetProfile, PSVideoDebandMode)] = [(.ps5, .light), (.ps4, .standard), (.local, .off)]
        for (target, mode) in cases {
            var video = store.videoConfig(for: target)
            XCTAssertEqual(video.deband, .off)
            video.deband = mode; video.sharpening = 0.45
            store.updateVideoConfig(video, for: target)
        }
        let saved = PSRCSettingsStore(defaults: defaults)
        for (target, mode) in cases { XCTAssertEqual(saved.videoConfig(for: target).deband, mode) }
        let exported = store.exportSettingsJSON()
        try saved.importSettingsJSON(exported)
        for (target, mode) in cases { XCTAssertEqual(saved.videoConfig(for: target), store.videoConfig(for: target)); XCTAssertEqual(saved.videoConfig(for: target).deband, mode) }

        var legacy = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(exported.utf8)) as? [String: Any])
        var profiles = try XCTUnwrap(legacy["profiles"] as? [[String: Any]])
        for index in profiles.indices {
            for key in ["ps5Video", "ps4Video", "localVideo"] {
                var video = try XCTUnwrap(profiles[index][key] as? [String: Any])
                video.removeValue(forKey: "deband"); profiles[index][key] = video
            }
        }
        legacy["profiles"] = profiles
        try saved.importSettingsJSON(String(decoding: JSONSerialization.data(withJSONObject: legacy), as: UTF8.self))
        for (target, _) in cases {
            var expected = store.videoConfig(for: target); expected.deband = .off
            XCTAssertEqual(saved.videoConfig(for: target), expected)
        }
        for query in ["去色带", "deband"] {
            XCTAssertTrue(SettingsSearchCatalog.search(query).contains { $0.id == "video-deband" && $0.route == .video })
        }
    }

    func testAudioSoftwareSettingsRoundTripAndGainValidation() throws {
        var audio = PSAudioNetworkSettings()
        audio.avMode = .audioOnly; audio.audioBufferMs = 40
        audio.voiceProcessingEnabled = false; audio.microphoneGain = 1.5
        let data = try JSONEncoder().encode(audio)
        XCTAssertEqual(try JSONDecoder().decode(PSAudioNetworkSettings.self, from: data), audio)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertEqual(json["microphoneGain"] as? Double, 1.5)
        XCTAssertEqual(Set(json.keys), ["avMode", "audioBufferMs", "startMicUnmuted", "voiceProcessingEnabled", "microphoneGain", "packetLossWarningPercent", "maxReportedPacketLossPercent", "requestIDROnFECFailure", "showStatsOverlayByDefault"])
        let suite = "PSRCStoreTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let store = PSRCSettingsStore(defaults: defaults)
        audio.microphoneGain = 3; store.updateAudioNetwork(audio)
        XCTAssertEqual(store.activeProfile.audioNetwork.microphoneGain, 2)
        audio.microphoneGain = .nan; store.updateAudioNetwork(audio)
        XCTAssertEqual(store.activeProfile.audioNetwork.microphoneGain, 1)
    }

    func testSettingsSearchCatalogAndProfiles() throws {
        let suiteName = "PSRCStoreTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let hdrMatches = SettingsSearchCatalog.search("HDR")
        XCTAssertTrue(hdrMatches.contains { $0.route == .video })

        let streamerMatches = SettingsSearchCatalog.search("主播")
        XCTAssertTrue(streamerMatches.contains { $0.route == .general })

        let fecMatches = SettingsSearchCatalog.search("FEC")
        XCTAssertTrue(fecMatches.contains { $0.route == .audioNetwork })

        let settingsStore = PSRCSettingsStore(defaults: defaults)
        let created = settingsStore.createProfile(named: "5G Travel")
        XCTAssertEqual(settingsStore.profiles.count, 2)
        XCTAssertEqual(settingsStore.activeProfileID, created.id)

        // 色域与 HDR 显示策略独立保存，语音处理与丢包提醒采用明确的能力参数。
        var video = settingsStore.videoConfig(for: .ps5)
        video.displayP3Enabled = false
        video.hdrToneMapping = .sdr
        settingsStore.updateVideoConfig(video, for: .ps5)
        var audio = settingsStore.activeProfile.audioNetwork
        audio.voiceProcessingEnabled = false
        audio.packetLossWarningPercent = 45
        settingsStore.updateAudioNetwork(audio)

        let exported = settingsStore.exportSettingsJSON()
        XCTAssertTrue(exported.contains("5G Travel"))

        settingsStore.deleteProfile(id: created.id)
        XCTAssertEqual(settingsStore.profiles.count, 1)

        try settingsStore.importSettingsJSON(exported)
        XCTAssertEqual(settingsStore.profiles.count, 2)
        XCTAssertEqual(settingsStore.videoConfig(for: .ps5).codec, .h265HDR)
        XCTAssertFalse(settingsStore.videoConfig(for: .ps5).displayP3Enabled)
        XCTAssertEqual(settingsStore.videoConfig(for: .ps5).hdrToneMapping, .sdr)
        XCTAssertFalse(settingsStore.activeProfile.audioNetwork.voiceProcessingEnabled)
        XCTAssertEqual(settingsStore.activeProfile.audioNetwork.packetLossWarningPercent, 45)
    }

    // MARK: - 主播模式脱敏辅助测试

    func testStreamerModeMasking() {
        XCTAssertEqual(PSRCHostStore.maskSensitive("192.168.1.48", enabled: false), "192.168.1.48")
        XCTAssertEqual(PSRCHostStore.maskSensitive("192.168.1.48", enabled: true), "192.168.•••.•••")
        XCTAssertEqual(
            PSRCHostStore.maskSensitive("UFM1QWNjb3VudElEQjY0PT0=", enabled: true),
            "UFM1••••••••"
        )
    }

    // MARK: - 串流生命周期、登录 PIN 与触屏模式切换测试

    func testStreamLifecyclePinVerificationAndTouchModes() async {
        let bridge = LocalPreviewPSRCBridge(simulatedLatencyMs: 0)
        let streamStore = PSRCStreamStore(bridge: bridge)
        let host = PSConsoleHost(
            id: "host-pin-test",
            nickname: "Study PS5",
            model: .ps5,
            firmwareTier: .ps5,
            ipAddress: "192.168.1.62",
            hostIdentifier: "PS-PIN-TEST",
            powerState: .standby,
            isRegistered: true,
            isHidden: false,
            autoConnect: false,
            discoverySource: .lanDDP,
            confidence: .high,
            protocolVersion: "DDP v0300",
            runningAppName: nil,
            runningAppTitleID: nil,
            loginPin: "0421",
            lastSeenAt: Date()
        )

        await streamStore.startSession(
            for: host,
            videoConfig: .defaults(for: .ps5),
            audioConfig: PSAudioNetworkSettings(),
            preferredTouchMode: .fullGamepad
        )
        XCTAssertTrue(streamStore.isPresentingSession)
        XCTAssertEqual(streamStore.state, .loginPinRequired(hostName: "Study PS5"))

        let rejected = await streamStore.submitLoginPin("9999")
        XCTAssertFalse(rejected)
        XCTAssertEqual(streamStore.loginPinErrorKey, "stream.pin.invalid")

        let accepted = await streamStore.submitLoginPin("0421")
        XCTAssertTrue(accepted)
        XCTAssertTrue(streamStore.isStreaming)

        XCTAssertEqual(streamStore.touchOverlayMode, .fullGamepad)
        streamStore.cycleTouchOverlayMode()
        XCTAssertEqual(streamStore.touchOverlayMode, .touchpadOnly)
        streamStore.cycleTouchOverlayMode()
        XCTAssertEqual(streamStore.touchOverlayMode, .hidden)

        await streamStore.requestDisconnect(policy: .askEveryTime)
        XCTAssertTrue(streamStore.showsDisconnectConfirmation)

        await streamStore.disconnect(putToSleep: true)
        XCTAssertFalse(streamStore.isPresentingSession)
        XCTAssertFalse(streamStore.isStreaming)
    }

    func testDirectAddressManagementAutoConnectCandidateAndStreamerMasking() throws {
        let vault = PSRCSecureVault(service: "PSRC.ReviewTests.\(UUID().uuidString)")
        let store = PSRCHostStore(bridge: LocalPreviewPSRCBridge(simulatedLatencyMs: 0), accountStore: PSNAccountStore(vault: vault), vault: vault)
        var host = PSConsoleHost.candidate(name: "Living Room PS5", address: "192.168.1.10", model: .ps5)
        host.isRegistered = true
        host.credentialReference = "cred-1"
        host.directAddresses = ["192.168.1.10", "10.0.0.2"]
        store.hosts = [host]

        XCTAssertNil(store.autoConnectCandidate)
        store.setAutoConnect(true, for: host.id)
        XCTAssertEqual(store.autoConnectCandidate?.id, host.id)
        store.hideHost(id: host.id)
        XCTAssertNil(store.autoConnectCandidate)
        store.unhideHost(id: host.id)

        store.setPreferredDirectAddress("10.0.0.2", for: host.id)
        XCTAssertEqual(store.hosts[0].ipAddress, "10.0.0.2")
        store.removeDirectAddress("10.0.0.2", for: host.id)
        XCTAssertEqual(store.hosts[0].ipAddress, "192.168.1.10")
        store.removeDirectAddress("192.168.1.10", for: host.id)
        XCTAssertEqual(store.hosts[0].ipAddress, "")

        XCTAssertEqual(PSRCHostStore.maskedName("Living Room PS5", model: .ps5, enabled: true), "PS5")
        XCTAssertEqual(PSRCHostStore.maskedName("Living Room PS5", model: .ps5, enabled: false), "Living Room PS5")
        XCTAssertNotEqual(PSRCHostStore.maskedAccountName("PlayerOne", enabled: true), "PlayerOne")
    }
}

actor TestPSNAuthorization: PSNAuthorizationPort {
    var exchanges = 0
    var identityFailures: Int
    var refreshes = 0
    let deviceFailure: Bool
    var deviceErrors: [PSRCBridgeError]
    var deviceRequests = 0
    init(identityFailures: Int = 0, deviceFailure: Bool = true, deviceErrors: [PSRCBridgeError] = []) { self.identityFailures = identityFailures; self.deviceFailure = deviceFailure; self.deviceErrors = deviceErrors }
    func authorizationURL(state: String) async throws -> URL { URL(string: "https://auth.api.sonyentertainmentnetwork.com/?state=\(state)")! }
    func exchange(callback: String, state: String) async throws -> PSNTokens { exchanges += 1; return PSNTokens(accessToken: "test-access", refreshToken: "test-refresh", expiresIn: 3600) }
    func refresh(token: String) async throws -> PSNTokens { refreshes += 1; return PSNTokens(accessToken: "test-refreshed", refreshToken: "test-rotated", expiresIn: 3600) }
    func identity(token: String) async throws -> PSNIdentity {
        if identityFailures > 0 { identityFailures -= 1; throw PSRCBridgeError.networkTimeout }
        return PSNIdentity(accountId: "AQAAAAAAAAA=", onlineId: "Test_Player") }
    func devices(token: String) async throws -> [PSNDevice] {
        deviceRequests += 1
        if !deviceErrors.isEmpty { throw deviceErrors.removeFirst() }
        if deviceFailure { throw PSRCBridgeError.networkTimeout }
        return [PSNDevice(duid: String(repeating: "11", count: 32), name: "Remote PS5", remotePlayEnabled: true)]
    }
}

/// 可控的迟到结果用来验证 Store 的取消代次与 Keychain 回滚。
private actor TestRemotePairingBridge: PSRCRustBridge {
    let supportsAutomaticRemotePairing = true
    let runtimeModeLabel = "Test Remote Bridge"
    let vault: PSRCSecureVault
    let rejectsAuthorizationOnce: Bool
    let holdsResult: Bool
    let failure: PSRCBridgeError?
    var calls = 0
    private var started = false
    private var startWaiter: CheckedContinuation<Void, Never>?
    private var releaseWaiter: CheckedContinuation<Void, Never>?
    init(vault: PSRCSecureVault, rejectsAuthorizationOnce: Bool = false, holdsResult: Bool = false, failure: PSRCBridgeError? = nil) {
        self.vault = vault; self.rejectsAuthorizationOnce = rejectsAuthorizationOnce; self.holdsResult = holdsResult
        self.failure = failure
    }
    func waitUntilStarted() async { if !started { await withCheckedContinuation { startWaiter = $0 } } }
    func release() { releaseWaiter?.resume(); releaseWaiter = nil }
    func pairRemote(host: PSConsoleHost, authorization: PSRemotePairingAuthorization, progress: @escaping @MainActor @Sendable (PSRemotePairingStage) -> Void) async throws -> PSConsoleHost {
        calls += 1
        if rejectsAuthorizationOnce && calls == 1 { throw PSRCBridgeError.psnAuthenticationRequired }
        await progress(.opening)
        if let failure { throw failure }
        started = true; startWaiter?.resume(); startWaiter = nil
        if holdsResult { await withCheckedContinuation { releaseWaiter = $0 } }
        await progress(.registering)
        var result = host
        result.isRegistered = true; result.credentialReference = "remote-test"; result.pairingAccountID = authorization.accountID
        try vault.write(Data("fixture-credential".utf8), key: "pairing.remote-test")
        await progress(.cleaning)
        return result
    }
    func scanLANHosts() async throws -> [PSConsoleHost] { try await LocalPreviewPSRCBridge(simulatedLatencyMs: 0).scanLANHosts() }
    func syncPSNRemoteHosts(account: PSNAccountProfile) async throws -> [PSConsoleHost] { [] }
    func sendWakePacket(host: PSConsoleHost) async throws -> PSHostPowerState { host.powerState }
    func prepareRegistration(draft: PSRegistrationDraft) async throws {}
    func submitRegistrationCredentials(draft: PSRegistrationDraft) async throws {}
    func finalizeRegistration(draft: PSRegistrationDraft) async throws -> PSConsoleHost { throw PSRCBridgeError.capabilityUnavailable }
    func openSession(host: PSConsoleHost, video: PSVideoTargetConfig) async throws -> PSStreamTelemetry { throw PSRCBridgeError.capabilityUnavailable }
    func verifyConsoleLoginPin(_ pin: String, host: PSConsoleHost) async throws -> Bool { false }
    func disconnectSession(host: PSConsoleHost, putToSleep: Bool) async {}
}
