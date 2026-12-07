import type { VideoStreamConfig, VideoUnit } from '../units'

/** 随解码帧携带的元数据，供调度与分段延迟诊断使用。 */
export interface DecodedFrameMeta {
  /** 本地递增序号，作为帧身份；不使用时间戳标识帧。 */
  sequence: number
  frameIndex: number
  keyframe: boolean
  recovered: boolean
  framesLost: number
  /** 以下两项为 Rust 侧单调时钟（微秒）。 */
  rxFirstUs: number
  rxCompleteUs: number
  /** 以下两项为本地 performance 时钟（毫秒）。 */
  submittedAtMs: number
  decodedAtMs: number
}

export interface VideoUnitDecoderHandlers {
  /** 帧的所有权移交给接收方，接收方负责 close()。 */
  onFrame: (frame: VideoFrame, meta: DecodedFrameMeta) => void
  onError: (error: Error) => void
}

/** 视频单元解码器：把编码单元解成 VideoFrame。 */
export interface VideoUnitDecoder {
  /** 解码器内尚未输出的单元数。 */
  readonly queueDepth: number
  configure: (config: VideoStreamConfig, handlers: VideoUnitDecoderHandlers) => Promise<void>
  decode: (unit: VideoUnit) => void
  close: () => void
}
