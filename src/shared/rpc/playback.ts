export type ConnectionRoute = 'direct' | 'psn'
export type PlaybackPhase = 'idle' | 'connecting' | 'awaitingPin' | 'buffering' | 'playing' | 'paused' | 'recovering' | 'stopping' | 'failed' | 'ended'
export interface PlayerConfigDto {
  width: number
  height: number
  fps: number
  bitrateKbps: number
  codec: 'h264' | 'hevc' | 'hevcHdr'
  mode: 'audioAndVideo' | 'videoOnly' | 'audioOnly'
  aspect: 'fit' | 'fill' | 'stretch' | 'zoom'
  preset: 'fast' | 'balanced' | 'highQuality' | 'metalFX'
  displayP3: boolean
  forceSdr: boolean
  sharpening: number
  audioBufferMs: number
  voiceProcessing: boolean
  startMicUnmuted: boolean
  requestIdrOnFecFailure: boolean
  maxReportedLoss: number | null
  volume: number
  audioMuted: boolean
  outputDeviceId: string | null
  inputDeviceId: string | null
}
export interface MediaStatisticsDto {
  generation: number
  decoded: number
  submitted: number
  presented: number
  rejected: number
  stale: number
  replaced: number
  compressedCopies: number
  cpuPixelCopies: number
  gpuPasses: number
  audioPlayedFrames: number
  audioUnderruns: number
  audioDroppedFrames: number
  decodeP95Ms: number
  receiveSubmitP95Ms: number
  submitPresentP95Ms: number
  fps: number
  audioQueuedMs: number
  width: number
  height: number
  pixelFormat: number
  decodeQueue: number
  gpuInFlight: number
  displayTicks: number
  cadenceSource: number
  drawableUnavailable: number
  audioEpoch: number
  audioBufferMs: number
  voiceProcessing: number
  avMode: number
  audioRunning: number
}
export interface MediaCountersDto {
  [counter: string]: number
}
export interface PlaybackSnapshotDto {
  supported: boolean
  capabilities: { hdr: boolean, wideColor: boolean, metalFx: boolean, microphone: boolean }
  phase: PlaybackPhase
  hostId: string | null
  generation: number
  route: ConnectionRoute
  deviceId: string | null
  config: PlayerConfigDto
  firstMedia: boolean
  loginPinIncorrect: boolean | null
  keyboardText: string | null
  displayProhibited: boolean
  microphoneMuted: boolean
  microphonePending: boolean
  retryAttempts: number
  statistics: MediaStatisticsDto
  counters: MediaCountersDto
  rttMs: number | null
  bitrateKbps: number
  droppedPackets: number
  warning: string | null
  error: string | null
}
export type PlayerActionDto =
  | { action: 'submitPin', pin: string }
  | { action: 'setKeyboardText', text: string }
  | { action: 'closeKeyboard', accept: boolean }
  | { action: 'setMicrophoneMuted', muted: boolean }
  | { action: 'stop', putToSleep: boolean }
  | { action: 'goHome' | 'requestIdr' | 'pause' | 'resume' | 'retry' | 'fullscreen' }

export const playbackLabels: Record<PlaybackPhase, string> = {
  idle: '等待连接', connecting: '正在连接', awaitingPin: '等待登录 PIN',
  buffering: '等待画面与声音', playing: '正在播放', paused: '已暂停',
  recovering: '正在恢复连接', stopping: '正在结束会话', failed: '连接失败', ended: '会话已结束',
}
export function playbackActive(snapshot: PlaybackSnapshotDto | null): boolean {
  return !!snapshot && !['idle', 'failed', 'ended'].includes(snapshot.phase)
}
