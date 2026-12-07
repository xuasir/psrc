import type { DecodedFrameMeta } from '../decode/contract'

/**
 * 策略对一帧的处置：
 * - submit：立即提交渲染，帧仍归调用方，由调用方在提交后关闭。
 * - drop：丢弃，由调用方关闭。
 * - hold：策略接管帧的所有权，之后经 onTick 交出，或自行关闭。
 */
export type FrameDecision = 'submit' | 'hold' | 'drop'

/** 策略暂存后交出的帧；所有权随返回值移交给调用方。 */
export interface ScheduledFrame {
  frame: VideoFrame
  meta: DecodedFrameMeta
}

export interface SchedulerStats {
  queueDepth: number
  decodeMs: number
  renderMs: number
}

/**
 * 呈现调度策略：决定解码后的帧何时出帧、是否取舍。
 *
 * 策略可替换，新策略以新增文件的方式接入。默认策略为到帧即提交、只保留最新一帧。
 */
export interface PresentationScheduler {
  readonly id: string
  onFrameDecoded: (frame: VideoFrame, meta: DecodedFrameMeta) => FrameDecision
  /** 供按节拍出帧的策略使用；返回本拍要提交的帧。 */
  onTick?: (nowMs: number) => ScheduledFrame | undefined
  /** 供自适应策略使用。 */
  onStats?: (stats: SchedulerStats) => void
  /** 关闭并释放策略仍持有的帧。 */
  dispose: () => void
}
