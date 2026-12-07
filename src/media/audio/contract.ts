import type { AudioStreamConfig, AudioUnit } from '../units'

/**
 * 音频输出端：接收音频单元并经 AudioWorklet 播放。
 *
 * 抖动缓冲在 Rust 侧完成，这里不再做重排。
 */
export interface AudioSink {
  configure: (config: AudioStreamConfig) => Promise<void>
  push: (unit: AudioUnit) => void
  close: () => Promise<void>
}
