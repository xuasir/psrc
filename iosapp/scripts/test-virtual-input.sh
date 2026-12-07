#!/usr/bin/env bash
set -euo pipefail
PSRC_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PSRC_SMOKE_DIR="$(mktemp -d /private/tmp/psrc-virtual-input.XXXXXX)"
trap 'rm -rf "$PSRC_SMOKE_DIR"' EXIT
# 本机直接执行生产映射/布局逻辑，UIKit inset 提供等价字段容器。
python3 - "$PSRC_ROOT" "$PSRC_SMOKE_DIR" <<'PYTHON'
from pathlib import Path
import sys
root, target = map(Path, sys.argv[1:])
source = (root / 'iosapp/PSRC/Shared/Models/PSRCModels.swift').read_text()
models = source[source.index('enum PSTouchOverlayMode:'):source.index('// MARK: - 串流状态与遥测')]
source = (root / 'iosapp/PSRC/Features/Streaming/VirtualGamepadOverlay.swift').read_text()
geometry = source[source.index('enum PSVirtualGamepadGeometry {'):source.index('private struct PSVirtualGamepadSurface:')]
header = 'import Foundation\nimport CoreGraphics\nfunc psLocalizedString(_ key: String) -> String { key }\nstruct UIEdgeInsets { var top: CGFloat = 0; var left: CGFloat = 0; var bottom: CGFloat = 0; var right: CGFloat = 0; static let zero = UIEdgeInsets() }\n'
(target / 'Models.swift').write_text(header + models + '\n' + geometry)
PYTHON
cat > "$PSRC_SMOKE_DIR/Smoke.swift" <<'SWIFT'
import Foundation
import CoreHaptics
// 本机逻辑冒烟提供单调时钟与空租约释放；正式 ABI 整链由 Rust streaming_runtime 覆盖。
@_cdecl("psrc_mobile_clock_ns") func smokeClock() -> UInt64 { DispatchTime.now().uptimeNanoseconds }
@_cdecl("psrc_media_packet_free") func smokeFree(_ lease: UnsafeMutableRawPointer?) {}
@main struct VirtualInputSmoke {
 @MainActor static func main() {
  let suite = "PSRC.VirtualSmoke.\(UUID())"
  let defaults = UserDefaults(suiteName: suite)!
  defer { defaults.removePersistentDomain(forName: suite) }
  let store = PSRCControllerStore(defaults: defaults)
  var events = [PSControllerInputSnapshot]()
  store.onVirtualInput = { events.append($0) }
  store.remap(source: .cross, to: .l2); store.remap(source: .circle, to: .l2)
  store.setSimulatedButton(.cross, pressed: true); store.setSimulatedButton(.circle, pressed: true)
  store.setSimulatedButton(.cross, pressed: false)
  precondition(store.virtualInputSnapshot.nativeVirtualInput.l2 == 255)
  store.setSimulatedButton(.circle, pressed: false)
  precondition(store.virtualInputSnapshot.nativeVirtualInput.l2 == 0)
  store.updateSimulatedSticks(leftX: -1, leftY: 1, rightX: 2, rightY: -2)
  let wire = store.virtualInputSnapshot.nativeVirtualInput
  precondition(wire.left_x == -32767 && wire.left_y == -32767 && wire.right_x == 32767 && wire.right_y == 32767)
  store.resetVirtualInput(); precondition(events.last == PSControllerInputSnapshot())
  var physical = PSControllerInputSnapshot(); physical.pressedButtons = [.l2]; physical.l2Pressure = 0.25
  let raw = physical.nativeRawInput(source: 1, deviceGeneration: 2, enabled: true)
  precondition(raw.controls.l2 == 64 && MemoryLayout<PSRCControllerInput>.size == 88)
  precondition(MemoryLayout<PSRCVirtualInput>.size == 24 && MemoryLayout<PSRCVirtualTouch>.size == 6)
  precondition(PSRCControllerStore.touchIsActive(state: .down, x: 0, y: 0))
  precondition(!PSRCControllerStore.touchIsActive(state: .up, x: 0.5, y: -0.5))
  precondition(PSRCControllerStore.faceButton(symbol: "b.circle", position: .cross) == .circle)
  precondition(PSRCControllerStore.faceButton(symbol: "xmark.circle", position: .cross) == .cross)
  precondition(PSRCControllerStore.faceButton(symbol: nil, position: .square) == .square)
  var muteToggles = 0
  store.onMicrophoneToggle = {muteToggles += 1}
  store.sampleMicrophoneButton(pressed: false)
  store.sampleMicrophoneButton(pressed: true); store.sampleMicrophoneButton(pressed: true)
  precondition(muteToggles == 0)
  store.sampleMicrophoneButton(pressed: false); store.sampleMicrophoneButton(pressed: false)
  precondition(muteToggles == 1)
  precondition(PSRCControllerStore.isMicrophoneButton("Button Mute"))
  precondition(!PSRCControllerStore.isMicrophoneButton("Button Options"))
  let pcm: [UInt8] = (0..<30).flatMap { frame in
   Array((frame < 3 ? Int16.max : 0).littleEndianBytes) + Array((15..<18).contains(frame) ? Int16(16384).littleEndianBytes : Int16(0).littleEndianBytes)
  }
  let envelope = try! pcm.withUnsafeBufferPointer {try PSControllerHapticEnvelope(pcm: $0)}
  precondition(abs(envelope.duration - 0.01) < 0.000001)
  precondition(envelope.points[0].left > 0.99 && envelope.points[0].right == 0)
  precondition(envelope.points[1].left == 0 && envelope.points[5].right == 0.5)
  let pattern = try! PSControllerFeedback.hapticPattern(envelope, values: envelope.points.map { $0.left })
  precondition(!(try! pattern.exportDictionary()).isEmpty)
  let silence = try! Array(repeating: UInt8(0), count: 120).withUnsafeBufferPointer {try PSControllerHapticEnvelope(pcm: $0)}
  precondition(silence.points.allSatisfy {$0.left == 0 && $0.right == 0})
  for size in [CGSize(width: 320, height: 640), CGSize(width: 393, height: 852), CGSize(width: 852, height: 393), CGSize(width: 1194, height: 834)] {
   for scale in [0.75, 1.0, 1.3] {
    let controls = PSVirtualGamepadGeometry.controls(size: size, insets: .zero, mode: .fullGamepad, scale: scale)
    precondition(controls.count == 17)
    for (index, control) in controls.enumerated() {
     precondition(control.frame.width >= 44 && control.frame.height >= 44)
     precondition(CGRect(origin: .zero, size: size).contains(control.frame))
     for other in controls.dropFirst(index + 1) {
      let intersection = control.frame.intersection(other.frame)
      precondition(intersection.isNull || intersection.width < 1 || intersection.height < 1)
     }
    }
   }
  }
  let frame = CGRect(x: 0, y: 0, width: 132, height: 132)
  precondition(PSVirtualGamepadGeometry.directions(location: CGPoint(x: 132, y: 0), frame: frame) == [.dpadUp, .dpadRight])
  precondition(PSVirtualGamepadGeometry.stick(location: CGPoint(x: 66, y: 66), frame: frame) == .zero)
  precondition(PSVirtualGamepadGeometry.stick(location: CGPoint(x: 132, y: 66), frame: frame).x == 1)
  store.onVirtualInput = nil
  print("Swift 映射/ABI/布局、禁音键释放边沿、10ms 左右触觉包络及原生参数曲线冒烟通过")
 }
}
private extension Int16 {
 var littleEndianBytes: [UInt8] {let bits = UInt16(bitPattern: self); return [UInt8(truncatingIfNeeded: bits), UInt8(truncatingIfNeeded: bits >> 8)]}
}
SWIFT
xcrun swiftc -swift-version 6 -strict-concurrency=complete -parse-as-library \
  -module-cache-path "$PSRC_SMOKE_DIR/ModuleCache" \
  -import-objc-header "$PSRC_ROOT/iosapp/PSRC/Platform/RustBridge/PSRCMobile.h" \
  "$PSRC_SMOKE_DIR/Models.swift" \
  "$PSRC_ROOT/iosapp/PSRC/Shared/State/PSRCControllerStore.swift" \
  "$PSRC_ROOT/iosapp/PSRC/Shared/State/PSControllerFeedback.swift" \
  "$PSRC_ROOT/native/apple/PSMediaTypes.swift" \
  "$PSRC_SMOKE_DIR/Smoke.swift" -o "$PSRC_SMOKE_DIR/smoke"
"$PSRC_SMOKE_DIR/smoke"
