<script setup lang="ts">
import { useDiscoveryModule } from '../modules/discovery/use-discovery-module';
import { useRegistManagement } from '../modules/regist/use-regist-management';
import { useSessionManagement } from '../modules/session/use-session-management';
import { useSettingsManagement } from '../modules/settings/use-settings-management';

const settings = useSettingsManagement();
const discovery = useDiscoveryModule();
const regist = useRegistManagement();
const session = useSessionManagement();

function applyRuntimePolling() {
  discovery.applyPollInterval(settings.values.polling.discoveryMs);
  regist.applyPollInterval(settings.values.polling.registMs);
  session.applyPollInterval(settings.values.polling.sessionMs);
  settings.markSaved();
}

function resetDefaults() {
  settings.resetToDefaults();
  applyRuntimePolling();
}
</script>

<template>
  <section class="panel">
    <header class="panel-title">设置中心</header>
    <p class="panel-desc">阶段 4：先迁移连接参数与轮询参数，统一由 TS store 管理。</p>

    <h3 class="sub-title">轮询参数</h3>
    <div class="grid">
      <label class="field">
        <span>discovery poll(ms)</span>
        <input v-model.number="settings.values.polling.discoveryMs" type="number" min="200" step="100" />
      </label>
      <label class="field">
        <span>regist poll(ms)</span>
        <input v-model.number="settings.values.polling.registMs" type="number" min="200" step="100" />
      </label>
      <label class="field">
        <span>session poll(ms)</span>
        <input v-model.number="settings.values.polling.sessionMs" type="number" min="200" step="100" />
      </label>
    </div>

    <h3 class="sub-title">会话默认参数</h3>
    <div class="grid">
      <label class="field">
        <span>autoRegist</span>
        <label class="field-inline">
          <input v-model="settings.values.sessionDefaults.autoRegist" type="checkbox" />
          <span>{{ settings.values.sessionDefaults.autoRegist ? 'true' : 'false' }}</span>
        </label>
      </label>
      <label class="field">
        <span>audioVideoDisabled</span>
        <select v-model.number="settings.values.sessionDefaults.audioVideoDisabled">
          <option :value="0">0 (audio+video)</option>
          <option :value="1">1 (video only)</option>
          <option :value="2">2 (audio only)</option>
          <option :value="3">3 (disabled)</option>
        </select>
      </label>
      <label class="field">
        <span>packetLossMax</span>
        <input
          v-model.number="settings.values.sessionDefaults.packetLossMax"
          type="number"
          min="0"
          max="1"
          step="0.01"
        />
      </label>
      <label class="field">
        <span>videoProfileAutoDowngrade</span>
        <label class="field-inline">
          <input v-model="settings.values.sessionDefaults.videoProfileAutoDowngrade" type="checkbox" />
          <span>{{ settings.values.sessionDefaults.videoProfileAutoDowngrade ? 'true' : 'false' }}</span>
        </label>
      </label>
      <label class="field">
        <span>enableKeyboard</span>
        <label class="field-inline">
          <input v-model="settings.values.sessionDefaults.enableKeyboard" type="checkbox" />
          <span>{{ settings.values.sessionDefaults.enableKeyboard ? 'true' : 'false' }}</span>
        </label>
      </label>
      <label class="field">
        <span>enableDualsense</span>
        <label class="field-inline">
          <input v-model="settings.values.sessionDefaults.enableDualsense" type="checkbox" />
          <span>{{ settings.values.sessionDefaults.enableDualsense ? 'true' : 'false' }}</span>
        </label>
      </label>
      <label class="field">
        <span>video width</span>
        <input
          v-model.number="settings.values.sessionDefaults.videoProfile.width"
          type="number"
          min="320"
          step="1"
        />
      </label>
      <label class="field">
        <span>video height</span>
        <input
          v-model.number="settings.values.sessionDefaults.videoProfile.height"
          type="number"
          min="180"
          step="1"
        />
      </label>
      <label class="field">
        <span>video fps</span>
        <input
          v-model.number="settings.values.sessionDefaults.videoProfile.maxFps"
          type="number"
          min="1"
          step="1"
        />
      </label>
      <label class="field">
        <span>video bitrate(kbps)</span>
        <input
          v-model.number="settings.values.sessionDefaults.videoProfile.bitrate"
          type="number"
          min="500"
          step="100"
        />
      </label>
      <label class="field">
        <span>video codec</span>
        <input
          v-model.number="settings.values.sessionDefaults.videoProfile.codec"
          type="number"
          min="0"
          step="1"
        />
      </label>
    </div>

    <div class="row">
      <button type="button" @click="applyRuntimePolling">应用到运行时</button>
      <button type="button" @click="settings.markSaved">标记已保存</button>
      <button type="button" @click="resetDefaults">恢复默认</button>
      <span class="chip">{{ settings.status }}</span>
    </div>
  </section>
</template>
