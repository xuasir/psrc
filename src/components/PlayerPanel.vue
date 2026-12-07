<script setup lang="ts">
import { useLocale } from '../composables/useLocale'
import { rpc } from '../services/rpc'
import { ref, watch } from 'vue'
import type { Workbench } from '../composables/useWorkbench'
import ModalDialog from './ModalDialog.vue'
import PSIcon from './PSIcon.vue'

const { t } = useLocale()
const { workbench: w } = defineProps<{ workbench: Workbench }>()
const { state: s } = w

const number = (value: number | null | undefined, digits = 1) => value == null ? '—' : value.toFixed(digits)
const ending = ref<'stop' | 'sleep' | null>(null)

watch(w.active, active => { if (!active) ending.value = null })
watch(() => s.closeContext, context => { if (context) ending.value = 'stop' }, { immediate: true })

async function returnToStream() {
  try { await rpc.controllers.focusStream() }
  catch (e) { s.error = String(e) }
}

function requestEnd() {
  const policy = s.settings?.disconnectAction ?? 'askEveryTime'
  if (policy === 'askEveryTime') ending.value = 'stop'
  else void w.endSession(policy === 'sleepConsole')
}

function cancelEnd() { ending.value = null; s.closeContext = null }

async function endSession() {
  await w.endSession(ending.value === 'sleep')
  if (!s.error) ending.value = null
}
</script>

