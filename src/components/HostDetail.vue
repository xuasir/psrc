<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { Workbench } from '../composables/useWorkbench'
import { useLocale } from '../composables/useLocale'
import { rpc } from '../services/rpc'
import ModalDialog from './ModalDialog.vue'
import PSIcon from './PSIcon.vue'
import ps5 from '../assets/products/PS5Product.png'
import ps4 from '../assets/products/PS4Product.png'

const { workbench: w } = defineProps<{ workbench: Workbench }>()
const s = w.state
const { t } = useLocale()

const confirmsDelete = ref(false)
const newAddress = ref('')
const pinSaved = ref(false)
const pinInput = ref('')

const addresses = computed(() => [
  ...new Set(
    [s.selected?.address, ...(s.hostPreferences[s.selected?.id ?? '']?.directAddresses ?? [])]
      .filter((address): address is string => !!address)
  ),
])
const blocked = computed(() => w.active.value || w.remotePairingActive.value || s.busy.has('connect') || s.busy.has('pair') || !!s.wakingHostId)
const primaryLabel = computed(() =>
  s.wakingHostId ? '等待主机就绪…'
  : s.busy.has('connect') ? '正在连接…'
  : !s.selected?.registrationRecord ? '完成配对'
  : s.route === 'psn' && !s.account?.signedIn ? '登录 PSN'
  : s.route === 'direct' && s.selected?.state === 'standby' ? '唤醒并连接'
  : '开始游玩'
)

watch(() => s.hostSubpage, async subpage => {
  if (subpage === 'pin' && s.selected) {
    pinInput.value = ''
    await w.perform('host-pin', async () => {
      pinSaved.value = (await rpc.hosts.getPinStatus({ hostId: s.selected!.id })).saved
    })
  }
})

async function connect() {
  if (!s.selected) return
  if (!s.selected.registrationRecord) { w.openAddHost(s.selected.id); return }
  await w.startHost(s.selected.id, s.route)
}

async function addAddress() {
  if (!newAddress.value.trim()) return
  if (await w.addDirectAddress(newAddress.value)) newAddress.value = ''
}

async function savePin(clear = false) {
  if (!s.selected) return
  const hostId = s.selected.id
  await w.perform('host-pin', async () => {
    pinSaved.value = (clear
      ? await rpc.hosts.clearPin({ hostId })
      : await rpc.hosts.savePin({ hostId, pin: pinInput.value })).saved
    pinInput.value = ''
    s.notice = clear ? '登录 PIN 已清除' : '登录 PIN 已存入系统凭据库'
    w.closeHostSubpage()
  })
}

async function hideCurrent() {
  if (!s.selected) return
  await w.updateHostPreferences(s.selected.id, { hidden: true })
  if (!s.error) s.hostDetailOpen = false
}

async function remove() {
  await w.deleteHost()
  if (!s.error) confirmsDelete.value = false
}
</script>

