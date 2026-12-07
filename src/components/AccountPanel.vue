<script setup lang="ts">
import { useLocale } from '../composables/useLocale'
import { computed, ref } from 'vue'
import type { Workbench } from '../composables/useWorkbench'
import ModalDialog from './ModalDialog.vue'
import PSIcon from './PSIcon.vue'
import brand from '../assets/brand/psrc-mark.svg'
import lightBrand from '../assets/brand/psrc-brand-light.png'

const { t } = useLocale()
const { workbench: w } = defineProps<{ workbench: Workbench }>()
const { state: s } = w

const confirmLogout = ref(false)
const savedHostIds = computed(() => new Set(s.hosts.map(host => host.id)))
const pairedCount = computed(() => s.hosts.filter(host => host.kind === 'registered').length)

async function logout() {
  await w.logout()
  if (!s.error) confirmLogout.value = false
}
</script>

<template>
  <section class="page">
    <div class="remote-layout">
      <!-- 通透无外框 PSN 身份 Hero -->
      <article class="identity-overview">
        <img :src="brand" class="identity-brand theme-logo-dark" alt="PSRC" />
        <img :src="lightBrand" class="identity-brand theme-logo-light" alt="PSRC" />
        <span class="eyebrow">PLAYSTATION NETWORK</span>
        <h1>
          {{ s.account?.signedIn
            ? (s.settings?.streamerMode ? t('PlayStation 用户') : s.account.onlineId || t('PlayStation 用户'))
            : t('PSN 账号授权') }}
        </h1>
        <p class="muted">
          <i :class="['status-dot', { idle: !s.account?.signedIn }]" />
          {{ s.account?.authorizing ? t('正在等待授权') : s.account?.signedIn ? t('PSN 已授权') : t('未登录 · 局域网主机仍可正常使用') }}
        </p>
        <p v-if="s.account?.accountId && !s.settings?.streamerMode" class="muted mono account-id">
          Account ID · {{ s.account.accountId }}
        </p>

        <div class="identity-stats">
          <div>
            <strong>{{ s.account?.devices.length ?? 0 }}</strong>
            <span>{{ t('账号 PS5') }}</span>
          </div>
          <div>
            <strong>{{ pairedCount }}</strong>
            <span>{{ t('已配对主机') }}</span>
          </div>
          <div>
            <strong>{{ s.account?.signedIn ? t('已授权') : t('未登录') }}</strong>
            <span>{{ t('授权状态') }}</span>
          </div>
        </div>

        <button
          v-if="!s.account?.authorizing"
          class="primary"
          :disabled="w.active.value || s.busy.has('account')"
          @click="w.login"
        >
          <PSIcon name="user" :size="17" />
          {{ s.busy.has('account') ? t('处理中…') : s.account?.signedIn ? t('重新授权') : t('登录 PSN') }}
        </button>
        <button v-else :disabled="s.busy.has('account')" @click="w.cancelLogin">{{ t('取消登录') }}</button>

        <p v-if="s.account?.authorizing" class="muted" role="status">{{ t('请在 PlayStation 登录窗口完成授权，应用会自动接收结果。') }}</p>
        <p v-if="s.account?.error" class="inline-error" role="alert">{{ t(s.account.error) }}</p>
      </article>

      <!-- 右侧：云端 PS5 同步清单（汇入主机详情/添加向导，不复制第二套串流连接器） -->
      <div class="remote-content">
        <article class="card">
          <div class="section-heading">
            <h2>{{ t('账号关联的 PS5') }}</h2>
            <button
              :disabled="!s.account?.signedIn || s.busy.has('devices') || s.account?.authorizing"
              @click="w.refreshDevices"
            >
              <PSIcon name="refresh" :size="16" />{{ s.busy.has('devices') ? t('查询中…') : t('同步设备') }}
            </button>
          </div>

          <div v-for="device in s.account?.devices ?? []" :key="device.deviceId" class="device-row">
            <PSIcon name="hosts" :size="24" />
            <div>
              <strong>{{ s.settings?.streamerMode ? 'PlayStation 5' : device.name }}</strong>
              <p class="muted">
                {{ device.remotePlayEnabled ? t('远程游玩已开启') : t('请在主机设置中开启远程游玩') }}
                · {{ savedHostIds.has(device.hostId) ? t('已在我的主机列表') : t('尚未添加到主机列表') }}
              </p>
            </div>
            <button
              v-if="savedHostIds.has(device.hostId)"
              @click="w.openHostDetail(device.hostId)"
            >
              {{ t('查看主机') }}<PSIcon name="chevron" :size="15" />
            </button>
            <button
              v-else
              class="primary"
              :disabled="w.active.value || w.remotePairingActive.value"
              @click="w.openAddHost(device.hostId)"
            >
              {{ t('添加并配对') }}
            </button>
          </div>

          <p v-if="!s.account?.devices.length" class="muted">
            {{ s.account?.signedIn
              ? t('点击「同步设备」查找当前账号下支持远程游玩的 PS5；已保存主机均在「主机」页统一连接。')
              : t('登录 PSN 后可自动获取 Account-ID 并同步账号下的 PS5。') }}
          </p>
        </article>

        <article class="card">
          <h3>{{ t('异地游玩准备清单') }}</h3>
          <dl class="facts">
            <div>
              <dt>{{ t('PS5 异地连接') }}</dt>
              <dd>{{ t('登录 PSN 并开启主机「远程游玩」与「待机保持联网」') }}</dd>
            </div>
            <div>
              <dt>{{ t('PS4 异地连接') }}</dt>
              <dd>{{ t('PS4 8.0+ 先在局域网配对，随后在对应主机详情切至 PSN 路径') }}</dd>
            </div>
            <div>
              <dt>{{ t('局域网与公网直连') }}</dt>
              <dd>{{ t('独立于 PSN 授权，退出账号后仍可正常连接已配对主机') }}</dd>
            </div>
          </dl>
        </article>

        <div class="settings-list">
          <button class="route-row" @click="w.openSettings('consoles')">
            <PSIcon name="hosts" />
            <span>
              <strong>{{ t('全局主机管理') }}</strong>
              <small>{{ t('局域网发现开关、启动自动连接与隐藏主机恢复') }}</small>
            </span>
            <PSIcon name="chevron" :size="16" />
          </button>

          <button
            v-if="s.account?.signedIn"
            class="route-row danger-text"
            :disabled="w.active.value || s.busy.has('account')"
            @click="confirmLogout = true"
          >
            <PSIcon name="power" />
            <span>
              <strong>{{ t('退出 PSN') }}</strong>
              <small>{{ t('清理 PSN 授权凭据，保留已配对的局域网主机记录') }}</small>
            </span>
          </button>
        </div>
      </div>
    </div>

    <ModalDialog v-if="confirmLogout" :title="t('退出 PSN')" @close="!s.busy.has('account') && (confirmLogout = false)">
      <h2>{{ t('退出 PSN 账号？') }}</h2>
      <p class="muted">{{ t('PSN 授权凭据和登录会话将清理，已配对的局域网主机继续保留。') }}</p>
      <p v-if="s.error" class="inline-error" role="alert">{{ t(s.error) }}</p>
      <footer>
        <button :disabled="s.busy.has('account')" @click="confirmLogout = false">{{ t('保留登录') }}</button>
        <button class="danger" :disabled="s.busy.has('account')" @click="logout">
          {{ s.busy.has('account') ? t('退出中…') : t('退出账号') }}
        </button>
      </footer>
    </ModalDialog>
  </section>
</template>
