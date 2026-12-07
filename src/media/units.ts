// 媒体层公共数据单元：Rust 核心经通道投递给 WebView 的最小载荷。
//
// 约束：src/media/ 只依赖 Web 标准与 transport/contract.ts 中的 MediaTransport，
// 内部不 import Tauri API，以便同一套媒体层在其他外壳下复用。

/** 视频编码格式；是否可用由运行时探测决定，不按平台写分支。 */
export type VideoCodec = 'h264' | 'h265'

/** 视频配置单元：自适应档位切换时先于该档位的首个视频单元投递。 */
export interface VideoStreamConfig {
  codec: VideoCodec
  width: number
  height: number
}

/** 视频单元：一个已解密、已纠错的完整编码单元。 */
export interface VideoUnit extends VideoStreamConfig {
  /** 协议帧序号。 */
  frameIndex: number
  keyframe: boolean
  /** 是否经过参考帧修复。 */
  recovered: boolean
  /** 本单元之前丢失的帧数。 */
  framesLost: number
  /** 首包到达时刻，Rust 侧单调时钟（微秒），与 performance.now() 不同源。 */
  rxFirstUs: number
  /** 聚帧完成时刻，时钟同上。 */
  rxCompleteUs: number
  payload: Uint8Array
}

/** 音频配置单元。Opus 在 WebView 解码还是由 Rust 解码后送 PCM，待 G1 验证确定。 */
export interface AudioStreamConfig {
  encoding: 'opus' | 'pcm'
  sampleRate: number
  channels: number
}

/** 音频单元。 */
export interface AudioUnit {
  frameIndex: number
  /** 到达时刻，Rust 侧单调时钟（微秒）。 */
  rxUs: number
  payload: Uint8Array
}
