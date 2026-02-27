<script setup lang="ts">
import { ref } from 'vue';
import type { ChiakiDiscoveryHostSnapshot } from '../../../shared/chiaki-api';
import { useDiscoveryModule } from '../modules/discovery/use-discovery-module';

const {
  options,
  state,
  hosts,
  logs,
  canStart,
  canStop,
  start,
  stop,
  pollOnce,
  wakeup,
  applyPollInterval,
} = useDiscoveryModule();

const pollIntervalInput = ref(1000);
const wakeupCredentialByHost = ref<Record<string, string>>({});

function hostKey(host: ChiakiDiscoveryHostSnapshot): string {
  return host.hostId || `${host.hostAddr}-${host.hostRequestPort}`;
}

function getWakeupCredential(host: ChiakiDiscoveryHostSnapshot): string {
  return wakeupCredentialByHost.value[hostKey(host)] ?? '';
}

function setWakeupCredential(host: ChiakiDiscoveryHostSnapshot, value: string) {
  wakeupCredentialByHost.value[hostKey(host)] = value;
}

function onWakeupCredentialInput(host: ChiakiDiscoveryHostSnapshot, event: Event) {
  const target = event.target as HTMLInputElement | null;
  setWakeupCredential(host, target?.value ?? '');
}

async function wakeupHost(host: ChiakiDiscoveryHostSnapshot) {
  try {
    const errCode = await wakeup(host, getWakeupCredential(host));
    const text = await window.chiakiApi.core.errorString(errCode);
    state.status = `wakeup(${host.hostAddr}) => code=${errCode}, message=${text}`;
  } catch (error) {
    state.status = `唤醒失败: ${(error as Error).message}`;
  }
}

function updatePollInterval() {
  applyPollInterval(pollIntervalInput.value);
}
</script>

<template>
  <section class="panel">
    <header class="panel-title">主机发现</header>
    <p class="panel-desc">第一阶段迁移：发现服务、主机列表、轮询日志。</p>

    <div class="grid">
      <label class="field">
        <span>hostsMax</span>
        <input v-model.number="options.hostsMax" type="number" min="1" step="1" />
      </label>
      <label class="field">
        <span>hostDropPings</span>
        <input v-model.number="options.hostDropPings" type="number" min="1" step="1" />
      </label>
      <label class="field">
        <span>pingMs</span>
        <input v-model.number="options.pingMs" type="number" min="50" step="50" />
      </label>
      <label class="field">
        <span>pingInitialMs</span>
        <input v-model.number="options.pingInitialMs" type="number" min="10" step="10" />
      </label>
      <label class="field">
        <span>family</span>
        <select v-model.number="options.family">
          <option :value="4">IPv4</option>
          <option :value="6">IPv6</option>
        </select>
      </label>
      <label class="field">
        <span>pollInterval(ms)</span>
        <input
          v-model.number="pollIntervalInput"
          type="number"
          min="200"
          step="100"
          @change="updatePollInterval"
        />
      </label>
    </div>

    <div class="row">
      <button type="button" :disabled="!canStart" @click="start">启动发现</button>
      <button type="button" :disabled="!canStop" @click="stop">停止发现</button>
      <button type="button" :disabled="!state.running" @click="pollOnce">立即轮询</button>
    </div>

    <p class="status">状态: {{ state.status }} | generation: {{ state.generation }}</p>

    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>主机</th>
            <th>地址</th>
            <th>状态</th>
            <th>App</th>
            <th>Wakeup</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="host in hosts" :key="hostKey(host)">
            <td>{{ host.hostName || '-' }} ({{ host.ps5 ? 'PS5' : 'PS4' }})</td>
            <td>{{ host.hostAddr }}:{{ host.hostRequestPort }}</td>
            <td>{{ host.stateText || host.state }}</td>
            <td>{{ host.runningAppName || '-' }}</td>
            <td class="wakeup-cell">
              <input
                :value="getWakeupCredential(host)"
                type="text"
                placeholder="credential(uint64)"
                @input="onWakeupCredentialInput(host, $event)"
              />
              <button type="button" @click="wakeupHost(host)">唤醒</button>
            </td>
          </tr>
          <tr v-if="hosts.length === 0">
            <td colspan="5" class="empty-cell">暂无主机，启动发现后等待广播响应。</td>
          </tr>
        </tbody>
      </table>
    </div>

    <section class="log-panel">
      <h3>日志 (最近 {{ logs.length }} 条)</h3>
      <pre>{{ logs.map((entry) => `[${entry.level}] ${entry.message}`).join('\n') }}</pre>
    </section>
  </section>
</template>
