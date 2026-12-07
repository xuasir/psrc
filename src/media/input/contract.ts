/** 数字按键；L2 / R2 为模拟量，见 ControllerState 的 l2 / r2。 */
export type ControllerButton =
  | 'cross'
  | 'circle'
  | 'square'
  | 'triangle'
  | 'dpadUp'
  | 'dpadDown'
  | 'dpadLeft'
  | 'dpadRight'
  | 'l1'
  | 'r1'
  | 'l3'
  | 'r3'
  | 'create'
  | 'options'
  | 'ps'
  | 'touchpad'

export interface StickState {
  /** 取值 -1 到 1，向右为正。 */
  x: number
  /** 取值 -1 到 1，向下为正。 */
  y: number
}

/** 与输入设备无关的控制器状态；到协议报文的归一化与发送在 Rust 侧完成。 */
export interface ControllerState {
  pressed: ReadonlySet<ControllerButton>
  leftStick: StickState
  rightStick: StickState
  /** 取值 0 到 1。 */
  l2: number
  /** 取值 0 到 1。 */
  r2: number
}

/**
 * 输入源：手柄、键盘、触屏虚拟按键等都实现这个接口，统一产出控制器状态。
 */
export interface InputSource {
  readonly id: string
  start: (onState: (state: ControllerState) => void) => void
  stop: () => void
}
