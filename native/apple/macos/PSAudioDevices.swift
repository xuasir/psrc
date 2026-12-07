import CoreAudio
import AudioToolbox
import Foundation

struct PSAudioDevice: Codable {
    let id: String
    let name: String
    let input: Bool
    let output: Bool
}
enum PSAudioDevices {
    private static func controllerAudio(_ name: String) -> Bool {
        let name = name.lowercased()
        return ["dualsense", "dualshock", "wireless controller", "无线控制器"].contains { name.contains($0) }
    }
    /// 普通主音频沿系统默认或用户端点；手柄扬声器由设备媒体执行域持有。
    static func primaryOutput(_ requested: String) throws -> String {
        let devices = try list().filter { $0.output }
        if !requested.isEmpty {
            guard let device = devices.first(where: { $0.id == requested }) else { throw PSMediaError.formatUnavailable }
            guard !controllerAudio(device.name) else { throw PSMediaError.formatUnavailable }
            return device.id
        }
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var device = AudioDeviceID(0)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        if AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &device) == noErr,
           let uid = string(device, selector: kAudioDevicePropertyDeviceUID),
           let output = devices.first(where: { $0.id == uid && !controllerAudio($0.name) }) { return output.id }
        guard let output = devices.first(where: { !controllerAudio($0.name) }) else { throw PSMediaError.formatUnavailable }
        return output.id
    }
    static func list() throws -> [PSAudioDevice] {
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDevices, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size) == noErr,
              size <= 512 * MemoryLayout<AudioDeviceID>.size else { throw PSMediaError.formatUnavailable }
        var ids = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
        if ids.isEmpty { return [] }
        let status = ids.withUnsafeMutableBytes { bytes in AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, bytes.baseAddress!) }
        guard status == noErr else { throw PSMediaError.formatUnavailable }
        return ids.compactMap { device in
            guard let uid = string(device, selector: kAudioDevicePropertyDeviceUID), let name = string(device, selector: kAudioObjectPropertyName) else { return nil }
            let input = hasChannels(device, scope: kAudioDevicePropertyScopeInput)
            let output = hasChannels(device, scope: kAudioDevicePropertyScopeOutput)
            return input || output ? PSAudioDevice(id: uid, name: name, input: input, output: output) : nil
        }
    }
    static func resolve(_ uid: String, input: Bool) throws -> AudioDeviceID {
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDevices, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size) == noErr, size <= 512 * MemoryLayout<AudioDeviceID>.size else { throw PSMediaError.formatUnavailable }
        var ids = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
        if ids.isEmpty { throw PSMediaError.formatUnavailable }
        let status = ids.withUnsafeMutableBytes { AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, $0.baseAddress!) }
        guard status == noErr, let device = ids.first(where: { string($0, selector: kAudioDevicePropertyDeviceUID) == uid && hasChannels($0, scope: input ? kAudioDevicePropertyScopeInput : kAudioDevicePropertyScopeOutput) }) else { throw PSMediaError.formatUnavailable }
        return device
    }
    private static func string(_ device: AudioDeviceID, selector: AudioObjectPropertySelector) -> String? {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var size = UInt32(MemoryLayout<CFString?>.size)
        var value: CFString?
        guard AudioObjectGetPropertyData(device, &address, 0, nil, &size, &value) == noErr else { return nil }
        return value.map { $0 as String }
    }
    private static func hasChannels(_ device: AudioDeviceID, scope: AudioObjectPropertyScope) -> Bool {
        var address = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyStreams, mScope: scope, mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        return AudioObjectGetPropertyDataSize(device, &address, 0, nil, &size) == noErr && size > 0
    }
}
@_cdecl("psrc_apple_audio_devices")
func appleAudioDevices(_ output: UnsafeMutablePointer<CChar>?, _ capacity: Int) -> Int32 {
    guard let output, capacity > 0, let data = try? JSONEncoder().encode(PSAudioDevices.list()), data.count + 1 <= capacity else { return -1 }
    data.withUnsafeBytes { bytes in if let source = bytes.baseAddress { memcpy(output, source, bytes.count) } }
    output[data.count] = 0
    return Int32(data.count)
}
