import { computed, onMounted, onUnmounted, reactive, ref } from 'vue'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { listenEvent } from '../services/events'
import { rpc } from '../services/rpc'
import type {
  ControlSignalType,
  HostConnectionState,
  HostCapability,
  HostDetailDto,
  HostDiscoveryStatusDto,
  HostKind,
  HostPlatform,
  HostSummaryDto,
  ManualHostDraftDto,
  RegistrationEventDto,
  RegistrationPhase,
  SessionSnapshotDto,
  SettingsSnapshotDto,
} from '../shared/rpc/contract'

interface RpcCallError extends Error {
  code?: string
  details?: unknown
}

interface UiErrorHint {
  message: string
  advice: string | null
  retryable: boolean
  severity: 'warning' | 'error'
  action: 'retryFinalize' | 'restartRegistration' | null
}

type RecoveryActionType = 'retryFinalize' | 'restartRegistration'
type RecoveryActionResult = 'success' | 'failed'

type ManualFormPlatform = Extract<HostPlatform, 'ps4' | 'ps5' | 'unknown'>
type ManualSubmitState = 'idle' | 'submitting' | 'success' | 'error'

export function useWorkbench() {
  const title = 'Host Workbench'
  const subtitle = ref('重构主线工作台（M2），UI 重新设计，注册状态已独立建模')
  const version = ref('loading...')
  const pingAt = ref('pending')
  const hosts = ref<HostSummaryDto[]>([])
  const discovery = ref<HostDiscoveryStatusDto>({ running: false, lastScanAt: null })
  const session = ref<SessionSnapshotDto | null>(null)
  const registrationEvent = ref<RegistrationEventDto | null>(null)
  const settings = ref<SettingsSnapshotDto | null>(null)
  const selectedHostId = ref<string | null>(null)
  const selectedHostDetail = ref<HostDetailDto | null>(null)
  const globalError = ref<string | null>(null)
  const globalErrorAdvice = ref<string | null>(null)
  const globalErrorRetryable = ref(false)
  const globalErrorSeverity = ref<'warning' | 'error'>('error')
  const globalErrorAction = ref<'retryFinalize' | 'restartRegistration' | null>(null)
  const recoveryActionCount = ref(0)
  const recoveryLastActionType = ref<RecoveryActionType | null>(null)
  const recoveryLastActionResult = ref<RecoveryActionResult | null>(null)
  const recoveryLastActionMessage = ref<string>('尚未执行恢复动作')
  const recoveryLastActionAt = ref<string | null>(null)
  const recoveryTargetRegistrationPhase = ref<RegistrationPhase | null>(null)
  const loading = ref(false)
  const detailLoading = ref(false)
  const manualSubmitState = ref<ManualSubmitState>('idle')
  const manualSubmitMessage = ref<string>('主机域已进入可写骨架阶段，可提交手动主机草稿。')
  const deletingHost = ref(false)
  const updatingDiscovery = ref(false)
  const sessionActionLoading = ref(false)
  const eventDisposers: UnlistenFn[] = []
  const registrationPinInput = ref('')
  const registrationCredentialsInput = ref('')
  const controlLoginPinInput = ref('')
  const interruptionReasonInput = ref('network blip')
  const controlSignalType = ref<ControlSignalType>('loginPinRequested')
  const controlSignalPinIncorrect = ref(false)
  const controlSignalReasonInput = ref('')
  const autoPollControlSignal = ref(false)
  let controlSignalPollTimer: ReturnType<typeof setInterval> | null = null

  const manualForm = reactive<{
    id: string | null
    name: string
    address: string
    platform: ManualFormPlatform
    labels: string
    note: string
  }>({
    id: null,
    name: '',
    address: '',
    platform: 'ps5',
    labels: '',
    note: '',
  })

  const stateTextMap: Record<HostConnectionState, string> = {
    offline: '离线',
    standby: '待机',
    ready: '就绪',
    connecting: '连接中',
    connected: '已连接',
  }

  const platformTextMap: Record<HostPlatform, string> = {
    unknown: 'Unknown',
    ps4: 'PS4',
    ps5: 'PS5',
  }

  const kindTextMap: Record<HostKind, string> = {
    discovered: '发现',
    registered: '已注册',
    manual: '手动',
  }

  const capabilityTextMap: Record<HostCapability, string> = {
    localNetwork: '局域网',
    remoteNetwork: '远程',
    wakeup: '唤醒',
    registration: '注册',
    streaming: '串流',
    microphone: '麦克风',
    haptics: '触觉',
  }

  const registrationPhaseTextMap: Record<RegistrationPhase, string> = {
    idle: '空闲',
    preparing: '准备中',
    awaitingPin: '等待 PIN',
    submittingCredentials: '提交凭证',
    finalizing: '收尾中',
    completed: '已完成',
    cancelled: '已取消',
    failed: '失败',
  }

  const hostCountLabel = computed(() => `${hosts.value.length} 台主机`)

  const selectedHost = computed(() => {
    if (!selectedHostId.value) {
      return null
    }
    return hosts.value.find(host => host.id === selectedHostId.value) ?? null
  })

  const selectedHostSummary = computed(() => {
    const host = selectedHost.value
    if (!host) {
      return '请选择左侧主机查看详情'
    }
    return `${platformTextMap[host.platform]} · ${kindTextMap[host.kind]} · ${stateTextMap[host.state]}`
  })

  const discoveryStatusLabel = computed(() => {
    if (discovery.value.running) {
      return '扫描进行中'
    }
    if (discovery.value.lastScanAt) {
      return `上次扫描：${new Date(discovery.value.lastScanAt).toLocaleString()}`
    }
    return '尚未开始扫描'
  })

  const activeHostName = computed(() => {
    const hostId = session.value?.activeHostId
    if (!hostId) {
      return '未绑定'
    }
    return hosts.value.find(host => host.id === hostId)?.name ?? '未知主机'
  })

  const pendingHostName = computed(() => {
    const hostId = session.value?.pendingHostId
    if (!hostId) {
      return '无'
    }
    return hosts.value.find(host => host.id === hostId)?.name ?? hostId
  })

  const registrationHostName = computed(() => {
    const hostId = session.value?.registration.hostId ?? session.value?.registrationHostId
    if (!hostId) {
      return '无'
    }
    return hosts.value.find(host => host.id === hostId)?.name ?? hostId
  })

  const registrationPhaseLabel = computed(() => {
    const phase = session.value?.registration.phase ?? 'idle'
    return registrationPhaseTextMap[phase]
  })

  const registrationMessage = computed(() => {
    return session.value?.registration.message || registrationEvent.value?.registration.message || '无'
  })

  const registrationUpdatedAtLabel = computed(() => {
    const updatedAt = session.value?.registration.updatedAt || registrationEvent.value?.registration.updatedAt
    if (!updatedAt) {
      return 'N/A'
    }
    return new Date(updatedAt).toLocaleString()
  })

  const canSubmitRegistrationPin = computed(() => {
    return session.value?.registration.phase === 'awaitingPin'
  })

  const canSubmitRegistrationCredentials = computed(() => {
    return session.value?.registration.phase === 'submittingCredentials'
  })

  const canFinalizeRegistration = computed(() => {
    const phase = session.value?.registration.phase
    return phase === 'finalizing' || phase === 'submittingCredentials'
  })

  const canSubmitControlLoginPin = computed(() => {
    const message = session.value?.message ?? ''
    return session.value?.phase === 'authenticating' && message.includes('login PIN')
  })

  const canReportTransportInterruption = computed(() => {
    const phase = session.value?.phase
    return phase === 'streaming' || phase === 'authenticating'
  })

  const canResumeSession = computed(() => {
    const recovery = session.value?.recovery
    if (!recovery) {
      return false
    }
    return recovery.interrupted && recovery.resumeAttempt < recovery.resumeAttemptLimit
  })

  const canEditControlSignalPinIncorrect = computed(() => {
    return controlSignalType.value === 'loginPinRequested'
  })

  const canEditControlSignalReason = computed(() => {
    return controlSignalType.value === 'transportInterrupted' || controlSignalType.value === 'disconnected'
  })

  function clearGlobalError(): void {
    globalError.value = null
    globalErrorAdvice.value = null
    globalErrorRetryable.value = false
    globalErrorSeverity.value = 'error'
    globalErrorAction.value = null
  }

  function setGlobalErrorMessage(message: string): void {
    globalError.value = message
    globalErrorAdvice.value = null
    globalErrorRetryable.value = false
    globalErrorSeverity.value = 'error'
    globalErrorAction.value = null
  }

  function classifyRpcError(error: unknown, fallback: string): UiErrorHint {
    const rpcError = error as RpcCallError
    if (rpcError?.code === 'APP_REGISTRATION_REJECTED') {
      const details = rpcError.details as { statusCode?: unknown, applicationReason?: unknown } | undefined
      const statusCode = typeof details?.statusCode === 'number' ? details.statusCode : null
      const applicationReason = typeof details?.applicationReason === 'string' ? details.applicationReason : null
      const parts = [
        rpcError.message || '主机拒绝注册请求',
      ]
      if (statusCode !== null) {
        parts.push(`status=${statusCode}`)
      }
      if (applicationReason) {
        parts.push(`reason=${applicationReason}`)
      }
      const retryable = statusCode !== null && (statusCode >= 500 || statusCode === 408 || statusCode === 429)
      return {
        message: parts.join(' | '),
        advice: retryable
          ? '该错误通常可重试，建议检查网络后重新发起注册。'
          : '该错误通常不可直接重试，建议核对账号状态、主机登录态与注册权限。',
        retryable,
        severity: retryable ? 'warning' : 'error',
        action: retryable ? 'retryFinalize' : 'restartRegistration',
      }
    }
    return {
      message: rpcError?.message || fallback,
      advice: null,
      retryable: false,
      severity: 'error',
      action: null,
    }
  }

  function applyRpcErrorToGlobal(error: unknown, fallback: string): void {
    const hint = classifyRpcError(error, fallback)
    globalError.value = hint.message
    globalErrorAdvice.value = hint.advice
    globalErrorRetryable.value = hint.retryable
    globalErrorSeverity.value = hint.severity
    globalErrorAction.value = hint.action
  }

  const globalErrorActionLabel = computed(() => {
    if (globalErrorAction.value === 'retryFinalize') {
      return '重试完成注册'
    }
    if (globalErrorAction.value === 'restartRegistration') {
      return '取消并重新准备注册'
    }
    return null
  })

  const canRunGlobalErrorAction = computed(() => {
    if (sessionActionLoading.value) {
      return false
    }
    if (globalErrorAction.value === 'retryFinalize') {
      return canFinalizeRegistration.value
    }
    if (globalErrorAction.value === 'restartRegistration') {
      return Boolean(session.value?.registration.hostId || selectedHostId.value)
    }
    return false
  })

  const recoveryLastActionTypeLabel = computed(() => {
    if (recoveryLastActionType.value === 'retryFinalize') {
      return '重试完成注册'
    }
    if (recoveryLastActionType.value === 'restartRegistration') {
      return '取消并重新准备注册'
    }
    return 'N/A'
  })

  const recoveryLastActionResultLabel = computed(() => {
    if (recoveryLastActionResult.value === 'success') {
      return '成功'
    }
    if (recoveryLastActionResult.value === 'failed') {
      return '失败'
    }
    return 'N/A'
  })

  const recoveryLastActionAtLabel = computed(() => {
    if (!recoveryLastActionAt.value) {
      return 'N/A'
    }
    return new Date(recoveryLastActionAt.value).toLocaleString()
  })

  const recoveryTargetRegistrationPhaseLabel = computed(() => {
    const phase = recoveryTargetRegistrationPhase.value
    if (!phase) {
      return 'N/A'
    }
    return `${phase} · ${registrationPhaseTextMap[phase]}`
  })

  function markRecoveryActionStart(action: RecoveryActionType): void {
    recoveryActionCount.value += 1
    recoveryLastActionType.value = action
    recoveryLastActionResult.value = null
    recoveryLastActionAt.value = new Date().toISOString()
    recoveryTargetRegistrationPhase.value = null
    recoveryLastActionMessage.value = `执行中：${action === 'retryFinalize' ? '重试完成注册' : '取消并重新准备注册'}`
  }

  function markRecoveryActionSuccess(action: RecoveryActionType): void {
    const phase = session.value?.registration.phase ?? null
    recoveryLastActionType.value = action
    recoveryLastActionResult.value = 'success'
    recoveryLastActionAt.value = new Date().toISOString()
    recoveryTargetRegistrationPhase.value = phase
    recoveryLastActionMessage.value = action === 'retryFinalize'
      ? '已重试完成注册，注册阶段已刷新。'
      : '已取消并重新准备注册，注册流程回到准备阶段。'
  }

  function markRecoveryActionFailed(action: RecoveryActionType, reason: string): void {
    recoveryLastActionType.value = action
    recoveryLastActionResult.value = 'failed'
    recoveryLastActionAt.value = new Date().toISOString()
    recoveryTargetRegistrationPhase.value = null
    recoveryLastActionMessage.value = `恢复动作失败：${reason}`
  }

  async function bootstrap(): Promise<void> {
    loading.value = true
    clearGlobalError()
    try {
      const [resolvedVersion, pingResult, resolvedHosts, resolvedDiscovery, resolvedSession, resolvedSettings] = await Promise.all([
        rpc.app.getVersion(),
        rpc.app.ping({ message: 'host workbench bootstrap' }),
        rpc.hosts.listHosts(),
        rpc.hosts.getDiscoveryStatus(),
        rpc.session.getSnapshot(),
        rpc.settings.getSnapshot(),
      ])

      version.value = resolvedVersion
      pingAt.value = pingResult.at
      hosts.value = resolvedHosts
      discovery.value = resolvedDiscovery
      session.value = resolvedSession
      settings.value = resolvedSettings

      if (!selectedHostId.value || !resolvedHosts.some(host => host.id === selectedHostId.value)) {
        selectedHostId.value = resolvedHosts[0]?.id ?? null
      }
      if (selectedHostId.value) {
        await loadHostDetail(selectedHostId.value)
      }
    }
    catch (error) {
      subtitle.value = '工作台初始化失败'
      version.value = 'unavailable'
      pingAt.value = error instanceof Error ? error.message : String(error)
      setGlobalErrorMessage(pingAt.value)
    }
    finally {
      loading.value = false
    }
  }

  async function loadHostDetail(hostId: string): Promise<void> {
    detailLoading.value = true
    try {
      const detail = await rpc.hosts.getById({ hostId })
      selectedHostDetail.value = detail
      manualForm.id = detail.kind === 'manual' ? detail.id : null
      manualForm.name = detail.kind === 'manual' ? detail.name : ''
      manualForm.address = detail.kind === 'manual' ? (detail.address ?? '') : ''
      manualForm.platform = detail.kind === 'manual' ? detail.platform : 'ps5'
      manualForm.labels = detail.kind === 'manual' ? detail.labels.join(', ') : ''
      manualForm.note = detail.kind === 'manual' ? (detail.note ?? '') : ''
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '读取主机详情失败。')
      selectedHostDetail.value = null
    }
    finally {
      detailLoading.value = false
    }
  }

  async function selectHost(hostId: string): Promise<void> {
    selectedHostId.value = hostId
    try {
      session.value = (await rpc.session.selectHost({ hostId })).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '选择主机失败。')
    }
    await loadHostDetail(hostId)
  }

  async function startRegistration(hostId: string): Promise<void> {
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.startRegistration({ hostId })).snapshot
    }
    catch (error) {
      applyRpcErrorToGlobal(error, '启动注册流程失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function cancelRegistration(): Promise<void> {
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.cancelRegistration()).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '取消注册流程失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function submitRegistrationPin(): Promise<void> {
    if (!registrationPinInput.value.trim()) {
      setGlobalErrorMessage('请先输入注册 PIN。')
      return
    }
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.submitRegistrationPin({ pin: registrationPinInput.value.trim() })).snapshot
    }
    catch (error) {
      applyRpcErrorToGlobal(error, '提交注册 PIN 失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function submitRegistrationCredentials(): Promise<void> {
    if (!registrationCredentialsInput.value.trim()) {
      setGlobalErrorMessage('请先输入凭证 payload。')
      return
    }
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.submitRegistrationCredentials({
        payload: registrationCredentialsInput.value.trim(),
      })).snapshot
    }
    catch (error) {
      applyRpcErrorToGlobal(error, '提交注册凭证失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function finalizeRegistration(): Promise<void> {
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.finalizeRegistration()).snapshot
    }
    catch (error) {
      applyRpcErrorToGlobal(error, '完成注册失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function runGlobalErrorAction(): Promise<void> {
    if (sessionActionLoading.value || !globalErrorAction.value) {
      return
    }
    const action = globalErrorAction.value as RecoveryActionType
    markRecoveryActionStart(action)
    try {
      if (action === 'retryFinalize') {
        await finalizeRegistration()
        if (globalError.value) {
          markRecoveryActionFailed(action, globalError.value)
          return
        }
        markRecoveryActionSuccess(action)
        return
      }

      const hostId = session.value?.registration.hostId || selectedHostId.value
      if (!hostId) {
        const reason = '无法恢复注册：缺少主机标识。'
        setGlobalErrorMessage(reason)
        markRecoveryActionFailed(action, reason)
        return
      }
      await cancelRegistration()
      if (globalError.value) {
        markRecoveryActionFailed(action, globalError.value)
        return
      }
      await startRegistration(hostId)
      if (globalError.value) {
        markRecoveryActionFailed(action, globalError.value)
        return
      }
      markRecoveryActionSuccess(action)
    }
    catch (error) {
      const rpcError = error as RpcCallError
      const reason = rpcError.message || '未知错误'
      setGlobalErrorMessage(reason)
      markRecoveryActionFailed(action, reason)
    }
  }

  async function submitControlLoginPin(): Promise<void> {
    if (!controlLoginPinInput.value.trim()) {
      setGlobalErrorMessage('请先输入控制面登录 PIN。')
      return
    }
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.submitControlLoginPin({
        pin: controlLoginPinInput.value.trim(),
      })).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '提交控制面登录 PIN 失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function connectSelectedHost(hostId: string): Promise<void> {
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.connect({ hostId })).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '发起连接失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function disconnectSession(): Promise<void> {
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.disconnect()).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '断开会话失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function reportTransportInterruption(): Promise<void> {
    if (!interruptionReasonInput.value.trim()) {
      setGlobalErrorMessage('请先输入中断原因。')
      return
    }
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.reportTransportInterruption({
        reason: interruptionReasonInput.value.trim(),
      })).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '上报传输中断失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function resumeSession(): Promise<void> {
    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.resumeSession()).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '恢复会话失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function applyControlSignal(): Promise<void> {
    if (!controlSignalType.value) {
      setGlobalErrorMessage('请先选择控制信号类型。')
      return
    }

    const payload: {
      signalType: ControlSignalType
      pinIncorrect?: boolean
      reason?: string | null
    } = {
      signalType: controlSignalType.value,
    }

    if (canEditControlSignalPinIncorrect.value) {
      payload.pinIncorrect = controlSignalPinIncorrect.value
    }
    if (canEditControlSignalReason.value) {
      const reason = controlSignalReasonInput.value.trim()
      payload.reason = reason ? reason : null
    }

    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.applyControlSignal(payload)).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '注入控制信号失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  async function pollControlSignal(): Promise<void> {
    if (sessionActionLoading.value) {
      return
    }

    sessionActionLoading.value = true
    clearGlobalError()
    try {
      session.value = (await rpc.session.pollControlSignal()).snapshot
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '拉取控制信号失败。')
    }
    finally {
      sessionActionLoading.value = false
    }
  }

  function startControlSignalPolling(): void {
    if (controlSignalPollTimer) {
      return
    }
    controlSignalPollTimer = setInterval(() => {
      void pollControlSignal()
    }, 1000)
  }

  function stopControlSignalPolling(): void {
    if (!controlSignalPollTimer) {
      return
    }
    clearInterval(controlSignalPollTimer)
    controlSignalPollTimer = null
  }

  function toggleAutoPollControlSignal(): void {
    autoPollControlSignal.value = !autoPollControlSignal.value
    if (autoPollControlSignal.value) {
      startControlSignalPolling()
      return
    }
    stopControlSignalPolling()
  }

  async function submitManualHost(): Promise<void> {
    manualSubmitMessage.value = ''
    if (!manualForm.name.trim()) {
      manualSubmitState.value = 'error'
      manualSubmitMessage.value = '请先填写主机名称。'
      return
    }
    if (!manualForm.address.trim()) {
      manualSubmitState.value = 'error'
      manualSubmitMessage.value = '请先填写主机地址。'
      return
    }

    manualSubmitState.value = 'submitting'

    try {
      const labels = manualForm.labels
        .split(',')
        .map(label => label.trim())
        .filter(Boolean)

      const draft: ManualHostDraftDto = {
        id: manualForm.id,
        name: manualForm.name.trim(),
        address: manualForm.address.trim(),
        platform: manualForm.platform,
        labels,
        note: manualForm.note.trim() || null,
      }

      const detail = await rpc.hosts.upsertManual({ draft })

      manualSubmitState.value = 'success'
      manualSubmitMessage.value = manualForm.id ? '手动主机已更新。' : '手动主机已提交，正在刷新列表。'
      await bootstrap()
      selectedHostId.value = detail.id
      selectedHostDetail.value = detail
      manualForm.id = detail.id
    }
    catch (error) {
      const rpcError = error as RpcCallError
      manualSubmitState.value = 'error'
      manualSubmitMessage.value = rpcError.message || '提交失败，请稍后重试。'
    }
  }

  async function deleteSelectedManualHost(): Promise<void> {
    if (!selectedHostDetail.value || selectedHostDetail.value.kind !== 'manual') {
      return
    }

    deletingHost.value = true
    clearGlobalError()

    try {
      await rpc.hosts.delete({ hostId: selectedHostDetail.value.id })
      await bootstrap()
      manualSubmitState.value = 'idle'
      manualSubmitMessage.value = '已删除手动主机。'
      selectedHostDetail.value = null
      manualForm.id = null
      manualForm.name = ''
      manualForm.address = ''
      manualForm.platform = 'ps5'
      manualForm.labels = ''
      manualForm.note = ''
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '删除主机失败。')
    }
    finally {
      deletingHost.value = false
    }
  }

  async function toggleDiscoveryStatus(): Promise<void> {
    updatingDiscovery.value = true
    clearGlobalError()
    try {
      const nextStatus = {
        running: !discovery.value.running,
        lastScanAt: new Date().toISOString(),
      }
      discovery.value = await rpc.hosts.updateDiscoveryStatus({ status: nextStatus })
    }
    catch (error) {
      const rpcError = error as RpcCallError
      setGlobalErrorMessage(rpcError.message || '更新发现状态失败。')
    }
    finally {
      updatingDiscovery.value = false
    }
  }

  onMounted(() => {
    void bootstrap()
    void Promise.all([
      listenEvent('hostsUpdated', payload => {
        hosts.value = payload
        if (selectedHostId.value && !payload.some(host => host.id === selectedHostId.value)) {
          selectedHostId.value = payload[0]?.id ?? null
          selectedHostDetail.value = null
        }
      }),
      listenEvent('discoveryStatusChanged', payload => {
        discovery.value = payload
      }),
      listenEvent('sessionUpdated', payload => {
        session.value = payload
        registrationEvent.value = {
          registration: payload.registration,
          sessionPhase: payload.phase,
        }
      }),
      listenEvent('registrationUpdated', payload => {
        registrationEvent.value = payload
        if (session.value) {
          session.value = {
            ...session.value,
            phase: payload.sessionPhase,
            registration: payload.registration,
            registrationHostId: payload.registration.hostId ?? session.value.registrationHostId,
          }
        }
      }),
    ]).then(disposers => {
      eventDisposers.push(...disposers)
    }).catch(error => {
      console.warn('failed to bind host event listeners', error)
    })
  })

  onUnmounted(() => {
    stopControlSignalPolling()
    for (const dispose of eventDisposers.splice(0, eventDisposers.length)) {
      void dispose()
    }
  })

  return {
    title,
    subtitle,
    version,
    pingAt,
    hosts,
    discovery,
    session,
    registrationEvent,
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
  }
}
