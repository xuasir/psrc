<script setup lang="ts">
import { onBeforeUnmount, onMounted } from 'vue'
import type { Workbench } from '../composables/useWorkbench'
import { useAddHost } from '../composables/useAddHost'
import { useLocale } from '../composables/useLocale'
import ModalDialog from './ModalDialog.vue'
import HostSummary from './HostSummary.vue'
import PSIcon from './PSIcon.vue'

const { workbench: w } = defineProps<{ workbench: Workbench }>()
const s = w.state
const f = useAddHost(w)
const { a } = f
const { t } = useLocale()

const steps = ['发现与选择', '配对与准备', '开始游玩']
const remoteStages = {
  opening: '建立 PSN 会话',
  connecting: '准备远程连接',
  registering: '交换配对凭据',
  cleaning: '清理远程资源',
  completed: '配对已完成',
  failed: '配对失败',
  cancelled: '配对已取消',
}

function handleEscape(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open]')) return
  event.preventDefault()
  f.requestClose()
}
onMounted(() => window.addEventListener('keydown', handleEscape))
onBeforeUnmount(() => window.removeEventListener('keydown', handleEscape))

function candidateCapability(item: { hasLan: boolean; hasPsn: boolean; alreadySaved: boolean; remotePlayEnabled: boolean | null }) {
  if (item.alreadySaved) return t('已添加 · 点击查看详情')
  if (item.hasLan && item.hasPsn) return t('局域网 + PSN · 支持配对码或自动配对')
  if (item.hasLan) return t('局域网可达 · 支持 8 位配对码')
  if (item.remotePlayEnabled === false) return t('PSN 已识别 · 请先在主机开启远程游玩')
  return t('PSN 已识别 · 支持自动配对或填地址配对')
}

async function openCandidate(item: { host: { id: string }; alreadySaved: boolean }) {
  if (item.alreadySaved) {
    await f.close()
    await w.openHostDetail(item.host.id)
    return
  }
  await f.select(item.host as never)
}
</script>