<template>
  <section class="page subpage">
    <header class="page-header">
      <div>
        <p class="eyebrow">REMOTE PLAY</p>
        <h1 style="margin-bottom: 4px">{{ t('串流会话') }}</h1>
        <p class="muted">
          {{ s.settings?.streamerMode ? 'PlayStation' : s.hosts.find(host => host.id === s.playback?.hostId)?.name ?? t('选择主机开始连接') }}
        </p>
      </div>
      <span class="badge" :data-state="s.playback?.phase">{{ t(w.playbackLabel.value) }}</span>
    </header>

    <!-- 即时响应区：PIN 与主机键盘触发时置顶高亮呈现 -->
    <form v-if="s.playback?.phase === 'awaitingPin'" class="card inline-form" @submit.prevent="w.submitPin">
      <div>
        <h2>{{ t('主机登录 PIN') }}</h2>
        <p class="muted">{{ s.playback.loginPinIncorrect ? t('PIN 校验失败，请重新输入') : t('请输入主机账号的 4 位登录 PIN') }}</p>
      </div>
      <input v-model="s.pin" class="pin-input" inputmode="numeric" pattern="[0-9]{4}" maxlength="4" autocomplete="off" required :aria-label="t('主机登录 PIN')" />
      <button class="primary" :disabled="s.busy.has('player')">{{ t('提交 PIN') }}</button>
    </form>

    <form v-if="s.playback?.keyboardText != null" class="card add-host-form" @submit.prevent="w.submitKeyboard(true)">
      <h2>{{ t('主机文本输入') }}</h2>
      <label>
        {{ t('文本') }}
        <textarea v-model="s.keyboard" rows="3" maxlength="2000" />
      </label>
      <div class="management-actions">
        <button class="primary" :disabled="s.busy.has('player')">{{ t('提交并完成') }}</button>
        <button type="button" @click="w.submitKeyboard(false)">{{ t('取消输入') }}</button>
      </div>
    </form>

    <!-- 聚焦状态与控制台舞台：常规操作与危险断连/休眠分层 -->
    <div class="player-summary card">
      <div class="playing-orb" :class="{ active: s.playback?.phase === 'playing' }">▷</div>
      <h2>{{ t(w.playbackLabel.value) }}</h2>
      <p class="muted">{{ s.playback?.firstMedia ? t('画面由原生播放窗口呈现') : s.session?.message || t('当前无活动串流会话') }}</p>
      <p v-if="s.playback?.error" class="inline-error">{{ t(s.playback.error) }}</p>
      <p v-if="s.playback?.warning" class="warning-text">{{ t(s.playback.warning) }}</p>
      <p v-if="s.playback?.displayProhibited" class="warning-text">{{ t('主机当前限制远程画面显示') }}</p>
      <p v-if="w.lossWarning.value" class="warning-text" role="status">
        {{ t('当前串流累计丢包率') }} {{ w.lossPercent.value.toFixed(1) }}{{ t('%，请检查网络连接。') }}
      </p>

      <fieldset :disabled="s.busy.has('player') || s.playback?.phase === 'stopping'">
        <div class="player-controls-split">
          <button v-if="w.active.value" class="primary" @click="returnToStream">
            <PSIcon name="play" :size="16" />{{ t('返回串流画面') }}
          </button>
          <button v-if="!w.active.value" class="primary" :disabled="!s.selected || s.busy.has('connect')" @click="w.start()">
            {{ t('连接选中主机') }}
          </button>
          <template v-else>
            <button @click="w.action({ action: s.playback?.phase === 'paused' ? 'resume' : 'pause' })">
              {{ s.playback?.phase === 'paused' ? t('恢复播放') : t('暂停') }}
            </button>
            <button @click="w.action({ action: 'fullscreen' })">{{ t('切换全屏') }}</button>
            <button @click="w.action({ action: 'goHome' })">{{ t('主机主页') }}</button>
            <button
              :disabled="s.playback?.capabilities?.microphone === false || s.playback?.microphonePending"
              @click="w.action({ action: 'setMicrophoneMuted', muted: !s.playback?.microphoneMuted })"
            >
              {{ s.playback?.microphonePending ? t('等待麦克风授权…') : s.playback?.microphoneMuted ? t('开启麦克风') : t('静音麦克风') }}
            </button>
          </template>
          <button v-if="s.playback?.phase === 'failed'" :disabled="s.busy.has('player')" @click="w.action({ action: 'retry' })">
            {{ t('重试连接') }}
          </button>
        </div>

        <div v-if="w.active.value" class="player-danger-group">
          <button class="danger" @click="requestEnd">{{ t('结束串流') }}</button>
          <button class="danger" @click="ending = 'sleep'">{{ t('结束并休眠主机') }}</button>
        </div>
      </fieldset>
    </div>

    <!-- 4 格核心实时指标 -->
    <div v-if="w.activeProfile.value?.audioNetwork.showStatsOverlay && s.playback?.firstMedia" class="metric-grid">
      <article class="card">
        <span>{{ t('实际帧率') }}</span>
        <strong>{{ number(s.playback?.statistics.fps) }} <small>FPS</small></strong>
      </article>
      <article class="card">
        <span>{{ t('视频码率') }}</span>
        <strong>{{ number((s.playback?.bitrateKbps ?? 0) / 1000, 2) }} <small>Mbps</small></strong>
      </article>
      <article class="card">
        <span>{{ t('网络 RTT') }}</span>
        <strong>{{ number(s.playback?.rttMs) }} <small>ms</small></strong>
      </article>
      <article class="card">
        <span>{{ t('丢包 / 恢复') }}</span>
        <strong>{{ s.playback?.counters.lost ?? 0 }} / {{ s.playback?.counters.recovered ?? 0 }}</strong>
      </article>
    </div>

    <!-- 底层 10 项详细诊断默认折叠，避免首屏噪声 -->
    <details v-if="s.playback?.firstMedia" class="card host-details">
      <summary>{{ t('详细播放诊断') }}</summary>
      <dl class="facts diagnostic-facts">
        <div><dt>{{ t('分辨率') }}</dt><dd>{{ s.playback?.statistics.width || '—' }} × {{ s.playback?.statistics.height || '—' }}</dd></div>
        <div><dt>{{ t('解码 P95') }}</dt><dd>{{ number(s.playback?.statistics.decodeP95Ms) }} ms</dd></div>
        <div><dt>{{ t('收包至 GPU 提交 P95') }}</dt><dd>{{ number(s.playback?.statistics.receiveSubmitP95Ms) }} ms</dd></div>
        <div><dt>{{ t('提交至显示 P95') }}</dt><dd>{{ number(s.playback?.statistics.submitPresentP95Ms) }} ms</dd></div>
        <div><dt>{{ t('已解码 / 已显示') }}</dt><dd>{{ s.playback?.statistics.decoded ?? 0 }} / {{ s.playback?.statistics.presented ?? 0 }}</dd></div>
        <div><dt>{{ t('音频队列') }}</dt><dd>{{ number(s.playback?.statistics.audioQueuedMs) }} ms</dd></div>
        <div><dt>{{ t('解码队列 / GPU 在途') }}</dt><dd>{{ s.playback?.statistics.decodeQueue ?? 0 }} / {{ s.playback?.statistics.gpuInFlight ?? 0 }}</dd></div>
        <div><dt>{{ t('音频欠载 / 丢弃') }}</dt><dd>{{ s.playback?.statistics.audioUnderruns ?? 0 }} / {{ s.playback?.statistics.audioDroppedFrames ?? 0 }}</dd></div>
        <div><dt>{{ t('CPU 像素复制') }}</dt><dd>{{ s.playback?.statistics.cpuPixelCopies ?? 0 }}</dd></div>
        <div><dt>{{ t('恢复尝试') }}</dt><dd>{{ s.playback?.retryAttempts ?? 0 }} / 3</dd></div>
      </dl>
      <button :disabled="!w.active.value" @click="w.action({ action: 'requestIdr' })">{{ t('请求刷新画面') }}</button>
    </details>

    <ModalDialog v-if="ending" :title="ending === 'sleep' ? t('结束并休眠主机') : t('结束串流')" @close="!s.busy.has('player') && cancelEnd()">
      <h2>{{ ending === 'sleep' ? t('结束串流并休眠主机？') : t('结束当前串流？') }}</h2>
      <p class="muted">{{ ending === 'sleep' ? t('结束连接后，主机将进入待机状态。') : t('结束连接后，主机会继续运行。') }}</p>
      <p v-if="s.error" class="inline-error" role="alert">{{ t(s.error) }}</p>
      <label v-if="s.settings?.disconnectAction === 'askEveryTime'" class="check-row" style="margin-top: 12px">
        <input type="checkbox" :checked="ending === 'sleep'" @change="ending = ($event.target as HTMLInputElement).checked ? 'sleep' : 'stop'" />
        {{ t('同时休眠主机') }}
      </label>
      <footer>
        <button :disabled="s.busy.has('player')" @click="cancelEnd">{{ t('继续游玩') }}</button>
        <button class="danger" :disabled="s.busy.has('player')" @click="endSession">
          {{ s.busy.has('player') ? t('正在结束…') : ending === 'sleep' ? t('结束并休眠') : t('结束串流') }}
        </button>
      </footer>
    </ModalDialog>
  </section>
</template>
