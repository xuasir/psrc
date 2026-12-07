<script setup lang="ts">
import { useLocale } from '../composables/useLocale'
import { computed, inject, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import type { Workbench } from '../composables/useWorkbench'
import ModalDialog from './ModalDialog.vue'
import PSIcon from './PSIcon.vue'

const { t } = useLocale()
const { workbench: w } = defineProps<{ workbench: Workbench }>()
const s = w.state

const scrollMainTop = inject<() => void>('scrollMainTop', () => {})
const subpage = ref<null | 'json'>(null)
watch(subpage, () => { scrollMainTop() })
const confirmsDelete = ref(false)
const name = ref('')
const json = ref('')
const locked = computed(() => w.active.value || s.busy.has('profile'))

async function create() {
  const trimmed = name.value.trim()
  if (!trimmed) return
  if (await w.changeProfile('create', trimmed)) name.value = ''
}

async function remove() {
  if (s.profiles && await w.changeProfile('delete', s.profiles.activeProfileId)) {
    confirmsDelete.value = false
  }
}

async function importJson() {
  if (await w.importSettings(json.value)) {
    json.value = ''
    subpage.value = null
  }
}

async function readFile(event: Event) {
  const file = (event.target as HTMLInputElement).files?.[0]
  if (!file) return
  if (file.size > 262144) { s.error = '配置 JSON 超过 256 KiB'; return }
  try { json.value = await file.text() }
  catch { s.error = '配置文件读取失败' }
}

function handleEscape(event: KeyboardEvent) {
  if (event.key === 'Escape' && subpage.value && !document.querySelector('dialog[open]')) {
    event.preventDefault()
    subpage.value = null
  }
}
onMounted(() => window.addEventListener('keydown', handleEscape))
onBeforeUnmount(() => window.removeEventListener('keydown', handleEscape))
</script>

<template>
  <!-- 独立子页：配置 JSON 导出与导入（替代旧导入弹窗） -->
  <div v-if="subpage === 'json'" class="add-host-form">
    <div class="subpage-header" style="margin-bottom: 12px">
      <button class="subpage-back" :disabled="s.busy.has('profile')" @click="subpage = null">
        <PSIcon name="back" :size="18" />{{ t('配置档案与迁移') }}
      </button>
      <h1>{{ t('导出与导入配置 JSON') }}</h1>
      <span style="width: 40px" />
    </div>

    <div class="card">
      <h3>{{ t('导出当前配置') }}</h3>
      <p class="muted">{{ t('将通用设置及全部配置档案导出为 JSON 文件，账号授权与主机配对凭据独立安全保存。') }}</p>
      <button :disabled="locked" @click="w.exportSettings">{{ t('导出配置 JSON 文件') }}</button>
    </div>

    <form class="card add-host-form" @submit.prevent="importJson">
      <h3>{{ t('导入配置 JSON') }}</h3>
      <p class="muted">{{ t('导入后将替换通用设置与全部配置档案；校验失败不会覆盖原配置。') }}</p>
      <label>
        {{ t('选择 JSON 文件') }}
        <input type="file" accept="application/json,.json" :disabled="locked" @change="readFile" />
      </label>
      <label>
        {{ t('配置 JSON 内容') }}
        <textarea v-model="json" required rows="9" maxlength="262144" spellcheck="false" :disabled="locked" />
      </label>
      <footer class="subpage-footer" style="margin-top: 6px">
        <button type="button" :disabled="locked" @click="subpage = null">{{ t('取消') }}</button>
        <button class="primary" :disabled="locked || !json.trim()">{{ t(s.busy.has('profile') ? '处理中…' : '校验并导入') }}</button>
      </footer>
    </form>
  </div>

  <!-- 配置档案管理主页 -->
  <div v-else-if="s.profiles">
    <h3 class="settings-group-title" style="margin-top: 0">{{ t('已保存配置档案') }}</h3>
    <p class="muted">{{ t('每个档案独立保存 PS5 本地、PS5 远程、PS4 画质与音频网络偏好，可在下方随时切换。') }}</p>

    <div class="settings-list" style="margin-bottom: 20px">
      <button
        v-for="profile in s.profiles.profiles"
        :key="profile.id"
        class="route-row"
        :class="{ selected: profile.id === s.profiles.activeProfileId }"
        :disabled="locked"
        @click="profile.id !== s.profiles.activeProfileId && w.changeProfile('select', profile.id)"
      >
        <PSIcon :name="profile.id === s.profiles.activeProfileId ? 'check' : 'settings'" />
        <span>
          <strong>{{ profile.name }}</strong>
          <small>{{ profile.id === s.profiles.activeProfileId ? t('当前生效档案') : t('点击切换为此档案') }}</small>
        </span>
      </button>
    </div>

    <form class="card add-host-form" @submit.prevent="create">
      <h3>{{ t('新建配置档案') }}</h3>
      <label>
        {{ t('档案名称') }}
        <input v-model="name" required maxlength="100" :placeholder="t('例如：外出低码率 / 客厅 4K')" :disabled="locked || s.profiles.profiles.length >= 32" />
      </label>
      <p class="muted" style="margin: 0">{{ t('将以当前生效档案的参数为基础复制创建。') }}</p>
      <div class="management-actions">
        <button class="primary" :disabled="locked || !name.trim() || s.profiles.profiles.length >= 32">
          {{ t('创建档案') }}
        </button>
      </div>
    </form>

    <div class="settings-list">
      <button class="route-row" :disabled="locked" @click="subpage = 'json'">
        <PSIcon name="diagnostic" />
        <span>
          <strong>{{ t('导出与导入配置 JSON') }}</strong>
          <small>{{ t('备份或跨设备迁移通用设置与全部配置档案') }}</small>
        </span>
        <PSIcon name="chevron" :size="16" />
      </button>
    </div>

    <div v-if="s.profiles.profiles.length > 1" class="danger-section">
      <div class="settings-list">
        <button class="route-row danger-text" :disabled="locked" @click="confirmsDelete = true">
          <PSIcon name="close" />
          <span>
            <strong>{{ t('删除当前档案') }} · {{ w.activeProfile.value?.name }}</strong>
            <small>{{ t('移除当前选中的档案及其画质与音频网络配置') }}</small>
          </span>
        </button>
      </div>
    </div>

    <ModalDialog v-if="confirmsDelete" :title="t('删除配置档案')" @close="!s.busy.has('profile') && (confirmsDelete = false)">
      <h2>{{ t('删除配置档案') }}</h2>
      <p class="muted">{{ t('将删除「') }}{{ w.activeProfile.value?.name }}{{ t('」的全部配置。') }}</p>
      <footer>
        <button :disabled="s.busy.has('profile')" @click="confirmsDelete = false">{{ t('取消') }}</button>
        <button class="danger" :disabled="s.busy.has('profile')" @click="remove">
          {{ t(s.busy.has('profile') ? '处理中…' : '确认删除') }}
        </button>
      </footer>
    </ModalDialog>
  </div>
</template>
