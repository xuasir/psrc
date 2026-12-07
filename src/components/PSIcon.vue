<script setup lang="ts">
withDefaults(defineProps<{ name: string; size?: number }>(), { size: 20 })
const paths: Record<string, string> = {
  hosts: 'M5 5h14v14H5z M8 9h8 M8 13h5 M15 16h1',
  remote: 'M8 17H6a4 4 0 0 1-1-7.9A7 7 0 0 1 18 8a4.5 4.5 0 0 1 0 9h-2 M9 20l3-3 3 3 M12 12v8',
  controller: 'M8 7h8a4 4 0 0 1 4 3l2 7a2 2 0 0 1-3 2l-3-3H8l-3 3a2 2 0 0 1-3-2l2-7a4 4 0 0 1 4-3 M7 10v4 M5 12h4 M16 10h.01 M18 13h.01',
  settings: 'M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8 M10 2h4l1 3 3 1 3 3-1 3 1 3-3 3-3 1-1 3h-4l-1-3-3-1-3-3 1-3-1-3 3-3 3-1z',
  play: 'M9 5l11 7-11 7z',
  add: 'M12 5v14 M5 12h14',
  refresh: 'M20 10a8 8 0 0 0-14-5L3 8 M3 3v5h5 M4 14a8 8 0 0 0 14 5l3-3 M16 16h5v5',
  chevron: 'M9 5l7 7-7 7',
  back: 'M15 5l-7 7 7 7',
  user: 'M12 3a4 4 0 1 0 0 8 4 4 0 0 0 0-8 M4 21v-2a8 8 0 0 1 16 0v2',
  video: 'M3 4h18v13H3z M8 21h8 M12 17v4',
  audio: 'M4 9h4l5-5v16l-5-5H4z M17 8a6 6 0 0 1 0 8 M20 5a10 10 0 0 1 0 14',
  network: 'M2 8a16 16 0 0 1 20 0 M5 12a11 11 0 0 1 14 0 M8 16a6 6 0 0 1 8 0 M12 20h.01',
  diagnostic: 'M3 12h4l3-8 4 16 3-8h4',
  info: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18 M12 11v6 M12 7h.01',
  search: 'M10 3a7 7 0 1 0 0 14 7 7 0 0 0 0-14 M15 15l6 6',
  close: 'M6 6l12 12 M6 18L18 6',
  power: 'M12 2v10 M6 5a9 9 0 1 0 12 0',
  check: 'M5 12l4 4L19 6',
  lock: 'M5 10h14v11H5z M8 10V6a4 4 0 0 1 8 0v4',
  keyboard: 'M2 5h20v14H2z M6 9h.01 M10 9h.01 M14 9h.01 M18 9h.01 M6 13h.01 M10 13h.01 M14 13h.01 M7 16h10',
  mapping: 'M4 6h16 M4 12h16 M4 18h16 M8 3v6 M16 9v6 M10 15v6',
  haptics: 'M3 8v8 M7 4v16 M12 7v10 M17 4v16 M21 8v8',
}
</script>
<template>
  <svg :width="size" :height="size" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path :d="paths[name] ?? paths.info" />
  </svg>
</template>
