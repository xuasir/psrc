<script setup lang="ts">
import { onBeforeUnmount, onMounted, provide, ref, watch } from 'vue'
import { useControllerNavigation } from './composables/useControllerNavigation'
import { useWorkbench } from './composables/useWorkbench'
import { provideLocale, useLocale } from './composables/useLocale'
import HostPanel from './components/HostPanel.vue'
import PlayerPanel from './components/PlayerPanel.vue'
import StreamingSettings from './components/StreamingSettings.vue'
import AccountPanel from './components/AccountPanel.vue'
import ControllerPanel from './components/ControllerPanel.vue'
import PSIcon from './components/PSIcon.vue'
import brandMark from './assets/brand/psrc-mark.svg'
import lightBrand from './assets/brand/psrc-brand-light.png'

useControllerNavigation()
const workbench = useWorkbench()
const { state: s } = workbench
provideLocale(() => s.settings?.language)
const { t } = useLocale(() => s.settings?.language)

const pages = [
  { id: 'hosts', label: '主机', icon: 'hosts' },
  { id: 'remote', label: '账号', icon: 'user' },
  { id: 'controller', label: '手柄', icon: 'controller' },
  { id: 'settings', label: '设置', icon: 'settings' },
] as const
const titles = {
  hosts: '主机',
  remote: 'PSN 账号',
  controller: '手柄',
  settings: '设置',
  player: '串流会话',
}

function handleRootEscape(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open]')) return
  if (s.page === 'hosts' && !s.addHostOpen) {
    if (s.hostSubpage) {
      event.preventDefault()
      workbench.closeHostSubpage()
    } else if (s.hostDetailOpen) {
      event.preventDefault()
      s.hostDetailOpen = false
    }
  }
}

onMounted(() => window.addEventListener('keydown', handleRootEscape))
onBeforeUnmount(() => window.removeEventListener('keydown', handleRootEscape))
const mainScroll = ref<HTMLElement | null>(null)
const scrollMainTop = () => mainScroll.value?.scrollTo({ top: 0 })
provide('scrollMainTop', scrollMainTop)
watch(() => [s.page, s.hostDetailOpen, s.hostSubpage, s.addHostOpen, s.settingsRoute], scrollMainTop)
function navigateRoot(pageId: (typeof pages)[number]['id']) {
  s.page = pageId
  if (pageId === 'hosts') {
    s.hostDetailOpen = false
    s.hostSubpage = null
    s.addHostOpen = false
  }
}
</script>

<template>
  <div class="desktop-shell">
    <header class="shell-header">
      <a class="brand" href="#" :aria-label="t('返回主机列表')" @click.prevent="navigateRoot('hosts')">
        <img :src="brandMark" class="theme-logo-dark" alt="" />
        <img :src="lightBrand" class="theme-logo-light" alt="" />
        <span>{{ t(titles[s.page]) }}</span>
      </a>
      <div class="shell-status">
        <button
          v-if="s.page === 'hosts' && !s.addHostOpen && !s.hostDetailOpen"
          class="shell-action-btn"
          :disabled="workbench.active.value || workbench.remotePairingActive.value || s.busy.has('connect') || s.busy.has('pair') || !!s.wakingHostId"
          @click="workbench.openAddHost()"
        >
          <PSIcon name="add" :size="15" /><span>{{ t('添加主机') }}</span>
        </button>
        <button
          v-if="s.page !== 'remote'"
          class="shell-account-btn"
          :title="t('PSN 账号')"
          @click="s.page = 'remote'"
        >
          <i class="status-dot" :class="{ idle: !s.account?.signedIn }" style="margin-right: 0" />
          <span>{{ s.account?.signedIn ? (s.settings?.streamerMode ? t('PlayStation 用户') : s.account.onlineId || t('PlayStation 用户')) : t('登录 PSN') }}</span>
        </button>
        <button class="icon-button" :title="t('刷新数据')" :aria-label="t('刷新数据')" :disabled="s.busy.has('refresh')" @click="workbench.refresh">
          <PSIcon name="refresh" />
        </button>
      </div>
    </header>
    <aside class="sidebar">
      <nav class="nav-capsule" :aria-label="t('主导航')">
        <button
          v-for="page in pages"
          :key="page.id"
          class="icon-button"
          :class="{ selected: s.page === page.id }"
          :aria-current="s.page === page.id ? 'page' : undefined"
          :aria-label="t(page.label)"
          :title="t(page.label)"
          @click="navigateRoot(page.id)"
        >
          <PSIcon :name="page.icon" :size="23" />
        </button>
        <button
          v-if="workbench.active.value || s.page === 'player'"
          class="icon-button session-entry"
          :class="{ selected: s.page === 'player' }"
          :aria-label="t('串流会话')"
          :title="t('串流会话')"
          @click="s.page = 'player'"
        >
          <PSIcon name="play" />
          <i v-if="workbench.active.value" class="status-dot" />
        </button>
      </nav>
      <span class="shell-version">PSRC<br />{{ s.version ? `v${s.version}` : 'Remote Play' }}</span>
    </aside>

    <main ref="mainScroll" class="main-content">
      <div v-if="s.error && !s.addHostOpen" class="banner error" role="alert">
        <span>{{ t(s.error) }}</span>
        <button :aria-label="t('关闭错误提示')" @click="s.error = ''">×</button>
      </div>
      <div v-if="s.notice" class="banner notice" role="status">
        <span>{{ t(s.notice) }}</span>
        <button :aria-label="t('关闭提示')" @click="s.notice = ''">×</button>
      </div>

      <!-- 冷启动骨架屏：取代纯文字加载行，避免视觉闪烁 -->
      <section v-if="!s.initialized && s.busy.has('refresh')" class="page host-library-page" role="status" :aria-label="t('正在读取主机与设置…')">
        <div class="skeleton-block skeleton-hero" />
        <div class="skeleton-block skeleton-row" />
        <div class="skeleton-block skeleton-row" />
      </section>

      <template v-else>
        <HostPanel v-if="s.page === 'hosts'" :workbench="workbench" />
        <AccountPanel v-else-if="s.page === 'remote'" :workbench="workbench" />
        <ControllerPanel v-else-if="s.page === 'controller'" :workbench="workbench" />
        <StreamingSettings v-else-if="s.page === 'settings'" :workbench="workbench" />
        <PlayerPanel v-else :workbench="workbench" />
      </template>
    </main>
  </div>
</template>
