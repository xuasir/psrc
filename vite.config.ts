import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vite'

// @ts-expect-error process 是 Node.js 全局变量
const host = process.env.TAURI_DEV_HOST

export default defineConfig(() => ({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: 'ws',
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // Tauri 开发时忽略 Rust 目录，避免无效热更新
      ignored: ['**/src-tauri/**'],
    },
  },
}))
