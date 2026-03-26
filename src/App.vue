<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { rpc } from './services/rpc'

const title = 'psrc'
const subtitle = ref('Tauri + Vue3 + Rust 工作区骨架已接入')
const version = ref('加载中...')
const pingAt = ref('等待调用')

async function bootstrap(): Promise<void> {
  try {
    // 首屏直接验证前后端 RPC 链路，确保骨架不是静态页面。
    const [resolvedVersion, pingResult] = await Promise.all([
      rpc.app.getVersion(),
      rpc.app.ping({ message: 'hello from vue' }),
    ])

    version.value = resolvedVersion
    pingAt.value = pingResult.at
  }
  catch (error) {
    subtitle.value = 'RPC 初始化失败'
    version.value = 'unavailable'
    pingAt.value = error instanceof Error ? error.message : String(error)
  }
}

onMounted(() => {
  void bootstrap()
})
</script>

<template>
  <main class="container">
    <h1>{{ title }}</h1>
    <p>{{ subtitle }}</p>
    <dl class="panel">
      <div class="row">
        <dt>版本</dt>
        <dd>{{ version }}</dd>
      </div>
      <div class="row">
        <dt>Ping 时间</dt>
        <dd>{{ pingAt }}</dd>
      </div>
    </dl>
  </main>
</template>