<template>
  <section class="page subpage">
    <header class="subpage-header">
      <button class="subpage-back" @click="f.requestClose">
        <PSIcon name="back" :size="18" />{{ t('主机') }}
      </button>
      <h1>{{ t(s.addHostRePair ? '重新配对' : '添加主机') }}</h1>
      <button
        v-if="a.step === 1 && a.mode === 'automatic'"
        class="icon-button"
        :title="t('刷新数据')"
        :aria-label="t('刷新数据')"
        :disabled="f.busy.value || s.busy.has('discovery') || s.busy.has('devices')"
        @click="w.refreshDiscovery"
      >
        <PSIcon name="refresh" />
      </button>
      <span v-else style="width: 40px" />
    </header>

    <ol class="add-host-steps" :aria-label="t('添加步骤')">
      <li
        v-for="(step, index) in steps"
        :key="step"
        :class="{ current: a.step === index + 1, done: a.step > index + 1 }"
        :aria-current="a.step === index + 1 ? 'step' : undefined"
      >
        <span>{{ a.step > index + 1 ? '✓' : index + 1 }}</span>
        {{ t(step) }}
      </li>
    </ol>

    <div class="add-host-body">
      <!-- 第 1 步：发现与选择主机（局域网 + PSN 平行不阻塞，同机合并呈现） -->
      <template v-if="a.step === 1">
        <div class="segmented" :aria-label="t('选择主机')">
          <button
            :class="{ selected: a.mode === 'automatic' }"
            :aria-pressed="a.mode === 'automatic'"
            :disabled="f.busy.value"
            @click="a.mode = 'automatic'"
          >
            {{ t('查找主机') }}
          </button>
          <button
            :class="{ selected: a.mode === 'manual' }"
            :aria-pressed="a.mode === 'manual'"
            :disabled="f.busy.value"
            @click="a.mode = 'manual'"
          >
            {{ t('手动输入') }}
          </button>
        </div>

        <template v-if="a.mode === 'automatic'">
          <!-- 双渠道平行状态胶囊条：登录 PSN 与否均不阻塞局域网发现 -->
          <div class="channel-strip">
            <div class="channel-pill">
              <div class="channel-pill-meta">
                <strong>
                  <i class="status-dot" :class="{ idle: !s.discovery.running && !f.lan.value.length }" />
                  {{ t('局域网发现') }}
                </strong>
                <small v-if="s.discoveryError" class="danger-text">{{ t(s.discoveryError) }}</small>
                <small v-else-if="s.busy.has('discovery')">{{ t('正在扫描同一网络…') }}</small>
                <small v-else-if="f.lan.value.length">{{ t('已发现 {count} 台局域网主机').replace('{count}', String(f.lan.value.length)) }}</small>
                <small v-else>{{ t('无需登录即可发现局域网主机') }}</small>
              </div>
              <button
                class="text-button"
                :disabled="f.busy.value || s.busy.has('discovery')"
                @click="w.refreshDiscovery"
              >
                {{ t(s.discoveryError ? '重试' : '扫描') }}
              </button>
            </div>

            <div class="channel-pill">
              <div class="channel-pill-meta">
                <strong>
                  <i class="status-dot" :class="{ idle: !s.account?.signedIn }" />
                  {{ t('PSN 账号发现') }}
                </strong>
                <small v-if="s.account?.authorizing">{{ t('请在登录窗口完成授权…') }}</small>
                <small v-else-if="s.account?.error" class="danger-text">{{ t(s.account.error) }}</small>
                <small v-else-if="s.account?.signedIn">
                  {{ s.settings?.streamerMode ? t('PlayStation 用户') : s.account.onlineId || t('已授权') }}
                  · {{ t('已识别 {count} 台').replace('{count}', String(f.psn.value.length)) }}
                </small>
                <small v-else>{{ t('可选：查找云端 PS5 并免填 Account-ID') }}</small>
              </div>
              <button
                v-if="s.account?.authorizing"
                class="text-button"
                :disabled="s.busy.has('account')"
                @click="w.cancelLogin"
              >
                {{ t('取消') }}
              </button>
              <button
                v-else-if="!s.account?.signedIn"
                class="text-button"
                :disabled="s.busy.has('account') || f.busy.value"
                @click="w.login"
              >
                {{ t('登录 PSN') }}
              </button>
              <button
                v-else
                class="text-button"
                :disabled="s.busy.has('devices') || f.busy.value"
                @click="w.refreshDevices"
              >
                {{ t(s.busy.has('devices') ? '查询中…' : '刷新') }}
              </button>
            </div>
          </div>

          <div v-if="f.unifiedCandidates.value.length" class="candidate-list">
            <button
              v-for="item in f.unifiedCandidates.value"
              :key="item.host.id"
              class="candidate-card"
              :disabled="f.busy.value"
              @click="openCandidate(item)"
            >
              <div class="candidate-meta">
                <HostSummary :host="item.host" :private-mode="s.settings?.streamerMode" show-address />
                <div class="candidate-tags">
                  <span v-if="item.hasLan" class="badge" data-state="ready">{{ t('局域网可达') }}</span>
                  <span v-if="item.hasPsn" class="badge">{{ t('PSN 已识别') }}</span>
                  <span class="muted">{{ candidateCapability(item) }}</span>
                </div>
              </div>
              <PSIcon name="chevron" :size="18" />
            </button>
          </div>

          <div v-else class="card empty">
            <h3>{{ t(s.busy.has('discovery') || s.busy.has('devices') ? '正在搜索主机…' : '暂未发现新主机') }}</h3>
            <p class="muted">{{ t('确认主机已开机或处于联网待机状态，或手动输入 IP / 域名。') }}</p>
            <div class="management-actions" style="justify-content: center; margin-top: 16px">
              <button :disabled="s.busy.has('discovery') || s.busy.has('devices')" @click="w.refreshDiscovery">
                <PSIcon name="refresh" :size="16" />{{ t('重新查找') }}
              </button>
              <button class="primary" @click="a.mode = 'manual'">{{ t('手动输入主机地址') }}</button>
            </div>
          </div>
          <div v-if="f.unifiedCandidates.value.length" class="settings-list">
            <button class="route-row" @click="a.mode = 'manual'">
              <PSIcon name="network" />
              <span>
                <strong>{{ t('手动输入主机地址') }}</strong>
                <small>{{ t('支持局域网 IP、公网地址、主机名与 VPN') }}</small>
              </span>
              <PSIcon name="chevron" :size="16" />
            </button>
          </div>
        </template>
        <form v-else class="card add-host-form" @submit.prevent="f.nextManual">
          <fieldset :disabled="f.busy.value" class="add-host-form">
            <label>
              {{ t('主机地址') }}
              <input
                v-model="a.address"
                required
                :placeholder="s.settings?.streamerMode ? t('主机地址') : '192.168.1.10'"
                spellcheck="false"
                autofocus
              />
            </label>
            <label>
              {{ t('主机名称') }}
              <input v-model="a.name" maxlength="100" :placeholder="t('可选，默认按型号命名')" />
            </label>
            <label>
              {{ t('主机型号') }}
              <select v-model="a.platform">
                <option value="ps5">PlayStation 5</option>
                <option value="ps4">PlayStation 4</option>
              </select>
            </label>
          </fieldset>
          <p class="muted">{{ t('支持 IP、主机名和 VPN 地址。若已有配对主机，可在下一步直接关联并复用凭据。') }}</p>
          <div class="subpage-footer" style="margin-top: 6px">
            <button type="button" :disabled="f.busy.value" @click="a.mode = 'automatic'">{{ t('返回自动查找') }}</button>
            <button class="primary" :disabled="!a.address.trim() || f.busy.value">
              {{ t(f.busy.value ? '验证中…' : '验证并继续') }}
            </button>
          </div>
        </form>
      </template>

      <!-- 第 2 步：配对与准备（四象限情境自适应引导） -->
      <template v-else-if="a.step === 2 && a.target">
        <div class="card" style="display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 16px 20px">
          <HostSummary :host="a.target" :private-mode="s.settings?.streamerMode" show-address />
          <button class="text-button" :disabled="f.busy.value" @click="f.chooseAgain">{{ t('换一台') }}</button>
        </div>

        <div v-if="f.alreadyPaired.value" class="card">
          <h3>{{ t('主机已完成配对') }}</h3>
          <p class="muted">{{ t('已检测到有效配对凭据，直接保存即可开始游玩。') }}</p>
        </div>

        <template v-else>
          <!-- 情境 D：存在同型号已配对主机时提供复用凭据分流 -->
          <div v-if="f.eligible.value.length && !s.addHostRePair" class="card">
            <label>
              {{ t('关联已有主机（可选）') }}
              <select v-model="a.associateWith" :disabled="f.busy.value">
                <option value="">{{ t('作为新主机配对') }}</option>
                <option v-for="host in f.eligible.value" :key="host.id" :value="host.id">
                  {{ t('关联至') }} · {{ s.settings?.streamerMode ? t('我的 PlayStation') : host.name }}
                </option>
              </select>
            </label>
            <p class="muted" style="margin: 8px 0 0">{{ t('为同一台主机追加公网或 VPN 地址时，关联后直接复用已有凭据，无需重新配对。') }}</p>
          </div>

          <template v-if="!a.associateWith">
            <!-- 同时具备直连与 PSN 自动配对能力时，平行提供清晰分段切换 -->
            <div v-if="f.offersRemote.value && a.target.address" class="segmented" :aria-label="t('配对方式')">
              <button
                :class="{ selected: a.method === 'code' }"
                :aria-pressed="a.method === 'code'"
                :disabled="f.busy.value"
                @click="a.method = 'code'"
              >
                {{ t('8 位配对码（推荐）') }}
              </button>
              <button
                :class="{ selected: a.method === 'remote' }"
                :aria-pressed="a.method === 'remote'"
                :disabled="f.busy.value"
                @click="a.method = 'remote'"
              >
                {{ t('自动远程配对') }}
              </button>
            </div>

            <!-- 自动远程配对分支 -->
            <div v-if="a.method === 'remote' && f.offersRemote.value" class="card">
              <h3>{{ t('PSN 自动远程配对') }}</h3>
              <p class="muted">{{ t('通过当前 PSN 账号交换配对凭据。主机需开启「远程游玩」及「待机保持联网」。') }}</p>
              <div v-if="f.remoteBlocker.value" class="guide-callout">
                <div class="guide-callout-text">
                  <strong>{{ t('前置条件未满足') }}</strong>
                  <small>{{ t(f.remoteBlocker.value) }}</small>
                </div>
                <button
                  v-if="!s.account?.signedIn"
                  class="primary"
                  :disabled="s.busy.has('account') || f.busy.value"
                  @click="w.login"
                >
                  {{ t('登录 PSN') }}
                </button>
                <button
                  v-else
                  :disabled="s.busy.has('devices') || f.busy.value"
                  @click="w.refreshDevices"
                >
                  {{ t('重新查询') }}
                </button>
              </div>
              <div v-if="!a.target.address" class="guide-callout" style="margin-top: 16px">
                <div class="guide-callout-text">
                  <strong>{{ t('也可以改用 8 位配对码') }}</strong>
                  <small>{{ t('若自动远程配对受网络限制，填写主机局域网、公网或 VPN 地址即可用配对码直连配对。') }}</small>
                </div>
                <button :disabled="f.busy.value" @click="a.method = 'code'">{{ t('填写地址') }}</button>
              </div>
            </div>

            <!-- 8 位配对码分支（具备直连地址） -->
            <div v-else-if="a.target.address" class="card add-host-form">
              <h3>{{ t('使用 8 位配对码配对') }}</h3>
              <p class="muted">{{ t('在主机打开「设置 → 系统 → 远程游玩 → 关联设备」，输入屏幕显示的 8 位数字。') }}</p>

              <!-- 情境 A/B：账号身份双轨自然引导（登录 PSN 自动填入 vs 不登录手动填写） -->
              <div v-if="s.account?.signedIn && a.globalIdentity && s.pairing.account" class="guide-callout">
                <div class="guide-callout-text">
                  <strong>
                    <i class="status-dot" />
                    {{ t('已自动填入 PSN 账号身份') }} · {{ s.settings?.streamerMode ? t('PlayStation 用户') : s.account.onlineId || t('PlayStation 用户') }}
                  </strong>
                  <small>{{ t('已自动匹配主机的 Account-ID，只需在下方输入 8 位配对码即可。') }}</small>
                </div>
                <button type="button" class="text-button" :disabled="f.busy.value" @click="a.globalIdentity = false">
                  {{ t('改为手动填写') }}
                </button>
              </div>
              <template v-else>
                <div v-if="!s.account?.signedIn" class="guide-callout">
                  <div class="guide-callout-text">
                    <strong>{{ t('登录 PSN 自动填入身份（推荐）') }}</strong>
                    <small>{{ t('无需手动查询 8 字节 Base64 Account-ID；也可以不登录直接在下方手动填写。') }}</small>
                  </div>
                  <button
                    v-if="!s.account?.authorizing"
                    type="button"
                    :disabled="s.busy.has('account') || f.busy.value"
                    @click="w.login"
                  >
                    {{ t('登录 PSN') }}
                  </button>
                  <button
                    v-else
                    type="button"
                    class="text-button"
                    :disabled="s.busy.has('account')"
                    @click="w.cancelLogin"
                  >
                    {{ t('取消登录') }}
                  </button>
                </div>
                <div v-else class="management-actions">
                  <button type="button" class="text-button" :disabled="f.busy.value" @click="a.globalIdentity = true">
                    {{ t('使用已登录的 PSN 身份') }}
                  </button>
                </div>
              </template>

              <fieldset :disabled="f.busy.value" class="add-host-form">
                <label v-if="a.target.platform === 'ps4'">
                  {{ t('主机系统版本') }}
                  <select v-model="s.pairing.input.profile">
                    <option value="ps4V10">{{ t('PS4 8.0 及以上') }}</option>
                    <option value="ps4V9">PS4 7.x</option>
                    <option value="ps4V8">{{ t('PS4 早期固件') }}</option>
                  </select>
                </label>

                <label v-if="!(s.account?.signedIn && a.globalIdentity && s.pairing.account)">
                  {{ f.usesOnlineId.value ? 'PSN Online-ID' : 'PSN Account-ID（Base64）' }}
                  <input
                    v-model="s.pairing.account"
                    autocomplete="off"
                    spellcheck="false"
                    :placeholder="f.usesOnlineId.value ? 'Online-ID' : t('粘贴 8 字节 Base64 Account-ID')"
                  />
                  <small class="muted">{{ t('请确保与主机当前登录的是同一个 PSN 账号。') }}</small>
                </label>

                <label>
                  {{ t('8 位配对码') }}
                  <input
                    v-model="s.pairing.pin"
                    class="pin-input"
                    inputmode="numeric"
                    maxlength="12"
                    autocomplete="off"
                    placeholder="00000000"
                  />
                </label>
              </fieldset>
            </div>

            <!-- 情境 C 退路：仅 PSN 发现但改用地址配对 -->
            <form v-else class="card add-host-form" @submit.prevent="f.useAddress">
              <h3>{{ t('填写主机直连地址') }}</h3>
              <p class="muted">{{ t('输入主机的局域网、公网或 VPN 地址，即可使用 8 位配对码完成配对。') }}</p>
              <label>
                {{ t('主机地址') }}
                <input v-model="a.address" required spellcheck="false" placeholder="192.168.1.10" :disabled="f.busy.value" />
              </label>
              <div class="management-actions">
                <button class="primary" :disabled="!a.address.trim() || f.busy.value">{{ t('使用此地址配对') }}</button>
                <button v-if="f.offersRemote.value" type="button" :disabled="f.busy.value" @click="a.method = 'remote'">
                  {{ t('返回自动远程配对') }}
                </button>
              </div>
            </form>
          </template>
        </template>

        <div v-if="f.busy.value" class="banner notice" role="status">
          <span>
            {{ a.method === 'remote' && s.remotePairing?.hostId === a.target.id
              ? t(remoteStages[s.remotePairing.stage])
              : t('正在与主机交换配对凭据…') }}
          </span>
        </div>

        <div v-if="a.error || s.error" class="banner error" role="alert">
          <span>{{ t(a.error || s.error) }}</span>
          <button
            v-if="a.method === 'remote' && a.target.address"
            class="text-button"
            style="font-size: 12px"
            @click="a.method = 'code'; a.error = ''; s.error = ''"
          >
            {{ t('改用 8 位配对码') }}
          </button>
        </div>

        <footer class="subpage-footer">
          <template v-if="f.busy.value">
            <button
              v-if="s.busy.has('pair') || s.busy.has('remote-pair')"
              :disabled="s.busy.has('cancel-pair') || s.busy.has('cancel-remote-pair')"
              @click="f.cancelPairing"
            >
              {{ t('取消配对') }}
            </button>
            <button v-else disabled>{{ t('正在处理…') }}</button>
          </template>
          <template v-else>
            <button
              v-if="!f.alreadyPaired.value && !a.associateWith && !s.addHostRePair"
              @click="f.save"
            >
              {{ t('先保存，稍后配对') }}
            </button>
            <button v-if="f.alreadyPaired.value || a.associateWith" class="primary" @click="f.save">
              {{ t('保存主机') }}
            </button>
            <button
              v-else
              class="primary"
              :disabled="a.method === 'remote' && f.offersRemote.value ? !!f.remoteBlocker.value : !a.target?.address || !f.inputValid.value"
              @click="f.pair"
            >
              {{ t(a.error || s.error ? '重试配对' : a.method === 'remote' && f.offersRemote.value ? '开始自动配对' : '配对并保存') }}
            </button>
          </template>
        </footer>
      </template>

      <!-- 第 3 步：完成 → 直接衔接游玩 -->
      <template v-else-if="a.step === 3 && a.target">
        <div class="card">
          <div class="add-host-complete">
            <PSIcon name="check" :size="36" />
            <h2>{{ t(a.target.registrationRecord ? '主机已准备就绪' : '主机已保存（待配对）') }}</h2>
          </div>
          <HostSummary :host="a.target" :private-mode="s.settings?.streamerMode" show-address />
          <p class="muted" style="margin-top: 14px">
            {{ t(a.target.registrationRecord
              ? '已完成配对并安全保存凭据，现在即可开始串流游玩，或前往主机详情微调连接方式。'
              : '主机已加入列表，待连接到主机所在网络或在详情页完成配对后即可开始游玩。') }}
          </p>
          <footer class="subpage-footer">
            <button @click="f.close">{{ t('返回主机列表') }}</button>
            <button @click="f.openHost">{{ t('查看主机详情') }}</button>
            <button v-if="a.target.registrationRecord" class="primary" @click="f.playNow">
              <PSIcon name="play" :size="16" />{{ t('立即开始游玩') }}
            </button>
          </footer>
        </div>
      </template>
    </div>

    <!-- 仅退出草稿/取消进行中任务时使用轻量确认框 -->
    <ModalDialog v-if="a.confirmsExit" :title="t('退出添加主机？')" @close="a.confirmsExit = false">
      <h2>{{ t('退出添加主机？') }}</h2>
      <p class="muted">{{ t('退出后将清理当前未保存草稿并取消正在进行的配对，已完成保存的主机不受影响。') }}</p>
      <footer>
        <button @click="a.confirmsExit = false">{{ t('继续添加') }}</button>
        <button class="danger" @click="f.close">{{ t('退出添加') }}</button>
      </footer>
    </ModalDialog>
  </section>
</template>
