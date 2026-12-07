<script setup lang="ts">
import { computed } from 'vue'
import { useLocale } from '../composables/useLocale'
import type { Workbench } from '../composables/useWorkbench'
import HostSummary from './HostSummary.vue'
import HostDetail from './HostDetail.vue'
import AddHostView from './AddHostView.vue'
import PSIcon from './PSIcon.vue'
import ps5 from '../assets/products/PS5Product.png'
import ps4 from '../assets/products/PS4Product.png'

const { t } = useLocale()
const { workbench: w } = defineProps<{ workbench: Workbench }>()
const s = w.state

const savedVisibleHosts = computed(() => s.hosts.filter(host => !s.hostPreferences[host.id]?.hidden))
const candidateCount = computed(() => {
  const savedIds = new Set(s.hosts.map(host => host.id))
  const unique = new Set<string>()
  for (const host of s.candidates) {
    if (savedIds.has(host.id)) continue
    if (['ready', 'standby'].includes(host.state) || s.account?.devices.some(device => device.hostId === host.id)) {
      unique.add(host.id)
    }
  }
  return unique.size
})

const focalHost = computed(() => {
  if (s.selected && !s.hostPreferences[s.selected.id]?.hidden) return s.selected
  return null
})

const focalSummary = computed(() => {
  if (focalHost.value) return savedVisibleHosts.value.find(h => h.id === focalHost.value!.id) ?? savedVisibleHosts.value[0] ?? null
  return savedVisibleHosts.value[0] ?? null
})

const blocked = computed(() => w.active.value || w.remotePairingActive.value || s.busy.has('connect') || s.busy.has('pair') || !!s.wakingHostId)

const primaryActionLabel = computed(() => {
  if (s.wakingHostId) return '等待主机就绪…'
  if (s.busy.has('connect')) return '正在连接…'
  const target = focalSummary.value
  if (!target) return '添加主机'
  if (target.kind !== 'registered') return '完成配对'
  if (target.address && target.state === 'standby') return '唤醒并连接'
  return '开始游玩'
})

async function triggerPrimaryAction() {
  const target = focalSummary.value
  if (!target) {
    w.openAddHost()
    return
  }
  if (target.kind !== 'registered') {
    w.openAddHost(target.id)
    return
  }
  await w.startHost(target.id)
}
</script>

