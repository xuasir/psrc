import { invoke } from '@tauri-apps/api/core'

type FrontendEvent = 'mounted' | 'vue-error' | 'window-error' | 'unhandled-rejection' | 'rpc-transport-error'
const lastEvents = new Map<FrontendEvent, number>()

// 只投递固定事件类型，异常对象可能包含账号回调或远程输入。
export function recordFrontendEvent(event: FrontendEvent) {
  const now = performance.now()
  if (now - (lastEvents.get(event) ?? -Infinity) < 1000) return
  lastEvents.set(event, now)
  void invoke('rpc_invoke', { payload: { namespace: 'app', method: 'recordFrontendEvent', params: { event } } }).catch(() => {})
}
