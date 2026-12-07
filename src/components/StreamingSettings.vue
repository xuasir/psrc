<script setup lang="ts">
import { useLocale } from '../composables/useLocale'
import { computed, onMounted, ref } from 'vue'
import type { Workbench } from '../composables/useWorkbench'
import PSIcon from './PSIcon.vue'
import ProfileSettings from './ProfileSettings.vue'
import HostPreferences from './HostPreferences.vue'

const { t } = useLocale()
const { workbench: w } = defineProps<{ workbench: Workbench }>()
const { state: s } = w
const query = ref('')

const bitratePresets = [10, 15, 24, 35, 50]
interface SettingsRouteItem {
  id: 'general' | 'video' | 'audioNetwork' | 'profiles' | 'consoles' | 'diagnostics' | 'about'
  title: string
  subtitle: string
  icon: string
  keywords: string
}
interface SettingsRouteGroup {
  title: string
  items: SettingsRouteItem[]
}
const routeGroups: SettingsRouteGroup[] = [
  {
    title: '游玩体验',
    items: [
      { id: 'video', title: '视频与画质', subtitle: '分辨率、码率、编码与增强', icon: 'video', keywords: '帧率 fps hdr p3 锐化 MetalFX 比例 码率' },
      { id: 'audioNetwork', title: '音频与网络', subtitle: '输出设备、麦克风与网络恢复', icon: 'audio', keywords: '音量 静音 设备 缓冲 语音 丢包 fec 纠错 idr' },
    ],
  },
  {
    title: '主机与档案',
    items: [
      { id: 'profiles', title: '配置档案与迁移', subtitle: '多套画质档案与 JSON 导入导出', icon: 'mapping', keywords: '档案 profile 导出 导入 json 备份' },
      { id: 'consoles', title: '主机管理', subtitle: '局域网发现、自动连接与隐藏恢复', icon: 'hosts', keywords: '添加 删除 编辑 局域网 唤醒 隐藏 自动连接' },
    ],
  },
  {
    title: '应用',
    items: [
      { id: 'general', title: '通用', subtitle: '主题、语言、启动页与隐私', icon: 'settings', keywords: '界面 深色 浅色 全屏 直播 隐私 休眠' },
      { id: 'diagnostics', title: '诊断与日志', subtitle: '连接状态与运行日志导出', icon: 'diagnostic', keywords: '导出 日志 错误 统计 网络' },
      { id: 'about', title: '关于 PSRC', subtitle: '版本与协议信息', icon: 'info', keywords: '版本 PlayStation' },
    ],
  },
]

const allRoutes: SettingsRouteItem[] = routeGroups.flatMap(group => group.items)
const filteredGroups = computed(() => {
  const value = query.value.trim().toLowerCase()
  if (!value) return routeGroups
  return routeGroups
    .map(group => ({
      title: group.title,
      items: group.items.filter(route => `${route.title} ${route.subtitle} ${route.keywords} ${t(route.title)} ${t(route.subtitle)} ${t(route.keywords)}`.toLowerCase().includes(value)),
    }))
    .filter(group => group.items.length > 0)
})
const current = computed(() => allRoutes.find(route => route.id === s.settingsRoute) ?? allRoutes[0]!)
const bitrateMbps = computed({
  get: () => Math.round((s.config?.bitrateKbps ?? 24000) / 1000),
  set: value => {
    if (!s.config) return
    s.config.bitrateKbps = Math.max(2, Math.min(100, value)) * 1000
    w.editConfig()
  },
})

onMounted(() => { void w.audioDevices() })

function resolution(event: Event) {
  if (!s.config) return
  const [width, height] = (event.target as HTMLSelectElement).value.split('x').map(Number)
  s.config.width = width!
  s.config.height = height!
  w.editConfig()
}

function lossLimit(event: Event) {
  if (!s.config) return
  const value = (event.target as HTMLSelectElement).value
  s.config.maxReportedLoss = value === 'auto' ? null : Number(value)
  w.editConfig()
}
</script>