<template>
  <AddHostView v-if="s.addHostOpen" :workbench="w" />
  <HostDetail v-else-if="s.hostDetailOpen && s.selected" :workbench="w" />
  <section v-else class="page host-library-page">
    <!-- 多源发现异常顶部原位恢复（不再藏进二级图标弹窗） -->
    <div v-if="s.discoveryError" class="banner error" role="alert">
      <span>{{ t('局域网发现异常') }} · {{ t(s.discoveryError) }}</span>
      <button class="text-button" style="font-size: 12px" :disabled="s.busy.has('discovery')" @click="w.refreshDiscovery">
        {{ t('重试') }}
      </button>
    </div>

    <!-- 空态：唯一品牌蓝主 CTA 引导进入“发现与配对”三步子页 -->
    <div v-if="!savedVisibleHosts.length" class="host-hero card empty" style="display: block">
      <img :src="ps5" class="empty-product" alt="" />
      <h1>{{ t('暂无已保存主机') }}</h1>
      <p class="muted">{{ t('通过局域网发现、PSN 账号或手动地址添加主机。') }}</p>
      <div class="management-actions" style="justify-content: center; margin-top: 20px">
        <button class="primary" :disabled="blocked" @click="w.openAddHost()">
          <PSIcon name="add" :size="17" />
          {{ candidateCount ? t('添加主机（已发现 {count} 台）').replace('{count}', String(candidateCount)) : t('添加主机') }}
        </button>
      </div>
    </div>

    <template v-else>
      <article v-if="focalSummary" class="host-hero card">
        <div class="hero-content">
          <div class="hero-kicker">
            <span class="eyebrow">{{ focalSummary.platform === 'ps4' ? 'PLAYSTATION 4' : 'PLAYSTATION 5' }}</span>
            <span class="badge" :data-state="focalSummary.state">
              {{ focalSummary.kind === 'registered' ? t(w.hostLabels[focalSummary.state]) : t('待配对') }}
            </span>
          </div>
          <h1>{{ s.settings?.streamerMode ? t('我的 PlayStation') : focalSummary.name }}</h1>
          <p class="muted hero-address">
            <template v-if="focalSummary.kind === 'registered'">
              {{ focalSummary.address
                ? (s.settings?.streamerMode ? t('局域网 / 直连已配置') : `${t('地址直连')} · ${focalSummary.address}`)
                : t('通过 PSN 远程连接') }}
            </template>
            <template v-else>
              {{ t('待配对') }}
            </template>
          </p>
          <div class="hero-actions">
            <button class="primary" :disabled="blocked" @click="triggerPrimaryAction">
              <PSIcon name="play" :size="17" />{{ t(primaryActionLabel) }}
            </button>
            <button :disabled="s.busy.has(`select-${focalSummary.id}`)" @click="w.openHostDetail(focalSummary.id)">
              {{ t('主机详情') }}<PSIcon name="chevron" :size="15" />
            </button>
            <button v-if="s.wakingHostId" @click="w.cancelWake">{{ t('取消等待') }}</button>
            <button v-if="w.active.value" @click="s.page = 'player'">{{ t('返回串流会话') }}</button>
          </div>
        </div>
        <div class="hero-art">
          <img :src="focalSummary.platform === 'ps4' ? ps4 : ps5" alt="" />
        </div>
      </article>

      <!-- 多主机切换列表 -->
      <template v-if="savedVisibleHosts.length > 1 || s.search">
        <div class="library-heading">
          <h2>{{ t('全部主机') }} <small class="muted">{{ savedVisibleHosts.length }}</small></h2>
          <input
            v-if="savedVisibleHosts.length > 6 || s.search"
            v-model="s.search"
            class="search"
            :aria-label="t('搜索主机')"
            :placeholder="t('搜索名称或地址')"
          />
        </div>
        <div class="console-list" :aria-label="t('我的主机')">
          <div
            v-for="host in w.visibleHosts.value"
            :key="host.id"
            class="console-summary-button card"
            :class="{ selected: focalSummary?.id === host.id }"
          >
            <button
              type="button"
              class="console-select-btn"
              :aria-pressed="focalSummary?.id === host.id"
              @click="w.selectHost(host.id)"
            >
              <HostSummary :host="host" :private-mode="s.settings?.streamerMode" />
            </button>
            <div style="display: flex; align-items: center; gap: 8px; flex-shrink: 0">
              <i v-if="focalSummary?.id === host.id" class="selection-dot" />
              <button
                type="button"
                class="icon-button"
                :title="t('主机详情')"
                :aria-label="t('主机详情')"
                @click="w.openHostDetail(host.id)"
              >
                <PSIcon name="chevron" :size="18" />
              </button>
            </div>
          </div>
        </div>
        <p v-if="!w.visibleHosts.value.length" class="muted">{{ t('暂无匹配的主机，请调整搜索条件。') }}</p>
      </template>

      <!-- 发现新主机轻量提醒条：点击直接进入“发现与配对”子页 -->
      <button v-if="candidateCount > 0" class="discovery-banner" :disabled="blocked" @click="w.openAddHost()">
        <PSIcon name="add" :size="20" style="color: var(--accent)" />
        <span>
          <strong>{{ t('发现 {count} 台可添加主机').replace('{count}', String(candidateCount)) }}</strong>
          <small class="muted">{{ t('点击进入发现与配对') }}</small>
        </span>
        <PSIcon name="chevron" :size="18" style="color: var(--muted)" />
      </button>
    </template>
  </section>
</template>
