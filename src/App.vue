<script setup lang="ts">
import { useWorkbench } from './composables/useWorkbench'

const {
  title,
  subtitle,
  version,
  pingAt,
  hosts,
  discovery,
  session,
  settings,
  selectedHostId,
  selectedHostDetail,
  globalError,
  globalErrorAdvice,
  globalErrorRetryable,
  globalErrorSeverity,
  globalErrorActionLabel,
  canRunGlobalErrorAction,
  recoveryActionCount,
  recoveryLastActionTypeLabel,
  recoveryLastActionResultLabel,
  recoveryLastActionMessage,
  recoveryLastActionAtLabel,
  recoveryTargetRegistrationPhaseLabel,
  loading,
  detailLoading,
  manualSubmitState,
  manualSubmitMessage,
  deletingHost,
  updatingDiscovery,
  sessionActionLoading,
  registrationPinInput,
  registrationCredentialsInput,
  controlLoginPinInput,
  interruptionReasonInput,
  controlSignalType,
  controlSignalPinIncorrect,
  controlSignalReasonInput,
  autoPollControlSignal,
  manualForm,
  stateTextMap,
  platformTextMap,
  kindTextMap,
  capabilityTextMap,
  hostCountLabel,
  selectedHostSummary,
  discoveryStatusLabel,
  activeHostName,
  pendingHostName,
  registrationHostName,
  registrationPhaseLabel,
  registrationMessage,
  registrationUpdatedAtLabel,
  canSubmitRegistrationPin,
  canSubmitRegistrationCredentials,
  canFinalizeRegistration,
  canSubmitControlLoginPin,
  canReportTransportInterruption,
  canResumeSession,
  canEditControlSignalPinIncorrect,
  canEditControlSignalReason,
  bootstrap,
  selectHost,
  startRegistration,
  cancelRegistration,
  submitRegistrationPin,
  submitRegistrationCredentials,
  finalizeRegistration,
  submitControlLoginPin,
  connectSelectedHost,
  disconnectSession,
  reportTransportInterruption,
  resumeSession,
  applyControlSignal,
  pollControlSignal,
  toggleAutoPollControlSignal,
  runGlobalErrorAction,
  submitManualHost,
  deleteSelectedManualHost,
  toggleDiscoveryStatus,
} = useWorkbench()
</script>

