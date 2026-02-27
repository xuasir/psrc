<script setup lang="ts">
import { computed } from 'vue';
import { useOrientationManagement } from '../modules/controller/use-orientation-management';

const {
  controller,
  session,
  state,
  form,
  syncFromControllerSnapshot,
  createTracker,
  destroyTracker,
  createAccelZero,
  destroyAccelZero,
  setAccelZeroActive,
  setAccelZeroInactive,
  updateTracker,
  applyToController,
  applyToSession,
} = useOrientationManagement();

const canOperateTracker = computed(() => state.trackerId !== null && !state.loading);
const canOperateAccelZero = computed(() => state.accelZeroId !== null && !state.loading);
</script>

<template>
  <section class="panel">
    <header class="panel-title">姿态跟踪</header>
    <p class="panel-desc">阶段 5 扩展：接入 orientation tracker + accel zero，并注入 controller/session。</p>

    <div class="row">
      <button type="button" :disabled="state.loading" @click="createTracker">创建 tracker</button>
      <button type="button" :disabled="!canOperateTracker" @click="destroyTracker">销毁 tracker</button>
      <button type="button" :disabled="state.loading" @click="createAccelZero">创建 accel zero</button>
      <button type="button" :disabled="!canOperateAccelZero" @click="destroyAccelZero">销毁 accel zero</button>
      <button type="button" :disabled="state.loading" @click="syncFromControllerSnapshot">
        从 controller 同步输入
      </button>
      <span class="chip">
        trackerId={{ state.trackerId ?? '-' }}, accelZeroId={{ state.accelZeroId ?? '-' }}
      </span>
      <span class="chip">
        controllerId={{ controller.state.controllerId ?? '-' }}, sessionId={{ session.state.sessionId ?? '-' }}
      </span>
    </div>

    <h3 class="sub-title">姿态输入</h3>
    <div class="grid">
      <label class="field">
        <span>Gyro X</span>
        <input v-model.number="form.gx" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Gyro Y</span>
        <input v-model.number="form.gy" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Gyro Z</span>
        <input v-model.number="form.gz" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Accel X</span>
        <input v-model.number="form.ax" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Accel Y</span>
        <input v-model.number="form.ay" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Accel Z</span>
        <input v-model.number="form.az" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>timestampUs</span>
        <input v-model.number="form.timestampUs" type="number" min="0" step="1" :disabled="form.autoTimestamp" />
      </label>
      <label class="field">
        <span>useAccelZero</span>
        <label class="field-inline">
          <input v-model="form.useAccelZero" type="checkbox" />
          <span>{{ form.useAccelZero ? 'true' : 'false' }}</span>
        </label>
      </label>
      <label class="field">
        <span>accelZeroApplied</span>
        <label class="field-inline">
          <input v-model="form.accelZeroApplied" type="checkbox" />
          <span>{{ form.accelZeroApplied ? 'true' : 'false' }}</span>
        </label>
      </label>
      <label class="field">
        <span>autoTimestamp</span>
        <label class="field-inline">
          <input v-model="form.autoTimestamp" type="checkbox" />
          <span>{{ form.autoTimestamp ? 'true' : 'false' }}</span>
        </label>
      </label>
    </div>

    <div class="row">
      <button type="button" :disabled="!canOperateTracker" @click="updateTracker">更新 tracker</button>
      <button type="button" :disabled="!canOperateTracker" @click="applyToController">应用到 controller</button>
      <button type="button" :disabled="!canOperateTracker" @click="applyToSession">应用并发送到 session</button>
    </div>

    <h3 class="sub-title">Accel Zero 校准</h3>
    <div class="grid">
      <label class="field">
        <span>Zero X</span>
        <input v-model.number="form.zeroX" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Zero Y</span>
        <input v-model.number="form.zeroY" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>Zero Z</span>
        <input v-model.number="form.zeroZ" type="number" step="0.001" />
      </label>
      <label class="field">
        <span>realAccel</span>
        <label class="field-inline">
          <input v-model="form.realAccel" type="checkbox" />
          <span>{{ form.realAccel ? 'true' : 'false' }}</span>
        </label>
      </label>
    </div>

    <div class="row">
      <button type="button" :disabled="!canOperateAccelZero" @click="setAccelZeroActive">setActive</button>
      <button type="button" :disabled="!canOperateAccelZero" @click="setAccelZeroInactive">setInactive</button>
    </div>

    <p class="status">{{ state.status }}</p>
  </section>
</template>
