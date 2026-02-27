<script setup lang="ts">
import { computed, ref } from 'vue';

const target = ref(900);
const status = ref('待执行');
const targets = ref<Record<string, number>>({ ...window.chiakiApi.core.targets });

const sortedTargets = computed(() =>
  Object.entries(targets.value).sort((a, b) => a[1] - b[1]),
);

async function initLib() {
  try {
    const code = await window.chiakiApi.core.libInit();
    const message = await window.chiakiApi.core.errorString(code);
    status.value = `libInit => code=${code}, message=${message}`;
  } catch (error) {
    status.value = `初始化失败: ${(error as Error).message}`;
  }
}

async function queryVersion() {
  try {
    const value = await window.chiakiApi.core.rpVersionString(target.value);
    status.value = value ? `rpVersionString(${target.value}) => ${value}` : '版本字符串为空';
  } catch (error) {
    status.value = `查询失败: ${(error as Error).message}`;
  }
}
</script>

<template>
  <section class="panel">
    <header class="panel-title">系统检查</header>
    <p class="panel-desc">迁移初期先保留最小可用检查：库初始化 + target 版本查询。</p>
    <div class="row">
      <button type="button" @click="initLib">初始化 lib</button>
      <button type="button" @click="queryVersion">查询 RP 版本</button>
    </div>
    <div class="field">
      <label for="target">Target</label>
      <select id="target" v-model.number="target">
        <option v-for="[name, value] in sortedTargets" :key="name" :value="value">
          {{ name }} ({{ value }})
        </option>
      </select>
    </div>
    <p class="status">{{ status }}</p>
  </section>
</template>