<template>
  <main class="workbench">
    <header class="hero">
      <div>
        <p class="eyebrow">psrc / desktop</p>
        <h1>{{ title }}</h1>
        <p class="subtitle">{{ subtitle }}</p>
      </div>
      <div class="hero-meta">
        <button class="ghost-button" :disabled="loading" @click="bootstrap">
          {{ loading ? '刷新中...' : '刷新数据' }}
        </button>
        <p class="meta-item">v{{ version }}</p>
        <p class="meta-item">ping: {{ pingAt }}</p>
      </div>
    </header>

    <section class="stats-strip">
      <article class="stat-item">
        <p>主机总数</p>
        <h3>{{ hostCountLabel }}</h3>
      </article>
      <article class="stat-item">
        <p>发现状态</p>
        <h3>{{ discovery.running ? 'Running' : 'Idle' }}</h3>
      </article>
      <article class="stat-item">
        <p>会话阶段</p>
        <h3>{{ session?.phase ?? 'idle' }}</h3>
      </article>
      <article class="stat-item">
        <p>活跃主机</p>
        <h3>{{ activeHostName }}</h3>
      </article>
    </section>

    <section class="grid">
      <article class="panel panel-hosts">
        <div class="panel-head">
          <h2>主机列表</h2>
          <div class="panel-actions">
            <p>{{ discoveryStatusLabel }}</p>
            <button class="ghost-button" :disabled="updatingDiscovery" @click="toggleDiscoveryStatus">
              {{ updatingDiscovery ? '切换中...' : (discovery.running ? '停止发现' : '开始发现') }}
            </button>
          </div>
        </div>
        <ul v-if="hosts.length > 0" class="host-list">
          <li
            v-for="host in hosts"
            :key="host.id"
            class="host-item"
            :class="{ selected: selectedHostId === host.id }"
          >
            <button class="host-button" @click="void selectHost(host.id)">
              <div class="host-main">
                <h3>{{ host.name }}</h3>
                <p>{{ host.address || '无地址' }}</p>
              </div>
              <div class="host-tags">
                <span class="tag">{{ platformTextMap[host.platform] }}</span>
                <span class="tag">{{ kindTextMap[host.kind] }}</span>
                <span class="tag tag-state" :data-state="host.state">{{ stateTextMap[host.state] }}</span>
              </div>
            </button>
          </li>
        </ul>
        <p v-else class="empty">暂无主机数据，下一步会接入发现与注册真实流程。</p>
      </article>

      <article class="panel panel-detail">
        <div class="panel-head">
          <h2>主机详情</h2>
          <p>{{ selectedHostDetail ? selectedHostDetail.id : 'no-selection' }}</p>
        </div>
        <template v-if="selectedHostDetail">
          <p class="detail-summary">{{ selectedHostSummary }}</p>
          <div v-if="selectedHostDetail.capabilities.length > 0" class="detail-tags">
            <span
              v-for="capability in selectedHostDetail.capabilities"
              :key="capability"
              class="tag"
            >
              {{ capabilityTextMap[capability] }}
            </span>
          </div>
          <div v-if="selectedHostDetail.labels.length > 0" class="detail-tags detail-tags-secondary">
            <span
              v-for="label in selectedHostDetail.labels"
              :key="label"
              class="tag tag-secondary"
            >
              {{ label }}
            </span>
          </div>
          <dl class="kv-list">
            <div>
              <dt>待处理主机</dt>
              <dd>{{ session?.pendingHostId ?? '无' }}</dd>
            </div>
            <div>
              <dt>注册目标</dt>
              <dd>{{ registrationHostName }}</dd>
            </div>
            <div>
              <dt>注册阶段</dt>
              <dd>{{ registrationPhaseLabel }}</dd>
            </div>
            <div>
              <dt>注册更新时间</dt>
              <dd>{{ registrationUpdatedAtLabel }}</dd>
            </div>
            <div>
              <dt>主机名</dt>
              <dd>{{ selectedHostDetail.name }}</dd>
            </div>
            <div>
              <dt>地址</dt>
              <dd>{{ selectedHostDetail.address || 'N/A' }}</dd>
            </div>
            <div>
              <dt>最后活跃</dt>
              <dd>{{ selectedHostDetail.lastSeenAt ? new Date(selectedHostDetail.lastSeenAt).toLocaleString() : 'N/A' }}</dd>
            </div>
            <div>
              <dt>注册时间</dt>
              <dd>{{ selectedHostDetail.registeredAt ? new Date(selectedHostDetail.registeredAt).toLocaleString() : 'N/A' }}</dd>
            </div>
            <div>
              <dt>最近连接</dt>
              <dd>{{ selectedHostDetail.lastConnectedAt ? new Date(selectedHostDetail.lastConnectedAt).toLocaleString() : 'N/A' }}</dd>
            </div>
            <div>
              <dt>发现来源</dt>
              <dd>{{ selectedHostDetail.discovery?.source || 'N/A' }}</dd>
            </div>
            <div>
              <dt>发现协议</dt>
              <dd>{{ selectedHostDetail.discovery?.protocol || 'N/A' }}</dd>
            </div>
            <div>
              <dt>发现态</dt>
              <dd>{{ selectedHostDetail.discovery?.discoveredState || 'N/A' }}</dd>
            </div>
            <div>
              <dt>发现置信度</dt>
              <dd>{{ selectedHostDetail.discovery ? `${selectedHostDetail.discovery.confidence}%` : 'N/A' }}</dd>
            </div>
            <div>
              <dt>默认分辨率</dt>
              <dd>{{ settings?.videoResolution ?? 'unknown' }}</dd>
            </div>
            <div>
              <dt>默认帧率</dt>
              <dd>{{ settings?.videoFps ?? 0 }} FPS</dd>
            </div>
            <div>
              <dt>窗口模式</dt>
              <dd>{{ settings?.windowMode ?? 'unknown' }}</dd>
            </div>
            <div>
              <dt>备注</dt>
              <dd>{{ selectedHostDetail.note || '无' }}</dd>
            </div>
          </dl>
        </template>
        <p v-else-if="detailLoading" class="empty">正在加载主机详情...</p>
        <p v-else class="empty">请选择左侧主机查看详情。</p>
      </article>

      <article class="panel panel-session-control">
        <div class="panel-head">
          <h2>会话控制面</h2>
          <p>M2 / control-plane + registration-state</p>
        </div>
        <dl class="kv-list">
          <div>
            <dt>Phase</dt>
            <dd>{{ session?.phase ?? 'idle' }}</dd>
          </div>
          <div>
            <dt>Pending Host</dt>
            <dd>{{ pendingHostName }}</dd>
          </div>
          <div>
            <dt>Registration Host</dt>
            <dd>{{ registrationHostName }}</dd>
          </div>
          <div>
            <dt>Registration Phase</dt>
            <dd>{{ registrationPhaseLabel }}</dd>
          </div>
          <div>
            <dt>Registration Message</dt>
            <dd>{{ registrationMessage }}</dd>
          </div>
          <div>
            <dt>Message</dt>
            <dd>{{ session?.message || '无' }}</dd>
          </div>
          <div>
            <dt>Recovery</dt>
            <dd>
              {{
                session?.recovery?.interrupted
                  ? `interrupted (${session?.recovery?.resumeAttempt}/${session?.recovery?.resumeAttemptLimit})`
                  : 'normal'
              }}
            </dd>
          </div>
          <div>
            <dt>Interruption Reason</dt>
            <dd>{{ session?.recovery?.interruptionReason || '无' }}</dd>
          </div>
        </dl>
        <div class="recovery-observer">
          <p class="observer-title">注册恢复动作</p>
          <p class="observer-meta">
            最近动作：{{ recoveryLastActionTypeLabel }} · 结果：{{ recoveryLastActionResultLabel }} · 次数：{{ recoveryActionCount }}
          </p>
          <p class="observer-meta">目标阶段：{{ recoveryTargetRegistrationPhaseLabel }}</p>
          <p class="observer-meta">最近时间：{{ recoveryLastActionAtLabel }}</p>
          <p class="observer-message">{{ recoveryLastActionMessage }}</p>
        </div>
        <div class="control-actions">
          <button
            class="solid-button"
            :disabled="sessionActionLoading || !selectedHostDetail"
            @click="selectedHostDetail && connectSelectedHost(selectedHostDetail.id)"
          >
            {{ sessionActionLoading ? '处理中...' : '发起连接' }}
          </button>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !selectedHostDetail"
            @click="selectedHostDetail && startRegistration(selectedHostDetail.id)"
          >
            准备注册
          </button>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading"
            @click="cancelRegistration"
          >
            取消注册
          </button>
          <button
            class="ghost-button ghost-danger"
            :disabled="sessionActionLoading"
            @click="disconnectSession"
          >
            断开会话
          </button>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !canResumeSession"
            @click="resumeSession"
          >
            恢复会话
          </button>
        </div>
        <div class="manual-form">
          <label>
            注册 PIN
            <input
              v-model="registrationPinInput"
              type="text"
              placeholder="例如：1234"
              :disabled="sessionActionLoading || !canSubmitRegistrationPin"
            />
          </label>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !canSubmitRegistrationPin"
            @click="submitRegistrationPin"
          >
            提交 PIN
          </button>
          <label>
            凭证 Payload
            <textarea
              v-model="registrationCredentialsInput"
              rows="3"
              placeholder="输入注册凭证 payload"
              :disabled="sessionActionLoading || !canSubmitRegistrationCredentials"
            />
          </label>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !canSubmitRegistrationCredentials"
            @click="submitRegistrationCredentials"
          >
            提交凭证
          </button>
          <button
            class="solid-button"
            :disabled="sessionActionLoading || !canFinalizeRegistration"
            @click="finalizeRegistration"
          >
            完成注册
          </button>
          <label>
            控制面登录 PIN
            <input
              v-model="controlLoginPinInput"
              type="text"
              placeholder="连接后如需登录 PIN，在此输入"
              :disabled="sessionActionLoading || !canSubmitControlLoginPin"
            />
          </label>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !canSubmitControlLoginPin"
            @click="submitControlLoginPin"
          >
            提交控制面 PIN
          </button>
          <label>
            中断原因
            <input
              v-model="interruptionReasonInput"
              type="text"
              placeholder="例如：network blip"
              :disabled="sessionActionLoading || !canReportTransportInterruption"
            />
          </label>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !canReportTransportInterruption"
            @click="reportTransportInterruption"
          >
            上报传输中断
          </button>
          <label>
            控制信号类型
            <select v-model="controlSignalType" :disabled="sessionActionLoading">
              <option value="loginPinRequested">loginPinRequested</option>
              <option value="authenticated">authenticated</option>
              <option value="transportInterrupted">transportInterrupted</option>
              <option value="transportRestored">transportRestored</option>
              <option value="disconnected">disconnected</option>
            </select>
          </label>
          <label>
            PIN 是否错误
            <input
              v-model="controlSignalPinIncorrect"
              type="checkbox"
              :disabled="sessionActionLoading || !canEditControlSignalPinIncorrect"
            />
          </label>
          <label>
            信号原因
            <input
              v-model="controlSignalReasonInput"
              type="text"
              placeholder="transportInterrupted/disconnected 可填"
              :disabled="sessionActionLoading || !canEditControlSignalReason"
            />
          </label>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading || !controlSignalType"
            @click="applyControlSignal"
          >
            注入控制信号
          </button>
          <button
            class="ghost-button"
            :disabled="sessionActionLoading"
            @click="pollControlSignal"
          >
            拉取控制信号
          </button>
          <label>
            自动轮询
            <input
              :checked="autoPollControlSignal"
              type="checkbox"
              :disabled="sessionActionLoading"
              @change="toggleAutoPollControlSignal"
            />
          </label>
        </div>
      </article>

      <article class="panel panel-manual">
        <div class="panel-head">
          <h2>手动主机编辑器</h2>
          <p>{{ manualForm.id ? 'editing' : 'creating' }}</p>
        </div>
        <form class="manual-form" @submit.prevent="submitManualHost">
          <label>
            主机名称
            <input v-model="manualForm.name" type="text" placeholder="例如：Office PS5" />
          </label>
          <label>
            主机地址
            <input v-model="manualForm.address" type="text" placeholder="例如：192.168.50.88" />
          </label>
          <label>
            平台
            <select v-model="manualForm.platform">
              <option value="ps5">PS5</option>
              <option value="ps4">PS4</option>
              <option value="unknown">Unknown</option>
            </select>
          </label>
          <label>
            标签
            <input v-model="manualForm.labels" type="text" placeholder="例如：home, wired" />
          </label>
          <label>
            备注
            <textarea v-model="manualForm.note" rows="3" placeholder="补充说明、路由信息或用途备注" />
          </label>
          <button class="solid-button" type="submit" :disabled="manualSubmitState === 'submitting'">
            {{ manualSubmitState === 'submitting' ? '提交中...' : (manualForm.id ? '保存手动主机' : '提交手动主机') }}
          </button>
          <button
            v-if="selectedHostDetail?.kind === 'manual'"
            class="ghost-button ghost-danger"
            type="button"
            :disabled="deletingHost"
            @click="deleteSelectedManualHost"
          >
            {{ deletingHost ? '删除中...' : '删除当前手动主机' }}
          </button>
        </form>
        <p
          class="form-hint"
          :data-state="manualSubmitState"
        >
          {{ manualSubmitMessage }}
        </p>
      </article>
    </section>

    <div v-if="globalError" class="error-banner" :data-severity="globalErrorSeverity">
      <p class="error-title">
        {{ globalErrorRetryable ? '可重试错误' : '需处理错误' }}：{{ globalError }}
      </p>
      <p v-if="globalErrorAdvice" class="error-advice">
        建议：{{ globalErrorAdvice }}
      </p>
      <div v-if="globalErrorActionLabel" class="error-actions">
        <button
          class="ghost-button"
          :disabled="!canRunGlobalErrorAction || sessionActionLoading"
          @click="runGlobalErrorAction"
        >
          {{ globalErrorActionLabel }}
        </button>
      </div>
    </div>
  </main>
</template>
