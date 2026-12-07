export const controllerButtons = ['×', '○', '□', '△', '←', '→', '↑', '↓', 'L1', 'R1', 'L3', 'R3', 'Options', 'Create', '触控板', 'PS', 'L2', 'R2'] as const
export interface ControllerConfigDto {
  mapping: number[]; deadzone: number; swapCrossCircle: boolean; gyro: boolean; motionFusion: boolean; background: boolean
  rumble: number; adaptiveTriggers: boolean; enhancedHaptics: boolean; menuCombo: number
  dpadTouch: boolean; dpadTouchCombo: number
  speakerVolume: number; speakerPreamp: number
  microphoneGain: number; edgeMapping: number[]
}
export interface ControllerDeviceDto {
  id: string; name: string; transport: string; rumble: boolean; triggers: boolean; touch: boolean
  motion: boolean; battery: number | null; calibrated: boolean
  details: {product: number; firmware: number; headphones: boolean; headsetMicrophone: boolean; charging: boolean; edgeButtons: number}
}
export interface ControllerSnapshotDto {
  devices: ControllerDeviceDto[]; selected: string | null; config: ControllerConfigDto; error: string | null
  overflows: number; captured: boolean; hapticsEndpoints: {id: string; name: string}[]; hapticsActive: string | null; hapticsProbeMs: number
  audioRouting: {microphone: string | null; headset: boolean; error: string | null}
  audio: {outputReady: boolean; speakerActive: boolean; microphoneActive: boolean; speakerPackets: number; microphonePackets: number; microphoneFrames: number; microphonePeak: number; dropped: number}
  state: {buttons: number; triggers: number[]; sticks: number[]; gyro: number[]; accel: number[]; orientation: number[]; touches: ({id: number; x: number; y: number} | null)[]}
}
export type ControllerNavigation = 'previous' | 'next' | 'confirm' | 'cancel'
