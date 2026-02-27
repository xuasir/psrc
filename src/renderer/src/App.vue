<script setup lang="ts">
import { ref } from 'vue';
import ControllerPanel from './components/ControllerPanel.vue';
import DiscoveryPanel from './components/DiscoveryPanel.vue';
import HostManagementPanel from './components/HostManagementPanel.vue';
import OrientationPanel from './components/OrientationPanel.vue';
import RegistPanel from './components/RegistPanel.vue';
import SettingsPanel from './components/SettingsPanel.vue';
import SessionPanel from './components/SessionPanel.vue';
import SystemPanel from './components/SystemPanel.vue';

type TabKey =
  | 'system'
  | 'discovery'
  | 'hosts'
  | 'regist'
  | 'session'
  | 'controller'
  | 'orientation'
  | 'settings';

const currentTab = ref<TabKey>('system');

const tabs: Array<{ key: TabKey; label: string }> = [
  { key: 'system', label: '系统检查' },
  { key: 'discovery', label: '主机发现' },
  { key: 'hosts', label: '主机管理' },
  { key: 'regist', label: '注册流程' },
  { key: 'session', label: '会话生命周期' },
  { key: 'controller', label: '控制器映射' },
  { key: 'orientation', label: '姿态跟踪' },
  { key: 'settings', label: '设置中心' },
];
</script>

<template>
  <main class="app-shell">
    <header class="hero">
      <h1>Chiaki GUI Migration</h1>
      <p>阶段化迁移：先把 Qt 主流程映射到 Electron，再逐步替换页面能力。</p>
    </header>

    <nav class="tabs">
      <button
        v-for="tab in tabs"
        :key="tab.key"
        type="button"
        :class="['tab-btn', { active: currentTab === tab.key }]"
        @click="currentTab = tab.key"
      >
        {{ tab.label }}
      </button>
    </nav>

    <SystemPanel v-if="currentTab === 'system'" />
    <DiscoveryPanel v-else-if="currentTab === 'discovery'" />
    <HostManagementPanel v-else-if="currentTab === 'hosts'" />
    <RegistPanel v-else-if="currentTab === 'regist'" />
    <SessionPanel v-else-if="currentTab === 'session'" />
    <ControllerPanel v-else-if="currentTab === 'controller'" />
    <OrientationPanel v-else-if="currentTab === 'orientation'" />
    <SettingsPanel v-else />
  </main>
</template>
