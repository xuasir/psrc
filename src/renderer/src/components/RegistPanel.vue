<script setup lang="ts">
import { ref } from 'vue';
import { useRegistManagement } from '../modules/regist/use-regist-management';

const {
  state,
  form,
  events,
  logs,
  hostCandidates,
  registeredHosts,
  canStart,
  canStop,
  pickHostCandidate,
  startRegist,
  stopRegist,
  pollOnce,
  removeRegisteredHost,
  applyPollInterval,
} = useRegistManagement();

const pollIntervalInput = ref(800);

function onHostCandidateChange(event: Event) {
  const value = (event.target as HTMLSelectElement | null)?.value ?? '';
  pickHostCandidate(value);
}

function formatTime(ts: number): string {
  return new Date(ts).toLocaleString();
}

function updatePollInterval() {
  applyPollInterval(pollIntervalInput.value);
}
</script>

<template>
  <section class="panel">
    <header class="panel-title">注册流程</header>
    <p class="panel-desc">阶段 3：迁移 regist 生命周期（create/start/poll/stop/destroy）。</p>

    <div class="grid">
      <label class="field">
        <span>候选主机</span>
        <select :value="form.selectedHostId" @change="onHostCandidateChange">
          <option value="">手动填写</option>
          <option v-for="item in hostCandidates" :key="item.id" :value="item.id">
            {{ item.label }}
          </option>
        </select>
      </label>
      <label class="field">
        <span>Host</span>
        <input v-model="form.host" type="text" placeholder="192.168.1.100" />
      </label>
      <label class="field">
        <span>Target</span>
        <select v-model.number="form.target">
          <option :value="800">PS4_8</option>
          <option :value="900">PS4_9</option>
          <option :value="1000">PS4_10</option>
          <option :value="1000100">PS5_1</option>
        </select>
      </label>
      <label class="field">
        <span>PIN</span>
        <input v-model.number="form.pin" type="number" min="0" step="1" />
      </label>
      <label class="field">
        <span>Console PIN</span>
        <input v-model.number="form.consolePin" type="number" min="0" step="1" />
      </label>
      <label class="field">
        <span>PSN Online ID</span>
        <input v-model="form.psnOnlineId" type="text" placeholder="可选" />
      </label>
      <label class="field">
        <span>PSN Account ID (8 bytes hex)</span>
        <input v-model="form.psnAccountId" type="text" placeholder="16位十六进制，可选" />
      </label>
      <label class="field">
        <span>轮询间隔(ms)</span>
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
      <label class="field-inline">
        <input v-model="form.broadcast" type="checkbox" />
        <span>broadcast</span>
      </label>
      <button type="button" :disabled="!canStart" @click="startRegist">开始注册</button>
      <button type="button" :disabled="!canStop" @click="stopRegist">停止注册</button>
      <button type="button" :disabled="!state.running" @click="pollOnce">立即轮询</button>
      <span class="chip">
        状态: {{ state.status }} | logId={{ state.logId ?? '-' }} | registId={{ state.registId ?? '-' }}
      </span>
    </div>

    <h3 class="sub-title">注册事件</h3>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>时间</th>
            <th>事件</th>
            <th>昵称</th>
            <th>MAC</th>
            <th>Target</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="event in events" :key="`${event.receivedAt}-${event.type}-${event.typeText}`">
            <td>{{ formatTime(event.receivedAt) }}</td>
            <td>{{ event.typeText }}</td>
            <td>{{ event.registeredHost?.serverNickname || '-' }}</td>
            <td>{{ event.registeredHost?.serverMacHex || '-' }}</td>
            <td>{{ event.registeredHost?.target ?? '-' }}</td>
          </tr>
          <tr v-if="events.length === 0">
            <td colspan="5" class="empty-cell">暂无事件。</td>
          </tr>
        </tbody>
      </table>
    </div>

    <h3 class="sub-title">已注册主机（本地缓存）</h3>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>时间</th>
            <th>Host</th>
            <th>昵称</th>
            <th>MAC</th>
            <th>RP Regist Key</th>
            <th>RP Key</th>
            <th>动作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="item in registeredHosts" :key="item.id">
            <td>{{ formatTime(item.createdAt) }}</td>
            <td>{{ item.host }}</td>
            <td>{{ item.serverNickname || '-' }}</td>
            <td>{{ item.serverMacHex }}</td>
            <td>{{ item.rpRegistKeyHex }}</td>
            <td>{{ item.rpKeyHex }}</td>
            <td class="row-actions">
              <button type="button" @click="removeRegisteredHost(item.id)">删除</button>
            </td>
          </tr>
          <tr v-if="registeredHosts.length === 0">
            <td colspan="7" class="empty-cell">暂无注册缓存。</td>
          </tr>
        </tbody>
      </table>
    </div>

    <section class="log-panel">
      <h3>注册日志 (最近 {{ logs.length }} 条)</h3>
      <pre>{{ logs.map((entry) => `[${entry.level}] ${entry.message}`).join('\n') }}</pre>
    </section>
  </section>
</template>
