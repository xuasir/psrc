<script setup lang="ts">
import { computed } from 'vue'
import { useLocale } from '../composables/useLocale'
import type { Workbench } from '../composables/useWorkbench'
import PSIcon from './PSIcon.vue'

const { t } = useLocale()
const { workbench: w } = defineProps<{ workbench: Workbench }>()
const s = w.state

const visibleHosts = computed(() => s.hosts.filter(host => !s.hostPreferences[host.id]?.hidden))
const hiddenHosts = computed(() => s.hosts.filter(host => !!s.hostPreferences[host.id]?.hidden))
const autoConnectHostId = computed(() => s.hosts.find(host => s.hostPreferences[host.id]?.autoConnect && !s.hostPreferences[host.id]?.hidden)?.id ?? '')

async function setAutoConnect(targetId: string) {
  if (!targetId) {
    if (autoConnectHostId.value) {
      await w.updateHostPreferences(autoConnectHostId.value, { autoConnect: false })
    }
    return
  }
  await w.updateHostPreferences(targetId, { autoConnect: true })
}
</script>

<template>
  <!-- 全局发现与自动连接偏好（单机编辑、PIN、删除统一收口至主机详情子页） -->
  <div class="settings-list">
    <label class="setting-row">
      <span>
        {{ t('局域网自动发现') }}
        <small>{{ s.discovery.running ? t('持续扫描同一局域网内的 PlayStation 主机') : t('开启后自动发现同一网络中的 PS5 / PS4') }}</small>
      </span>
      <input
        type="checkbox"
        :checked="s.discovery.running"
        :disabled="s.busy.has('discovery')"
        @change="w.toggleDiscovery"
      />
    </label>

    <label class="setting-row">
      <span>
        {{ t('启动时自动连接主机') }}
        <small>{{ t('应用启动后自动尝试连接选中的已配对主机') }}</small>
      </span>
      <select
        :value="autoConnectHostId"
        :disabled="s.busy.has('host-preferences')"
        @change="setAutoConnect(($event.target as HTMLSelectElement).value)"
      >
        <option value="">{{ t('关闭自动连接') }}</option>
        <option
          v-for="host in visibleHosts.filter(item => item.kind === 'registered')"
          :key="host.id"
          :value="host.id"
        >
          {{ s.settings?.streamerMode ? 'PlayStation' : host.name }}
        </option>
      </select>
    </label>
  </div>

  <!-- 已隐藏主机恢复列表 -->
  <template v-if="hiddenHosts.length">
    <h3 class="settings-group-title">{{ t('已隐藏主机') }}</h3>
    <div class="settings-list">
      <div v-for="host in hiddenHosts" :key="host.id" class="setting-row">
        <span>
          <strong>{{ s.settings?.streamerMode ? 'PlayStation' : host.name }}</strong>
          <small>{{ host.platform === 'ps4' ? 'PLAYSTATION 4' : 'PLAYSTATION 5' }} · {{ t(w.hostLabels[host.state]) }}</small>
        </span>
        <button
          :disabled="s.busy.has('host-preferences')"
          @click="w.updateHostPreferences(host.id, { hidden: false })"
        >
          {{ t('恢复显示') }}
        </button>
      </div>
    </div>
  </template>

  <!-- 已保存主机索引：点选直接跳往主机详情管理名称、地址、PIN 与删除 -->
  <h3 class="settings-group-title">{{ t('已保存主机') }} ({{ visibleHosts.length }})</h3>
  <div v-if="visibleHosts.length" class="settings-list">
    <button
      v-for="host in visibleHosts"
      :key="host.id"
      class="route-row"
      @click="w.openHostDetail(host.id)"
    >
      <PSIcon name="hosts" />
      <span>
        <strong>{{ s.settings?.streamerMode ? 'PlayStation' : host.name }}</strong>
        <small>
          {{ host.kind === 'registered' ? t('已配对') : t('待配对') }} · {{ t(w.hostLabels[host.state]) }}
          <template v-if="s.hostPreferences[host.id]?.autoConnect"> · {{ t('启动自动连接') }}</template>
        </small>
      </span>
      <PSIcon name="chevron" :size="16" />
    </button>
  </div>
  <div v-else class="card empty" style="padding: 24px">
    <p class="muted">{{ t('尚未保存任何主机，前往「添加主机」开始发现与配对。') }}</p>
    <button class="primary" @click="w.openAddHost()">{{ t('添加主机') }}</button>
  </div>
</template>
