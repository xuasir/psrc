<script setup lang="ts">
import { useLocale } from '../composables/useLocale'
import { computed, inject, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { rpc } from '../services/rpc'
import { listenEvent } from '../services/events'
import { controllerButtons as labels, type ControllerSnapshotDto, type ControllerConfigDto } from '../shared/rpc/controllers'
import ModalDialog from './ModalDialog.vue'
import PSIcon from './PSIcon.vue'
import dualSense from '../assets/products/DualSenseProduct.png'
import type { Workbench } from '../composables/useWorkbench'

const { workbench: w } = defineProps<{ workbench: Workbench }>()
const { t } = useLocale()
const scrollMainTop = inject<() => void>('scrollMainTop', () => {})
const route = ref<'connection' | 'mapping' | 'touch' | 'haptics' | 'audio' | 'shortcuts'>('connection')
const snapshot = ref<ControllerSnapshotDto>()
const config = ref<ControllerConfigDto>()
const error = ref('')
const status = ref('')
const busy = ref(false)
const errorText = computed(() => {
  const value = error.value || snapshot.value?.error || ''
  const names: Record<string, string> = {
    controller_dualsense_required: '请连接 DualSense 手柄', haptics_endpoint_disconnected: '手柄音频端点正在等待连接',
    controller_bluetooth_microphone_required: '请连接蓝牙 DualSense',
    controller_audio_worker_unavailable: '手柄音频工作线程启动失败',
  }
  return names[value] ?? value
})
// 按键映射独立子页捕获状态（替代原生 18 行 <select> 表格）
const capturingIndex = ref<number | null>(null)
const confirmsReset = ref(false)
let prevButtonsMask = 0

const routes = [
  { id: 'connection', title: '连接与测试', subtitle: '设备选择与实时输入检查', icon: 'controller' },
  { id: 'mapping', title: '按键与映射', subtitle: '摇杆死区与自定义键位', icon: 'mapping' },
  { id: 'touch', title: '触控板', subtitle: '双触点测试与方向键模拟', icon: 'controller' },
  { id: 'haptics', title: '震动与触觉', subtitle: '震动、扳机与六轴运动反馈', icon: 'haptics' },
  { id: 'audio', title: '手柄音频', subtitle: 'USB 与蓝牙扬声器、耳机和麦克风', icon: 'audio' },
  { id: 'shortcuts', title: '快捷组合', subtitle: '串流菜单与后台输入控制', icon: 'keyboard' },
] as const

const current = computed(() => snapshot.value?.devices.find(d => d.id === snapshot.value?.selected))
const values = computed(() => labels.map((_, i) => i < 16 ? ((snapshot.value?.state.buttons ?? 0) & (1 << i) ? 1 : 0) : (snapshot.value?.state.triggers[i - 16] ?? 0) / 255))
const microphoneLabel = computed(() => ({ system: '系统麦克风', builtIn: '内置麦克风', headset: '耳机麦克风', unavailable: '等待手柄录音设备' })[snapshot.value?.audioRouting.microphone ?? ''] ?? '等待串流自动路由')
const routingError = computed(() => ({ controller_microphone_unavailable: '手柄录音端点正在等待连接', controller_audio_ambiguous: '检测到多个手柄音频端点，采集保持关闭', controller_audio_configuration_failed: '手柄音频配置失败，采集保持关闭' })[snapshot.value?.audioRouting.error ?? ''] ?? '')
const axes = computed(() => snapshot.value?.state.sticks.map(v => v / 32768) ?? [0, 0, 0, 0])

let stop: UnlistenFn | undefined
let disposed = false

function apply(value: ControllerSnapshotDto) {
  snapshot.value = value
  config.value ??= JSON.parse(JSON.stringify(value.config))
  // 捕获子页中监听实体手柄新按下的按键并自动绑定
  const mask = value.state.buttons ?? 0
  if (capturingIndex.value !== null && config.value) {
    const newlyPressed = mask & ~prevButtonsMask
    if (newlyPressed) {
      for (let i = 0; i < 16; i++) {
        if (newlyPressed & (1 << i)) {
          bindButton(capturingIndex.value, i)
          break
        }
      }
    }
  }
  prevButtonsMask = mask
}

async function select(event: Event) {
  try { apply(await rpc.controllers.select({ id: (event.target as HTMLSelectElement).value || null })) }
  catch (e) { error.value = String(e) }
}

async function save() {
  if (!config.value || busy.value) return
  busy.value = true
  try {
    apply(await rpc.controllers.configure({ config: { ...config.value, mapping: [...config.value.mapping] } }))
    error.value = ''
    status.value = '设置已保存'
  } catch (e) {
    error.value = String(e)
  } finally {
    busy.value = false
  }
}

function bindButton(sourceIdx: number, targetIdx: number) {
  if (!config.value) return
  config.value.mapping[sourceIdx] = targetIdx
  capturingIndex.value = null
  void save()
}

function reset() {
  if (!config.value) return
  config.value.mapping = labels.map((_, i) => i)
  config.value.swapCrossCircle = false
  config.value.edgeMapping = [255, 255, 255, 255]
  confirmsReset.value = false
  void save()
}

async function testFeature(feature: 'triggers' | 'haptics' | 'speaker' | 'microphone' | 'lights') {
  if (busy.value) return
  busy.value = true
  try {
    const methods = { triggers: rpc.controllers.testTriggers, haptics: rpc.controllers.testHaptics,
      speaker: rpc.controllers.testSpeaker, microphone: rpc.controllers.testMicrophone, lights: rpc.controllers.testLights }
    apply(await methods[feature]())
    status.value = feature === 'microphone' ? '录音测试持续 5 秒，请观察电平' : '手柄测试已提交'
    error.value = ''
  } catch (e) { error.value = String(e) }
  finally { busy.value = false }
}

async function vibrate() {
  try { apply(await rpc.controllers.testRumble()); status.value = '震动测试已提交，持续 200 ms' }
  catch (e) { error.value = String(e) }
}

function combo(mask: number) { return labels.filter((_, i) => mask & (1 << i)).join(' + ') || t('关闭') }
function toggleCombo(field: 'menuCombo' | 'dpadTouchCombo', index: number) {
  if (!config.value) return
  config.value[field] ^= 1 << index
  void save()
}
function applyMenuPreset(indices: number[]) {
  if (!config.value) return
  config.value.menuCombo = indices.reduce((mask, idx) => mask | (1 << idx), 0)
  void save()
}

function handleEscape(event: KeyboardEvent) {
  if (event.key === 'Escape' && capturingIndex.value !== null && !document.querySelector('dialog[open]')) {
    event.preventDefault()
    capturingIndex.value = null
  }
}

watch(route, () => { capturingIndex.value = null; scrollMainTop() })
watch(capturingIndex, () => { scrollMainTop() })

onMounted(async () => {
  window.addEventListener('keydown', handleEscape)
  try {
    apply(await rpc.controllers.getSnapshot())
    const listener = await listenEvent('controllersUpdated', apply)
    if (disposed) listener()
    else stop = listener
  } catch (e) {
    error.value = String(e)
  }
})
onBeforeUnmount(() => {
  disposed = true
  stop?.()
  window.removeEventListener('keydown', handleEscape)
})
</script>

<template>
  <!-- 独立子页：单键映射捕获（支持实体手柄按键自动捕获或点击网格选择） -->
  <section v-if="capturingIndex !== null && config" class="page subpage">
    <header class="subpage-header">
      <button class="subpage-back" @click="capturingIndex = null">
        <PSIcon name="back" :size="18" />{{ t('按键与映射') }}
      </button>
      <h1>{{ t('捕获目标按键') }}</h1>
      <span style="width: 40px" />
    </header>

    <div class="capture-hero">
      <span class="eyebrow">{{ t('按键重映射') }}</span>
      <h2 style="margin: 8px 0">{{ t('为「{button}」选择目标按键').replace('{button}', labels[capturingIndex] ?? '') }}</h2>
      <p class="muted" style="margin-bottom: 0">
        {{ current
          ? t('直接按下已连接手柄上的任意按键即可自动捕获，或在下方列表手动点选。')
          : t('从下方列表选择要映射的目标按键，或连接手柄后直接按键捕获。') }}
      </p>
    </div>

    <div class="card">
      <div class="capture-grid">
        <button
          v-for="(targetLabel, j) in labels"
          :key="j"
          :class="{ selected: config.mapping[capturingIndex] === j }"
          @click="bindButton(capturingIndex, j)"
        >
          {{ targetLabel }}
        </button>
      </div>
    </div>
  </section>

  <section v-else class="page">
    <div class="section-layout controller-layout">
      <aside class="section-directory">
        <div class="controller-overview">
          <img :src="dualSense" :alt="t('DualSense 无线控制器')" />
          <h2>{{ current?.name ?? t('DualSense 与兼容手柄') }}</h2>
          <p class="muted">
            <i :class="['status-dot', { idle: !current }]" />
            {{ current ? `${current.transport} · ${current.battery == null ? '—' : Math.round(current.battery * 100) + '%'}` : t('等待连接手柄') }}
          </p>
        </div>
        <nav :aria-label="t('手柄分类')">
          <button
            v-for="item in routes"
            :key="item.id"
            class="sidebar-tab"
            :class="{ selected: route === item.id }"
            :aria-current="route === item.id ? 'page' : undefined"
            @click="route = item.id"
          >
            <PSIcon :name="item.icon" :size="17" />
            <span>{{ t(item.title) }}</span>
          </button>
        </nav>
      </aside>

      <div class="section-detail">
        <div class="detail-title">
          <h2>{{ t(routes.find(r => r.id === route)?.title ?? '') }}</h2>
        </div>

        <p v-if="error || snapshot?.error" class="inline-error" role="alert">{{ t(errorText) }}</p>
        <p v-if="status" class="autosave-pill saved" style="margin-bottom: 14px" role="status">{{ t(status) }}</p>

        <template v-if="route === 'connection'">
          <div class="settings-list" style="margin-bottom: 18px">
            <label class="setting-row">
              <span>
                {{ t('当前设备') }}
                <small>{{ t('用于串流游戏输入与应用导航，切换后自动释放按住的按键') }}</small>
              </span>
              <select :value="snapshot?.selected ?? ''" @change="select">
                <option value="">{{ t('关闭手柄输入') }}</option>
                <option v-for="device in snapshot?.devices ?? []" :key="device.id" :value="device.id">
                  {{ device.name }} · {{ device.transport }}
                </option>
              </select>
            </label>
          </div>

          <article v-if="!current" class="empty card">
            <PSIcon name="controller" :size="48" />
            <h2>{{ t('连接并按下手柄按钮') }}</h2>
            <p class="muted">{{ t('通过蓝牙或 USB 连接 DualSense、DualShock 4 或 Xbox 手柄。') }}</p>
          </article>
          <template v-else>
            <article class="card">
              <h3>{{ t('按键与扳机') }}</h3>
              <div class="gamepad-buttons">
                <div v-for="(value, i) in values" :key="i" class="gamepad-button" :class="{ pressed: value > 0.05 }">
                  <strong>{{ labels[i] }}</strong>
                  <small>{{ value.toFixed(2) }}</small>
                  <meter :value="value" min="0" max="1" :aria-label="labels[i]" />
                </div>
              </div>
            </article>
            <div class="overview-grid">
              <article v-for="(offset, index) in [0, 2]" :key="offset" class="card stick-card">
                <h3>{{ t(index === 0 ? '左摇杆' : '右摇杆') }}</h3>
                <div class="stick-test">
                  <i :style="{ transform: `translate(${axes[offset]! * 42}px, ${axes[offset + 1]! * 42}px)` }" />
                </div>
                <p class="muted mono">X {{ axes[offset]?.toFixed(2) }} · Y {{ axes[offset + 1]?.toFixed(2) }}</p>
              </article>
            </div>
            <p v-if="current.triggers" class="muted">
              {{ t(current.details.charging ? '正在充电' : '电池供电') }} ·
              {{ t(current.details.headphones ? '耳机已连接' : '耳机插孔空闲') }} ·
              {{ t(current.details.headsetMicrophone ? '耳机麦克风已连接' : '内置麦克风') }} ·
              {{ t('固件') }} {{ current.details.firmware.toString(16).padStart(4, '0') }}
            </p>
            <p class="muted mono">
              {{ t('运动传感器') }} · {{ snapshot?.state.gyro.map(v => v.toFixed(2)).join(' / ') }} · {{ t(current.calibrated ? '已校准' : '默认校准') }}
            </p>
          </template>
        </template>

        <!-- 2. 按键与映射（点击行进入子页捕获） -->
        <template v-else-if="route === 'mapping' && config">
          <div class="settings-list" style="margin-bottom: 20px">
            <label class="setting-row">
              <span>{{ t('交换 × / ○') }}</span>
              <input v-model="config.swapCrossCircle" type="checkbox" @change="save" />
            </label>
            <label class="setting-row">
              <span>{{ t('摇杆死区') }}<small>{{ Math.round(config.deadzone * 100) }}%</small></span>
              <input v-model.number="config.deadzone" type="range" min="0" max="0.5" step="0.01" @change="save" />
            </label>
          </div>

          <h3 class="settings-group-title">{{ t('自定义键位映射') }}</h3>
          <div class="settings-list">
            <button
              v-for="(label, i) in labels"
              :key="i"
              class="route-row"
              @click="capturingIndex = i"
            >
              <PSIcon name="mapping" />
              <span>
                <strong>{{ label }}</strong>
                <small>{{ config.mapping[i] === i ? t('默认映射') : t('已映射至 {target}').replace('{target}', labels[config.mapping[i]!] ?? '') }}</small>
              </span>
              <span class="badge">{{ labels[config.mapping[i]!] }}</span>
              <PSIcon name="chevron" :size="14" />
            </button>
          </div>

          <template v-if="current?.details.product === 0x0df2">
            <h3 class="settings-group-title">DualSense Edge</h3>
            <div class="settings-list">
              <label v-for="(name, i) in ['左 Fn', '右 Fn', '左背键', '右背键']" :key="i" class="setting-row">
                <span>{{ t(name) }} <small>{{ t((current.details.edgeButtons & (1 << i)) ? '已按下' : '已释放') }}</small></span>
                <select v-model.number="config.edgeMapping[i]" @change="save">
                  <option :value="255">{{ t('关闭') }}</option>
                  <option v-for="(label, j) in labels" :key="j" :value="j">{{ label }}</option>
                </select>
              </label>
            </div>
          </template>

          <div class="danger-section">
            <div class="settings-list">
              <button class="route-row danger-text" @click="confirmsReset = true">
                <PSIcon name="refresh" />
                <span>
                  <strong>{{ t('恢复默认映射') }}</strong>
                  <small>{{ t('将全部 18 个按键与 ×/○ 互换恢复出厂布局') }}</small>
                </span>
              </button>
            </div>
          </div>
        </template>

        <template v-else-if="route === 'touch'">
          <article class="card">
            <h3>{{ t('DualSense 触控板') }}</h3>
            <p class="muted">{{ t(current?.touch ? '双触点与触控板按钮同步发送至主机。' : '当前手柄可使用方向键模拟触控板。') }}</p>
            <div class="stick-test" style="width: 100%; max-width: 420px; aspect-ratio: 2; height: auto; border-radius: 18px; position: relative">
              <i
                v-for="touch in snapshot?.state.touches.filter(t => t) ?? []"
                :key="touch!.id"
                style="position: absolute; transform: translate(-50%, -50%)"
                :style="{ left: `${touch!.x / 1920 * 100}%`, top: `${touch!.y / 942 * 100}%` }"
              />
            </div>
          </article>
          <div v-if="config" class="settings-list">
            <label class="setting-row">
              <span>{{ t('方向键模拟触控板') }}<small>{{ t('适合无触控板手柄，通过组合键切换方向键模式') }}</small></span>
              <input v-model="config.dpadTouch" type="checkbox" @change="save" />
            </label>
          </div>
        </template>

        <!-- 4. 震动、触觉与 USB 手柄硬件音频（去除与设置页重复的麦克风配置） -->
        <template v-else-if="route === 'haptics' && config">
          <div class="settings-list">
            <label class="setting-row">
              <span>{{ t('震动强度') }}<small>{{ Math.round(config.rumble * 100) }}%</small></span>
              <input v-model.number="config.rumble" type="range" min="0" max="1" step="0.05" @change="save" />
            </label>
            <label class="setting-row">
              <span>{{ t('自适应扳机') }}<small>{{ t('还原 PS5 DualSense L2 / R2 阻力反馈') }}</small></span>
              <input v-model="config.adaptiveTriggers" :disabled="!current?.triggers" type="checkbox" @change="save" />
            </label>
            <label class="setting-row">
              <span>
                {{ t('增强触觉') }}
                <small>{{ t('USB 四声道与蓝牙媒体报告输出高精度触觉波形') }}</small>
              </span>
              <div style="display: flex; align-items: center; gap: 10px">
                <span v-if="snapshot?.hapticsActive" class="badge">{{ snapshot.hapticsActive }}</span>
                <input v-model="config.enhancedHaptics" :disabled="!current?.triggers" type="checkbox" @change="save" />
              </div>
            </label>
            <label class="setting-row">
              <span>{{ t('陀螺仪') }}<small>{{ t('向主机传输六轴体感数据') }}</small></span>
              <input v-model="config.gyro" :disabled="!current?.motion" type="checkbox" @change="save" />
            </label>
            <label class="setting-row">
              <span>{{ t('姿态融合') }}<small>{{ t('利用重力校正六轴姿态漂移') }}</small></span>
              <input v-model="config.motionFusion" :disabled="!current?.motion || !config.gyro" type="checkbox" @change="save" />
            </label>
            <button class="route-row" :disabled="!current?.rumble" @click="vibrate">
              <PSIcon name="haptics" />
              <span>
                <strong>{{ t('测试震动') }}</strong>
                <small>{{ t('触发 200 ms 短震动以验证反馈通路') }}</small>
              </span>
            </button>
          </div>

          <div class="settings-list">
            <button v-for="(feature, i) in ['triggers', 'haptics', 'lights'] as const" :key="feature" class="route-row"
              :disabled="!current?.triggers || busy" @click="testFeature(feature)">
              <PSIcon name="haptics" /><span><strong>{{ t(['测试扳机', '测试增强触觉', '测试灯光'][i]!) }}</strong></span>
            </button>
          </div>
        </template>

        <template v-else-if="route === 'audio' && config">
          <div v-if="!current?.triggers" class="guide-callout" style="margin-top: 0">
            <div class="guide-callout-text">
              <strong>{{ t('未检测到 DualSense 手柄') }}</strong>
              <small>{{ t('连接 DualSense 后自动使用手柄麦克风，插入耳机后自动接管声音。') }}</small>
            </div>
          </div>
          <div v-if="routingError" class="guide-callout" style="margin-top: 0">
            <div class="guide-callout-text"><strong>{{ t(routingError) }}</strong></div>
          </div>
          <div class="settings-list">
            <div class="setting-row">
              <span>{{ t('声音输出') }}<small>{{ t('耳机插孔自动承接游戏声音，拔出后恢复系统主输出') }}</small></span>
              <strong>{{ t(snapshot?.audioRouting.headset ? '手柄耳机' : '系统主输出') }}</strong>
            </div>
            <div class="setting-row">
              <span>{{ t('PS5 专用手柄音效') }}<small>{{ t('内置扬声器用于 PS5 专用音效') }}</small></span>
              <small>{{ t('下行通道待接入') }}</small>
            </div>
            <label class="setting-row">
              <span>{{ t('手柄音量') }}<small>{{ Math.round(config.speakerVolume * 100) }}%</small></span>
              <input v-model.number="config.speakerVolume" :disabled="!current?.triggers" type="range" min="0" max="1" step="0.05" @change="save" />
            </label>
          </div>

          <h3 class="settings-group-title">{{ t('麦克风') }}</h3>
          <div class="settings-list">
            <div class="setting-row">
              <span>{{ t('录音来源') }}<small>{{ t('优先使用手柄麦克风，耳机麦克风随插拔自动切换') }}</small></span>
              <strong>{{ t(microphoneLabel) }}</strong>
            </div>
            <div class="setting-row">
              <span>{{ t('静音控制') }}<small>{{ t('手柄禁音键与串流静音同步，指示灯跟随当前状态') }}</small></span>
              <small>{{ t(w.state.playback?.microphonePending ? '等待录音' : w.state.playback?.microphoneMuted === false ? '正在采集' : '已静音') }}</small>
            </div>
            <label class="setting-row">
              <span>{{ t('录音增益') }}<small>{{ Math.round(config.microphoneGain * 100) }}%</small></span>
              <input v-model.number="config.microphoneGain" :disabled="!current?.triggers" type="range" min="0" max="2" step="0.05" @change="save" />
            </label>
            <div class="setting-row">
              <span>{{ t('会话录音电平') }}<small>{{ t(snapshot?.audio.microphoneActive ? '正在采集' : '等待录音') }} · {{ snapshot?.audio.microphoneFrames ?? 0 }}</small></span>
              <meter :value="snapshot?.audio.microphonePeak ?? 0" min="0" max="1" :aria-label="t('会话录音电平')" />
            </div>
            <button v-if="w.active.value" class="route-row"
              @click="w.action({ action: 'setMicrophoneMuted', muted: w.state.playback?.microphonePending || !w.state.playback?.microphoneMuted })">
              <PSIcon name="audio" /><span><strong>{{ t(w.state.playback?.microphonePending ? '取消开麦' : w.state.playback?.microphoneMuted ? '开启串流麦克风' : '静音串流麦克风') }}</strong><small>{{ t('使用自动录音来源，电平与串流语音同步更新') }}</small></span>
            </button>
            <button class="route-row" @click="w.openSettings('audioNetwork')">
              <PSIcon name="audio" /><span><strong>{{ t('语音与主音频设置') }}</strong><small>{{ t('USB 与蓝牙统一使用软件回声消除和降噪') }}</small></span>
              <PSIcon name="chevron" :size="16" />
            </button>
          </div>
        </template>

        <!-- 5. 快捷组合（补齐选中态高亮与预设方案） -->
        <template v-else-if="config">
          <article class="card">
            <div class="section-heading">
              <h3>{{ t('串流菜单组合键') }} · <span style="color: var(--accent)">{{ combo(config.menuCombo) }}</span></h3>
              <div class="management-actions">
                <button class="text-button" @click="applyMenuPreset([8, 9, 10, 11])">L1+R1+L3+R3</button>
                <button class="text-button" @click="applyMenuPreset([12, 15])">PS+Options</button>
              </div>
            </div>
            <div class="gamepad-buttons">
              <button
                v-for="(label, i) in labels"
                :key="i"
                :aria-pressed="!!(config.menuCombo & (1 << i))"
                @click="toggleCombo('menuCombo', i)"
              >
                {{ label }}
              </button>
            </div>
          </article>

          <article class="card">
            <h3>{{ t('触控板模拟切换组合键') }} · <span style="color: var(--accent)">{{ combo(config.dpadTouchCombo) }}</span></h3>
            <div class="gamepad-buttons">
              <button
                v-for="(label, i) in labels"
                :key="i"
                :aria-pressed="!!(config.dpadTouchCombo & (1 << i))"
                @click="toggleCombo('dpadTouchCombo', i)"
              >
                {{ label }}
              </button>
            </div>
          </article>

          <div class="settings-list">
            <label class="setting-row">
              <span>
                {{ t('允许后台串流输入') }}
                <small>{{ t('方向键或左摇杆切换控件，× 确认，○ 取消；打开串流菜单时自动释放游戏输入') }}</small>
              </span>
              <input v-model="config.background" type="checkbox" @change="save" />
            </label>
          </div>
        </template>
      </div>
    </div>

    <ModalDialog v-if="confirmsReset" :title="t('恢复默认映射')" @close="confirmsReset = false">
      <h2>{{ t('恢复默认按键映射？') }}</h2>
      <p class="muted">{{ t('所有自定义按键映射及 × / ○ 互换都将还原为默认 PlayStation 布局。') }}</p>
      <footer>
        <button @click="confirmsReset = false">{{ t('取消') }}</button>
        <button class="danger" @click="reset">{{ t('确认恢复') }}</button>
      </footer>
    </ModalDialog>
  </section>
</template>
