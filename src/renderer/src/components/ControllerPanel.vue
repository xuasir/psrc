<script setup lang="ts">
import { computed } from 'vue';
import { useControllerManagement } from '../modules/controller/use-controller-management';

const {
  session,
  state,
  current,
  form,
  presetText,
  buttons,
  hasButton,
  toggleButton,
  createController,
  destroyController,
  refresh,
  setIdle,
  applyPatch,
  startTouch,
  moveTouch,
  stopTouch,
  sendToSession,
  exportPresetText,
  importPresetText,
  clearPresetText,
} = useControllerManagement();

const canOperate = computed(() => state.controllerId !== null && !state.loading);
</script>

<template>
  <section class="panel">
    <header class="panel-title">控制器映射</header>
    <p class="panel-desc">输入迁移首版：controller 状态编辑 + 注入到当前会话。</p>

    <div class="row">
      <button type="button" :disabled="state.loading" @click="createController">创建控制器</button>
      <button type="button" :disabled="!canOperate" @click="destroyController">销毁控制器</button>
      <button type="button" :disabled="!canOperate" @click="refresh">刷新状态</button>
      <button type="button" :disabled="!canOperate" @click="setIdle">置 idle</button>
      <button type="button" :disabled="!canOperate" @click="applyPatch">应用 patch</button>
      <button type="button" :disabled="!canOperate" @click="sendToSession">发送到 session</button>
      <span class="chip">
        controllerId={{ state.controllerId ?? '-' }}, sessionId={{ session.state.sessionId ?? '-' }}
      </span>
    </div>

    <h3 class="sub-title">按钮掩码</h3>
    <div class="button-grid">
      <button
        v-for="item in buttons"
        :key="item.label"
        type="button"
        :class="['chip-btn', { active: hasButton(item.mask) }]"
        :disabled="!canOperate"
        @click="toggleButton(item.mask)"
      >
        {{ item.label }}
      </button>
    </div>

    <h3 class="sub-title">模拟量状态</h3>
    <div class="grid">
      <label class="field">
        <span>buttons(mask)</span>
        <input v-model.number="form.buttons" type="number" min="0" step="1" />
      </label>
      <label class="field">
        <span>L2 (0-255)</span>
        <input v-model.number="form.l2State" type="number" min="0" max="255" step="1" />
      </label>
      <label class="field">
        <span>R2 (0-255)</span>
        <input v-model.number="form.r2State" type="number" min="0" max="255" step="1" />
      </label>
      <label class="field">
        <span>Left X (-32768~32767)</span>
        <input v-model.number="form.leftX" type="number" min="-32768" max="32767" step="1" />
      </label>
      <label class="field">
        <span>Left Y (-32768~32767)</span>
        <input v-model.number="form.leftY" type="number" min="-32768" max="32767" step="1" />
      </label>
      <label class="field">
        <span>Right X (-32768~32767)</span>
        <input v-model.number="form.rightX" type="number" min="-32768" max="32767" step="1" />
      </label>
      <label class="field">
        <span>Right Y (-32768~32767)</span>
        <input v-model.number="form.rightY" type="number" min="-32768" max="32767" step="1" />
      </label>
    </div>

    <h3 class="sub-title">Touch</h3>
    <div class="grid">
      <label class="field">
        <span>Touch X</span>
        <input v-model.number="form.touchX" type="number" min="0" max="65535" step="1" />
      </label>
      <label class="field">
        <span>Touch Y</span>
        <input v-model.number="form.touchY" type="number" min="0" max="65535" step="1" />
      </label>
    </div>
    <div class="row">
      <button type="button" :disabled="!canOperate" @click="startTouch">开始触摸</button>
      <button type="button" :disabled="!canOperate || state.activeTouchId === null" @click="moveTouch">
        移动触摸
      </button>
      <button type="button" :disabled="!canOperate || state.activeTouchId === null" @click="stopTouch">
        结束触摸
      </button>
      <span class="chip">activeTouchId={{ state.activeTouchId ?? '-' }}</span>
    </div>

    <h3 class="sub-title">当前控制器状态</h3>
    <pre>{{ current ? JSON.stringify(current, null, 2) : '暂无控制器状态' }}</pre>

    <h3 class="sub-title">映射配置导入 / 导出（JSON）</h3>
    <div class="row">
      <button type="button" @click="exportPresetText">导出当前表单</button>
      <button type="button" @click="importPresetText">导入到表单</button>
      <button type="button" @click="clearPresetText">清空文本</button>
    </div>
    <label class="field">
      <span>映射 JSON（v1）</span>
      <textarea
        v-model="presetText"
        class="json-textarea"
        rows="8"
        placeholder="点击“导出当前表单”生成，或粘贴后导入。"
      />
    </label>

    <p class="status">{{ state.status }}</p>
  </section>
</template>
