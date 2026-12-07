import { onBeforeUnmount, onMounted } from 'vue'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { listenEvent } from '../services/events'
import type { ControllerNavigation } from '../shared/rpc/controllers'
// 沿 HTML/键盘的焦点顺序，弹窗继续使用现有 Escape 与按钮行为。
function navigate(action: ControllerNavigation) {
  if (!document.hasFocus()) return
  const scope = document.querySelector('dialog[open]') ?? document
  const controls = Array.from(scope.querySelectorAll<HTMLElement>('button, a[href], input, select, textarea, [tabindex]'))
    .filter(e => e.tabIndex >= 0 && !e.matches(':disabled') && e.getClientRects().length > 0 && !e.closest('[inert]'))
  const active = document.activeElement as HTMLElement | null
  if (action === 'next' || action === 'previous') {
    if (!controls.length) return
    const index = controls.indexOf(active!); const step = action === 'next' ? 1 : -1
    controls[(index + step + controls.length) % controls.length]?.focus()
  } else if (action === 'cancel') {
    (active ?? document).dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true, cancelable: true}))
  } else if (active instanceof HTMLSelectElement) {
    active.selectedIndex = (active.selectedIndex + 1) % active.options.length
    active.dispatchEvent(new Event('change', {bubbles: true}))
  } else if (active instanceof HTMLInputElement && active.type === 'range') {
    const before = active.value
    active.stepUp()
    if (active.value === before && active.min !== '') active.value = active.min
    active.dispatchEvent(new Event('input', {bubbles: true})); active.dispatchEvent(new Event('change', {bubbles: true}))
  } else active?.click()
}
export function useControllerNavigation() {
  let stop: UnlistenFn | undefined, disposed = false
  onMounted(async () => {try {const listener = await listenEvent('controllerNavigation', navigate); if (disposed) listener(); else stop = listener} catch { /* 网页预览沿键盘交互 */ }})
  onBeforeUnmount(() => {disposed = true; stop?.()})
}