<template>
  <!-- 子页 1：编辑主机名称与备注（替代旧全局弹窗） -->
  <section v-if="s.selected && s.hostSubpage === 'edit'" class="page subpage">
    <header class="subpage-header">
      <button class="subpage-back" :disabled="s.busy.has('manual')" @click="w.closeHostSubpage">
        <PSIcon name="back" :size="18" />{{ t('主机详情') }}
      </button>
      <h1>{{ t('编辑主机信息') }}</h1>
      <span style="width: 40px" />
    </header>
    <form class="card add-host-form" @submit.prevent="w.saveManual">
      <fieldset :disabled="s.busy.has('manual')" class="add-host-form">
        <label>
          {{ t('主机名称') }}
          <input v-model="s.manual.name" required maxlength="100" :placeholder="t('客厅 PS5')" autofocus />
        </label>
        <label>
          {{ t('主机型号') }}
          <select v-model="s.manual.platform">
            <option value="ps5">PlayStation 5</option>
            <option value="ps4">PlayStation 4</option>
          </select>
        </label>
        <label>
          {{ t('备注') }}
          <textarea v-model="s.manual.note" rows="3" maxlength="1000" :placeholder="t('可选，记录摆放位置或网络说明')" />
        </label>
      </fieldset>
      <footer class="subpage-footer">
        <button type="button" :disabled="s.busy.has('manual')" @click="w.closeHostSubpage">{{ t('取消') }}</button>
        <button class="primary" :disabled="s.busy.has('manual')">{{ t(s.busy.has('manual') ? '保存中…' : '保存更改') }}</button>
      </footer>
    </form>
  </section>

  <!-- 子页 2：连接地址管理 -->
  <section v-else-if="s.selected && s.hostSubpage === 'addresses'" class="page subpage">
    <header class="subpage-header">
      <button class="subpage-back" :disabled="s.busy.has('host-address')" @click="w.closeHostSubpage">
        <PSIcon name="back" :size="18" />{{ t('主机详情') }}
      </button>
      <h1>{{ t('连接地址管理') }}</h1>
      <span style="width: 40px" />
    </header>

    <h3 class="settings-group-title" style="margin-top: 0">{{ t('已保存直连地址') }}</h3>
    <div v-if="addresses.length" class="settings-list" style="margin-bottom: 20px">
      <div
        v-for="(address, index) in addresses"
        :key="address"
        class="address-row"
        :class="{ selected: s.selected.address === address }"
      >
        <button
          type="button"
          class="route-row"
          :disabled="blocked || s.busy.has('host-address')"
          @click="w.selectDirectAddress(address)"
        >
          <PSIcon name="network" />
          <span>
            <strong class="mono">{{ s.settings?.streamerMode ? `${t('地址')} ${index + 1}` : address }}</strong>
            <small>{{ s.selected.address === address ? t('当前默认直连地址') : t('点击设为默认直连地址') }}</small>
          </span>
          <PSIcon v-if="s.selected.address === address" name="check" :size="16" />
        </button>
        <button
          type="button"
          class="icon-button danger-text"
          :title="t('移除地址')"
          :aria-label="t('移除地址')"
          :disabled="blocked || s.busy.has('host-address')"
          @click="w.removeDirectAddress(address)"
        >
          <PSIcon name="close" :size="15" />
        </button>
      </div>
    </div>
    <p v-else class="muted" style="margin-bottom: 20px">{{ t('尚未配置局域网、公网或 VPN 直连地址。') }}</p>

    <form class="card add-host-form" @submit.prevent="addAddress">
      <h3>{{ t('添加新直连地址') }}</h3>
      <label>
        {{ t('主机地址') }}
        <input
          v-model="newAddress"
          required
          spellcheck="false"
          :placeholder="s.settings?.streamerMode ? t('主机地址') : '192.168.1.10 或公网域名'"
          :disabled="blocked || s.busy.has('host-address')"
        />
      </label>
      <p class="muted">{{ t('支持局域网 IP、公网域名或 VPN 地址，新地址复用该主机已有配对凭据。') }}</p>
      <footer class="subpage-footer" style="margin-top: 6px">
        <button class="primary" :disabled="!newAddress.trim() || blocked || s.busy.has('host-address')">
          {{ t(s.busy.has('host-address') ? '验证中…' : '验证并添加地址') }}
        </button>
      </footer>
    </form>
  </section>

  <!-- 子页 3：主机登录 PIN 管理（替代旧 PIN 弹窗） -->
  <section v-else-if="s.selected && s.hostSubpage === 'pin'" class="page subpage">
    <header class="subpage-header">
      <button class="subpage-back" :disabled="s.busy.has('host-pin')" @click="w.closeHostSubpage">
        <PSIcon name="back" :size="18" />{{ t('主机详情') }}
      </button>
      <h1>{{ t('主机登录 PIN') }}</h1>
      <span style="width: 40px" />
    </header>

    <form class="card add-host-form" @submit.prevent="savePin(false)">
      <p class="muted">
        {{ pinSaved
          ? t('当前主机已安全保存登录 PIN。输入新的 4 位数字即可替换，或在下方清除。')
          : t('若主机账号设置了 4 位登录密码，保存后会在连接请求时自动提交一次。') }}
      </p>
      <label>
        {{ t('4 位登录 PIN') }}
        <input
          v-model="pinInput"
          class="pin-input"
          type="password"
          inputmode="numeric"
          pattern="[0-9]{4}"
          maxlength="4"
          autocomplete="off"
          required
          autofocus
          placeholder="••••"
        />
      </label>
      <footer class="subpage-footer">
        <button v-if="pinSaved" type="button" class="danger" :disabled="s.busy.has('host-pin')" @click="savePin(true)">
          {{ t('清除已保存 PIN') }}
        </button>
        <button class="primary" :disabled="pinInput.length !== 4 || s.busy.has('host-pin')">
          {{ t('保存 PIN') }}
        </button>
      </footer>
    </form>
  </section>

  <!-- 主机详情主页 -->
  <section v-else-if="s.selected" class="page subpage">
    <header class="subpage-header">
      <button class="subpage-back" @click="s.hostDetailOpen = false">
        <PSIcon name="back" :size="18" />{{ t('主机') }}
      </button>
      <h1>{{ s.settings?.streamerMode ? t('我的 PlayStation') : s.selected.name }}</h1>
      <span style="width: 40px" />
    </header>

    <article class="host-hero card console-detail-hero">
      <div class="hero-content">
        <div class="hero-kicker">
          <span class="eyebrow">{{ s.selected.platform === 'ps4' ? 'PLAYSTATION 4' : 'PLAYSTATION 5' }}</span>
          <span class="badge" :data-state="s.selected.state">
            {{ s.selected.registrationRecord ? t(w.hostLabels[s.selected.state]) : t('待配对') }}
          </span>
        </div>
        <h1>{{ s.settings?.streamerMode ? t('我的 PlayStation') : s.selected.name }}</h1>
        <p class="muted">{{ t(w.connectionHint.value) }}</p>

        <div v-if="s.selected.address" class="segmented detail-route" :aria-label="t('连接方式')">
          <button
            :class="{ selected: s.route === 'direct' }"
            :aria-pressed="s.route === 'direct'"
            :disabled="blocked"
            @click="s.route = 'direct'"
          >
            {{ t('地址直连') }}
          </button>
          <button
            :class="{ selected: s.route === 'psn' }"
            :aria-pressed="s.route === 'psn'"
            :disabled="blocked"
            @click="s.route = 'psn'"
          >
            {{ t('PSN 异地连接') }}
          </button>
        </div>

        <div class="hero-actions">
          <button class="primary" :disabled="blocked || s.busy.has('host-address')" @click="connect">
            <PSIcon name="play" :size="17" />{{ t(primaryLabel) }}
          </button>
          <button v-if="s.wakingHostId" @click="w.cancelWake">{{ t('取消等待') }}</button>
          <button v-if="w.active.value" @click="s.page = 'player'">{{ t('返回串流会话') }}</button>
        </div>
      </div>
      <div class="hero-art">
        <img :src="s.selected.platform === 'ps4' ? ps4 : ps5" alt="" />
      </div>
    </article>

    <!-- 状态与异地准备只读事实卡 -->
    <div class="card">
      <h3>{{ t('连接与准备状态') }}</h3>
      <dl class="facts">
        <div>
          <dt>{{ t('配对状态') }}</dt>
          <dd>{{ t(s.selected.registrationRecord ? '已配对' : '待配对') }}</dd>
        </div>
        <div>
          <dt>{{ t('主直连地址') }}</dt>
          <dd class="mono">{{ s.settings?.streamerMode ? t('地址已隐藏') : s.selected.address || t('未配置（仅 PSN 路径）') }}</dd>
        </div>
        <div>
          <dt>{{ t('PSN 授权') }}</dt>
          <dd>{{ s.account?.signedIn ? (s.settings?.streamerMode ? t('已授权') : s.account.onlineId || t('已授权')) : t('未登录（仅异地连接需要）') }}</dd>
        </div>
        <div>
          <dt>{{ t('最近连接') }}</dt>
          <dd>{{ s.selected.lastConnectedAt ? new Date(s.selected.lastConnectedAt).toLocaleString() : t('等待首次连接') }}</dd>
        </div>
      </dl>
      <p v-if="s.selected.note && !s.settings?.streamerMode" class="muted" style="margin-bottom: 0">{{ s.selected.note }}</p>
    </div>

    <!-- 清晰的管理导航行：全部进入子页，不再在折叠框塞满按钮 -->
    <h3 class="settings-group-title">{{ t('主机管理') }}</h3>
    <div class="settings-list">
      <button v-if="s.selected.address && s.selected.registrationRecord" class="route-row" :disabled="blocked || s.busy.has('wake')" @click="w.wakeSelected">
        <PSIcon name="power" />
        <span>
          <strong>{{ t('唤醒主机') }}</strong>
          <small>{{ t('向处于待机状态的主机发送唤醒信号') }}</small>
        </span>
      </button>

      <button class="route-row" :disabled="blocked" @click="w.openHostSubpage('edit')">
        <PSIcon name="settings" />
        <span>
          <strong>{{ t('编辑名称与备注') }}</strong>
          <small>{{ t('修改主机显示名称、型号与备注') }}</small>
        </span>
        <PSIcon name="chevron" :size="16" />
      </button>

      <button class="route-row" :disabled="blocked" @click="w.openHostSubpage('addresses')">
        <PSIcon name="network" />
        <span>
          <strong>{{ t('连接地址管理') }}</strong>
          <small>{{ t('管理 {count} 个局域网、公网或 VPN 地址').replace('{count}', String(addresses.length)) }}</small>
        </span>
        <PSIcon name="chevron" :size="16" />
      </button>

      <button v-if="s.selected.registrationRecord" class="route-row" :disabled="blocked" @click="w.openHostSubpage('pin')">
        <PSIcon name="lock" />
        <span>
          <strong>{{ t('主机登录 PIN') }}</strong>
          <small>{{ t('保存 4 位账号密码，连接时自动提交') }}</small>
        </span>
        <PSIcon name="chevron" :size="16" />
      </button>

      <button class="route-row" :disabled="blocked" @click="w.openAddHost(s.selected.id, !!s.selected.registrationRecord)">
        <PSIcon name="refresh" />
        <span>
          <strong>{{ t(s.selected.registrationRecord ? '重新配对主机' : '立即配对主机') }}</strong>
          <small>{{ t('进入配对向导更新设备凭据') }}</small>
        </span>
        <PSIcon name="chevron" :size="16" />
      </button>
    </div>

    <div class="danger-section">
      <div class="settings-list">
        <button class="route-row" :disabled="blocked || s.busy.has('host-preferences')" @click="hideCurrent">
          <PSIcon name="info" />
          <span>
            <strong>{{ t('隐藏主机') }}</strong>
            <small>{{ t('从主机首页隐藏，可在「设置 → 主机管理」随时恢复') }}</small>
          </span>
        </button>
        <button class="route-row danger-text" :disabled="blocked" @click="confirmsDelete = true">
          <PSIcon name="close" />
          <span>
            <strong>{{ t('删除主机记录') }}</strong>
            <small>{{ t('移除本机记录并清理对应的配对凭据与登录 PIN') }}</small>
          </span>
        </button>
      </div>
    </div>
    <ModalDialog v-if="confirmsDelete" :title="t('删除主机记录')" @close="!s.busy.has('delete') && (confirmsDelete = false)">
      <h2>{{ t('删除主机记录') }}</h2>
      <p class="muted">{{ t('确认删除「') }}{{ s.settings?.streamerMode ? t('我的 PlayStation') : s.selected.name }}{{ t('」的本机主机与配对记录？') }}</p>
      <p v-if="s.error" class="inline-error" role="alert">{{ t(s.error) }}</p>
      <footer>
        <button :disabled="s.busy.has('delete')" @click="confirmsDelete = false">{{ t('保留主机') }}</button>
        <button class="danger" :disabled="s.busy.has('delete')" @click="remove">{{ t(s.busy.has('delete') ? '删除中…' : '删除记录') }}</button>
      </footer>
    </ModalDialog>
  </section>
</template>
