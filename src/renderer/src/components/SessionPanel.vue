<script setup lang="ts">
import { ref } from 'vue';
import { useSessionManagement } from '../modules/session/use-session-management';

const {
  settings,
  state,
  form,
  logs,
  events,
  registeredCandidates,
  canStart,
  canStop,
  pickRegisteredHost,
  startSession,
  stopSession,
  joinSession,
  sendLoginPin,
  goHome,
  goToBed,
  pollOnce,
  applyPollInterval,
} = useSessionManagement();

const pollIntervalInput = ref(500);

function onRegisteredChange(event: Event) {
  const value = (event.target as HTMLSelectElement | null)?.value ?? '';
  pickRegisteredHost(value);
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
    <header class="panel-title">会话生命周期</header>
    <p class="panel-desc">阶段 3 延伸：迁移 session create/start/poll/stop/join 能力。</p>

    <div class="grid">
      <label class="field">
        <span>已注册主机</span>
        <select :value="form.selectedRegisteredId" @change="onRegisteredChange">
          <option value="">手动填写</option>
          <option v-for="item in registeredCandidates" :key="item.id" :value="item.id">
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
        <span>Regist Key (16 bytes hex)</span>
        <input v-model="form.registKey" type="text" placeholder="32位十六进制" />
      </label>
      <label class="field">
        <span>Morning (16 bytes hex)</span>
        <input v-model="form.morning" type="text" placeholder="32位十六进制" />
      </label>
      <label class="field">
        <span>audioVideoDisabled(来自设置)</span>
        <input
          :value="settings.values.sessionDefaults.audioVideoDisabled"
          type="number"
          min="0"
          max="3"
          step="1"
          disabled
        />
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
      <label class="field">
        <span>登录 PIN</span>
        <input v-model="form.loginPin" type="text" placeholder="收到 PIN 请求后填写" />
      </label>
    </div>

    <div class="row">
      <label class="field-inline">
        <input v-model="form.ps5" type="checkbox" />
        <span>ps5</span>
      </label>
      <button type="button" :disabled="!canStart" @click="startSession">创建并启动</button>
      <button type="button" :disabled="!canStop" @click="stopSession">停止并销毁</button>
      <button type="button" :disabled="!state.running" @click="joinSession">join</button>
      <button type="button" :disabled="!state.running" @click="pollOnce">立即轮询</button>
      <button type="button" :disabled="!state.running" @click="sendLoginPin">提交 PIN</button>
      <button type="button" :disabled="!state.running" @click="goHome">Go Home</button>
      <button type="button" :disabled="!state.running" @click="goToBed">Go To Bed</button>
      <span class="chip">
        状态: {{ state.status }} | logId={{ state.logId ?? '-' }} | sessionId={{ state.sessionId ?? '-' }}
      </span>
      <span class="chip">
        默认: autoRegist={{ settings.values.sessionDefaults.autoRegist ? 'on' : 'off' }},
        packetLossMax={{ settings.values.sessionDefaults.packetLossMax }}
      </span>
    </div>

    <h3 class="sub-title">会话事件</h3>
    <div class="table-wrap">
      <table>
        <thead>
          <tr>
            <th>时间</th>
            <th>事件</th>
            <th>详情</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="event in events" :key="`${event.receivedAt}-${event.type}-${event.typeText}`">
            <td>{{ formatTime(event.receivedAt) }}</td>
            <td>{{ event.typeText }}</td>
            <td>
              {{
                event.reasonStr ||
                event.serverNickname ||
                event.text ||
                (event.pinIncorrect !== undefined ? `pinIncorrect=${event.pinIncorrect}` : '') ||
                (event.playerIndex !== undefined ? `playerIndex=${event.playerIndex}` : '') ||
                '-'
              }}
            </td>
          </tr>
          <tr v-if="events.length === 0">
            <td colspan="3" class="empty-cell">暂无会话事件。</td>
          </tr>
        </tbody>
      </table>
    </div>

    <section class="log-panel">
      <h3>会话日志 (最近 {{ logs.length }} 条)</h3>
      <pre>{{ logs.map((entry) => `[${entry.level}] ${entry.message}`).join('\n') }}</pre>
    </section>
  </section>
</template>
