export interface RenderSize {
  width: number
  height: number
}

/**
 * 处理计划：一次渲染的输入、输出尺寸与各通道参数。
 *
 * 目前只有尺寸；超分、锐化、色彩等通道参数随渲染模块移植（G1）补齐。
 */
export interface RenderPlan {
  /** 解码帧尺寸。 */
  sourceSize: RenderSize
  /** 画布的物理像素尺寸。 */
  targetSize: RenderSize
}

export type RenderUniformValue = number | readonly number[]

/**
 * 渲染通道：对上一通道的输出做一次全屏着色。
 *
 * 通道按列表顺序串接；enabled 返回 false 的通道整段跳过，
 * 全部跳过时由渲染器单次采样直出。
 */
export interface RenderPass {
  readonly id: string
  enabled: (plan: RenderPlan) => boolean
  outputSize: (inputSize: RenderSize, targetSize: RenderSize) => RenderSize
  /** GLSL ES 3.0 片元着色器源码。 */
  readonly fragmentShader: string
  uniforms: (plan: RenderPlan, inputSize: RenderSize) => Record<string, RenderUniformValue>
}

/** 帧渲染器：把 VideoFrame 画到画布。webgl2 为基线，canvas2d 为故障兜底。 */
export interface FrameRenderer {
  readonly kind: 'webgl2' | 'canvas2d'
  attach: (canvas: HTMLCanvasElement) => void
  update: (plan: RenderPlan) => void
  /** 同步绘制一帧；不接管帧的所有权，返回后调用方可关闭该帧。 */
  render: (frame: VideoFrame) => void
  destroy: () => void
}
