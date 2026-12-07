import type { AudioStreamConfig, AudioUnit, VideoStreamConfig, VideoUnit } from '../units'

/** 通道向媒体层投递数据的回调集合。 */
export interface MediaTransportHandlers {
  onVideoConfig: (config: VideoStreamConfig) => void
  onVideoUnit: (unit: VideoUnit) => void
  onAudioConfig: (config: AudioStreamConfig) => void
  onAudioUnit: (unit: AudioUnit) => void
  /** 通道关闭；异常关闭时带原因。 */
  onClosed: (reason?: string) => void
}

/**
 * Rust → WebView 的媒体通道。
 *
 * 媒体层只认这个接口，具体实现可替换；G1 对比两种候选：
 * Tauri 二进制通道，以及由媒体 Worker 直连的本机回环 WebSocket。
 */
export interface MediaTransport {
  /** 实现标识，用于诊断输出。 */
  readonly kind: string
  open: (handlers: MediaTransportHandlers) => Promise<void>
  close: () => Promise<void>
}
