<script setup lang="ts">
import type { HostSummaryDto } from '../shared/rpc/contract'
import { useLocale } from '../composables/useLocale'
import ps5 from '../assets/products/PS5Product.png'
import ps4 from '../assets/products/PS4Product.png'
const { t } = useLocale()
defineProps<{ host: HostSummaryDto, privateMode?: boolean, showAddress?: boolean }>()
const labels = { offline: '离线', standby: '待机', ready: '就绪', connecting: '连接中', connected: '已连接' }
</script>
<template>
  <span class="console-summary">
    <img :src="host.platform === 'ps4' ? ps4 : ps5" alt="" />
    <span class="console-summary-facts">
      <small class="muted">{{ host.platform === 'ps4' ? 'PLAYSTATION 4' : 'PLAYSTATION 5' }}</small>
      <strong>{{ privateMode ? t('我的 PlayStation') : host.name }}</strong>
      <span class="muted"><i class="status-dot" :class="{ idle: host.state === 'offline' }" />{{ host.kind === 'registered' ? t(labels[host.state]) : t('待配对') }}</span>
      <small v-if="showAddress && host.address" class="muted mono">{{ privateMode ? t('地址已隐藏') : host.address }}</small>
    </span>
  </span>
</template>
