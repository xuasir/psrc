<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue'
defineProps<{ title: string }>()
const emit = defineEmits<{ close: [] }>()
const dialog = ref<HTMLDialogElement>()
// 系统 dialog 管理焦点圈定、背景 inert 与关闭后的焦点恢复；同时监听 Escape 兼容手柄合成取消事件。
function handleEscape(event: KeyboardEvent) {
  if (event.key === 'Escape' && dialog.value?.open) {
    event.preventDefault()
    emit('close')
  }
}
onMounted(() => {
  dialog.value?.showModal()
  window.addEventListener('keydown', handleEscape)
})
onBeforeUnmount(() => {
  window.removeEventListener('keydown', handleEscape)
  dialog.value?.close()
})
function backdrop(event: MouseEvent) {
  const bounds = dialog.value?.getBoundingClientRect()
  if (bounds && event.target === dialog.value && (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom)) emit('close')
}
</script>
<template>
  <dialog ref="dialog" class="modal card" :aria-label="title" @cancel.prevent="emit('close')" @click="backdrop">
    <slot />
  </dialog>
</template>