<template>
  <section class="page">
    <div class="section-layout">
      <!-- 二级目录：移除重复账号入口，按三大清晰分组组织 -->
      <aside class="section-directory">
        <label class="search-field" style="margin-top: 0">
          <PSIcon name="search" :size="17" />
          <input v-model="query" :aria-label="t('搜索设置')" :placeholder="t('搜索设置')" />
        </label>

        <nav :aria-label="t('设置分类')">
          <template v-for="group in filteredGroups" :key="group.title">
            <div class="directory-group-title">{{ t(group.title) }}</div>
            <button
              v-for="route in group.items"
              :key="route.id"
              class="sidebar-tab"
              :class="{ selected: s.settingsRoute === route.id }"
              :aria-current="s.settingsRoute === route.id ? 'page' : undefined"
              @click="s.settingsRoute = route.id"
            >
              <PSIcon :name="route.icon" :size="17" />
              <span>{{ t(route.title) }}</span>
            </button>
          </template>
        </nav>
        <p v-if="!filteredGroups.length" class="muted" role="status">{{ t('暂无匹配设置。') }}</p>
      </aside>

      <div class="section-detail">
        <div class="detail-title">
          <h2>{{ t(current.title) }}</h2>
          <span v-if="s.autoSaveStatus === 'saving'" class="autosave-pill" role="status">{{ t('正在保存…') }}</span>
          <span v-else-if="s.autoSaveStatus === 'saved'" class="autosave-pill saved" role="status">{{ t('已自动保存') }}</span>
        </div>

        <template v-if="s.settingsRoute === 'video' && s.config">
          <div class="guide-callout" style="margin-top: 0">
            <div class="guide-callout-text">
              <strong>{{ t('当前档案') }} · {{ w.activeProfile.value?.name ?? t('默认') }}</strong>
              <small>{{ t('连接参数在下一次串流生效，显示增强支持串流中实时调整。') }}</small>
            </div>
            <button class="text-button" @click="s.settingsRoute = 'profiles'">{{ t('切换档案') }}</button>
          </div>

          <div class="segmented" style="margin-bottom: 18px" :aria-label="t('视频分档')">
            <button
              :class="{ selected: s.videoTarget === 'local' }"
              :aria-pressed="s.videoTarget === 'local'"
              :disabled="w.active.value || s.busy.has('profile')"
              @click="w.selectVideoTarget('local')"
            >
              {{ t('PS5 本地') }}
            </button>
            <button
              :class="{ selected: s.videoTarget === 'ps5' }"
              :aria-pressed="s.videoTarget === 'ps5'"
              :disabled="w.active.value || s.busy.has('profile')"
              @click="w.selectVideoTarget('ps5')"
            >
              {{ t('PS5 远程') }}
            </button>
            <button
              :class="{ selected: s.videoTarget === 'ps4' }"
              :aria-pressed="s.videoTarget === 'ps4'"
              :disabled="w.active.value || s.busy.has('profile')"
              @click="w.selectVideoTarget('ps4')"
            >
              PS4
            </button>
          </div>

          <fieldset class="settings-list" :disabled="w.active.value">
            <label class="setting-row">
              <span>{{ t('分辨率') }}</span>
              <select :value="`${s.config.width}x${s.config.height}`" @change="resolution">
                <option value="640x360">360p</option>
                <option value="960x540">540p</option>
                <option value="1280x720">720p</option>
                <option value="1920x1080">1080p</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('帧率') }}</span>
              <select v-model.number="s.config.fps" @change="w.editConfig">
                <option :value="30">30 FPS</option>
                <option :value="60">60 FPS</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('视频编码') }}<small>{{ t('HDR 需要主机与显示器共同支持；PS4 仅支持 H.264') }}</small></span>
              <select v-model="s.config.codec" @change="w.editConfig">
                <option value="h264">H.264</option>
                <option v-if="s.videoTarget !== 'ps4'" value="hevc">H.265 / HEVC</option>
                <option v-if="s.videoTarget !== 'ps4' && s.playback?.capabilities?.hdr !== false" value="hevcHdr">H.265 HDR · 10 bit</option>
              </select>
            </label>

            <!-- 码率滑块 + 快捷档位胶囊（对齐 iOS） -->
            <div class="setting-row" style="display: block">
              <div style="display: flex; justify-content: space-between; align-items: center; margin-bottom: 8px">
                <span>{{ t('视频码率') }}</span>
                <strong class="mono" style="color: var(--accent)">{{ bitrateMbps }} Mbps</strong>
              </div>
              <input v-model.number="bitrateMbps" type="range" min="5" max="60" step="1" style="width: 100%; max-width: none" />
              <div class="preset-pills">
                <button
                  v-for="mbps in bitratePresets"
                  :key="mbps"
                  type="button"
                  :class="{ selected: bitrateMbps === mbps }"
                  @click="bitrateMbps = mbps"
                >
                  {{ mbps }}M
                </button>
              </div>
            </div>

            <label class="setting-row">
              <span>{{ t('媒体模式') }}</span>
              <select v-model="s.config.mode" @change="w.editConfig">
                <option value="audioAndVideo">{{ t('画面与声音') }}</option>
                <option value="videoOnly">{{ t('仅画面') }}</option>
                <option value="audioOnly">{{ t('仅声音') }}</option>
              </select>
            </label>
          </fieldset>

          <h3 class="settings-group-title">{{ t('显示与增强') }}</h3>
          <div class="settings-list">
            <label class="setting-row">
              <span>{{ t('画面比例') }}</span>
              <select v-model="s.config.aspect" @change="w.editConfig">
                <option value="fit">{{ t('完整显示') }}</option>
                <option value="fill">{{ t('填满窗口') }}</option>
                <option value="stretch">{{ t('拉伸') }}</option>
                <option value="zoom">{{ t('放大裁切') }}</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('画面处理') }}</span>
              <select v-model="s.config.preset" @change="w.editConfig">
                <option value="fast">{{ t('低延迟') }}</option>
                <option value="balanced">{{ t('均衡') }}</option>
                <option value="highQuality">{{ t('高质量') }}</option>
                <option v-if="s.playback?.capabilities?.metalFx !== false" value="metalFX">MetalFX</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('锐化') }}<small>{{ Math.round(s.config.sharpening * 100) }}%</small></span>
              <input v-model.number="s.config.sharpening" type="range" min="0" max="1" step="0.05" @input="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('Display P3 色域') }}</span>
              <input v-model="s.config.displayP3" type="checkbox" :disabled="s.playback?.capabilities?.wideColor === false" @change="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('HDR 映射至 SDR') }}<small>{{ t('适合 SDR 显示器') }}</small></span>
              <input v-model="s.config.forceSdr" type="checkbox" :disabled="s.playback?.capabilities?.hdr === false" @change="w.editConfig" />
            </label>
          </div>
          <p v-if="w.active.value" class="muted" style="margin-top: 14px">{{ t('串流进行中，连接级参数在结束串流后可修改。') }}</p>
        </template>

        <!-- 2. 音频与网络 -->
        <template v-else-if="s.settingsRoute === 'audioNetwork' && s.config">
          <div class="section-heading">
            <h3>{{ t('音频与麦克风') }}</h3>
            <button type="button" :disabled="s.busy.has('audio-devices')" @click="w.audioDevices">
              <PSIcon name="refresh" :size="15" />{{ t('刷新设备') }}
            </button>
          </div>
          <div class="settings-list">
            <label class="setting-row">
              <span>{{ t('游戏音量') }}<small>{{ Math.round(s.config.volume * 100) }}%</small></span>
              <input v-model.number="s.config.volume" type="range" min="0" max="1" step="0.05" @input="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('静音游戏音频') }}</span>
              <input v-model="s.config.audioMuted" type="checkbox" @change="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('主音频输出设备') }}</span>
              <select v-model="s.config.outputDeviceId" @change="w.editConfig">
                <option :value="null">{{ t('系统默认输出') }}</option>
                <option v-for="device in s.audioDevices.filter(device => device.output && !device.controllerAudio)" :key="device.id" :value="device.id">
                  {{ device.name }}
                </option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('麦克风设备') }}<small>{{ t('手柄麦克风自动优先，以下设备用于普通系统录音') }}</small></span>
              <select v-model="s.config.inputDeviceId" :disabled="s.playback?.capabilities?.microphone === false" @change="w.editConfig">
                <option :value="null">{{ t('系统默认输入') }}</option>
                <option v-for="device in s.audioDevices.filter(device => device.input && !device.controllerAudio)" :key="device.id" :value="device.id">
                  {{ device.name }}
                </option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('音频缓冲') }}<small>5–200 ms</small></span>
              <input v-model.number="s.config.audioBufferMs" type="number" min="5" max="200" @input="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('语音处理') }}<small>{{ t('USB 与蓝牙统一使用软件回声消除和降噪') }}</small></span>
              <input v-model="s.config.voiceProcessing" type="checkbox" :disabled="s.playback?.capabilities?.microphone === false" @change="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('连接后开启麦克风') }}<small>{{ t('首次使用时请求系统录音权限') }}</small></span>
              <input v-model="s.config.startMicUnmuted" type="checkbox" :disabled="s.playback?.capabilities?.microphone === false" @change="w.editConfig" />
            </label>
          </div>

          <h3 class="settings-group-title">{{ t('网络与画面恢复') }}</h3>
          <div class="settings-list">
            <fieldset :disabled="w.active.value" style="display: contents">
              <label class="setting-row">
                <span>{{ t('纠错失败时刷新画面') }}<small>{{ t('丢包后请求主机发送关键帧') }}</small></span>
                <input v-model="s.config.requestIdrOnFecFailure" type="checkbox" @change="w.editConfig" />
              </label>
              <label class="setting-row">
                <span>{{ t('上报丢包率上限') }}<small>{{ t('限制向主机上报的丢包比例') }}</small></span>
                <select :value="s.config.maxReportedLoss ?? 'auto'" @change="lossLimit">
                  <option value="auto">{{ t('按实际丢包率') }}</option>
                  <option :value="0.01">1%</option>
                  <option :value="0.05">5%</option>
                  <option :value="0.1">10%</option>
                  <option :value="0.15">15%</option>
                </select>
              </label>
            </fieldset>
            <label class="setting-row">
              <span>{{ t('丢包提醒阈值') }}<small>{{ t('实际丢包达到此比例时显示提醒（%）') }}</small></span>
              <input v-model.number="s.packetLossWarningPercent" type="number" min="10" max="80" step="5" @input="w.editConfig" />
            </label>
            <label class="setting-row">
              <span>{{ t('显示会话统计') }}<small>{{ t('在会话页显示实时帧率、延迟与丢包信息') }}</small></span>
              <input v-model="s.showStatsOverlay" type="checkbox" @change="w.editConfig" />
            </label>
          </div>
        </template>
        <!-- 3. 配置档案与迁移（独立子页） -->
        <ProfileSettings v-else-if="s.settingsRoute === 'profiles'" :workbench="w" />

        <!-- 4. 全局主机管理 -->
        <template v-else-if="s.settingsRoute === 'consoles'">
          <p v-if="s.discoveryError" class="banner error" role="alert">{{ t(s.discoveryError) }}</p>
          <HostPreferences :workbench="w" />
        </template>

        <!-- 5. 通用 -->
        <template v-else-if="s.settingsRoute === 'general' && s.settings">
          <div class="settings-list">
            <label class="setting-row">
              <span>{{ t('外观主题') }}</span>
              <select v-model="s.settings.theme" @change="w.editSettings">
                <option value="system">{{ t('跟随系统') }}</option>
                <option value="dark">{{ t('深色') }}</option>
                <option value="light">{{ t('浅色') }}</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('界面语言') }}</span>
              <select v-model="s.settings.language" @change="w.editSettings">
                <option value="zh-CN">{{ t('简体中文') }}</option>
                <option value="en-US">English</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('启动页面') }}</span>
              <select v-model="s.settings.startupPage" @change="w.editSettings">
                <option value="hosts">{{ t('主机') }}</option>
                <option value="remote">{{ t('账号') }}</option>
                <option value="controller">{{ t('手柄') }}</option>
                <option value="settings">{{ t('设置') }}</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('主窗口') }}</span>
              <select v-model="s.settings.windowMode" @change="w.editSettings">
                <option value="windowed">{{ t('窗口') }}</option>
                <option value="fullscreen">{{ t('全屏') }}</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('隐私模式') }}<small>{{ t('隐藏账号标识、主机名称、地址与备注') }}</small></span>
              <input v-model="s.settings.streamerMode" type="checkbox" @change="w.editSettings" />
            </label>
            <label class="setting-row">
              <span>{{ t('串流时保持屏幕唤醒') }}<small>{{ t('播放期间保持屏幕与系统运行') }}</small></span>
              <input v-model="s.settings.keepScreenAwake" type="checkbox" :disabled="s.playback?.supported === false" @change="w.editSettings" />
            </label>
            <label class="setting-row">
              <span>{{ t('结束串流时') }}<small>{{ t('用于结束按钮、播放窗口关闭和应用退出') }}</small></span>
              <select v-model="s.settings.disconnectAction" @change="w.editSettings">
                <option value="none">{{ t('主机继续运行') }}</option>
                <option value="sleepConsole">{{ t('休眠主机') }}</option>
                <option value="askEveryTime">{{ t('每次询问') }}</option>
              </select>
            </label>
            <label class="setting-row">
              <span>{{ t('播放窗口最小化时') }}</span>
              <select v-model="s.settings.suspendAction" @change="w.editSettings">
                <option value="pauseOnly">{{ t('暂停，恢复窗口后重新连接') }}</option>
                <option value="disconnect">{{ t('结束串流') }}</option>
                <option value="disconnectAndSleep">{{ t('结束并休眠主机') }}</option>
              </select>
            </label>
          </div>
        </template>

        <!-- 6. 诊断与日志 -->
        <template v-else-if="s.settingsRoute === 'diagnostics'">
          <div class="card">
            <h3>{{ t('连接状态') }}</h3>
            <dl class="facts">
              <div>
                <dt>{{ t('串流') }}</dt>
                <dd>{{ t(w.playbackLabel.value) }}</dd>
              </div>
              <div>
                <dt>PSN</dt>
                <dd>{{ s.account?.signedIn ? t('已授权') : t('未登录') }}</dd>
              </div>
              <div>
                <dt>{{ t('局域网发现') }}</dt>
                <dd>{{ s.discovery.running ? t('运行中') : t('已停止') }}</dd>
              </div>
            </dl>
            <button v-if="s.playback?.hostId" @click="s.page = 'player'">{{ t('查看串流统计') }}</button>
          </div>
          <div class="card">
            <h3>{{ t('运行日志') }}</h3>
            <p class="muted">{{ t('连接阶段、播放统计和操作结果持续写入运行日志。') }}</p>
            <p v-if="s.runtimeLogs && !s.settings?.streamerMode" class="muted mono">{{ s.runtimeLogs.directory }}</p>
            <div class="management-actions">
              <button :disabled="s.busy.has('runtime-logs')" @click="w.openLogs">{{ t('打开日志目录') }}</button>
              <button :disabled="s.busy.has('diagnostics')" @click="w.exportDiagnostics">{{ t('导出诊断快照') }}</button>
            </div>
          </div>
        </template>

        <!-- 7. 关于 -->
        <div v-else-if="s.settingsRoute === 'about'" class="card about-card">
          <PSIcon name="controller" :size="40" />
          <h1>PSRC</h1>
          <p class="muted">PlayStation Remote Play</p>
          <dl class="facts">
            <div>
              <dt>{{ t('应用版本') }}</dt>
              <dd>{{ s.version || '—' }}</dd>
            </div>
            <div>
              <dt>{{ t('本地连接') }}</dt>
              <dd>PlayStation 4 / PlayStation 5</dd>
            </div>
            <div>
              <dt>{{ t('异地连接') }}</dt>
              <dd>{{ t('PSN · 远程 PS5 / 主 PS4') }}</dd>
            </div>
          </dl>
        </div>

        <div v-else class="empty card">
          <p class="muted">{{ t('正在读取设置。') }}</p>
          <button :disabled="s.busy.has('refresh')" @click="w.refresh">{{ t('重新读取') }}</button>
        </div>
      </div>
    </div>
  </section>
</template>
