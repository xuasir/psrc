import { computed, onBeforeUnmount, onMounted, reactive, watch } from 'vue'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { rpc } from '../services/rpc'
import { listenEvent } from '../services/events'
import type { AudioDeviceDto, HostDetailDto, HostDiscoveryStatusDto, HostPreferencesDto, HostSummaryDto, ManualHostDraftDto, RuntimeLogStatusDto, SessionSnapshotDto, SettingsSnapshotDto } from '../shared/rpc/contract'
import type { HostPreparationDto, HostPreparationInputDto, RemotePairingSnapshotDto } from '../shared/rpc/pairing'
import type { ConnectionRoute, PlaybackSnapshotDto, PlayerActionDto, PlayerConfigDto } from '../shared/rpc/playback'
import { playbackActive, playbackLabels } from '../shared/rpc/playback'
import type { AccountSnapshotDto } from '../shared/rpc/account'
import type { ProfilesSnapshotDto, VideoTarget } from '../shared/rpc/settings'

export function useWorkbench() {
  const state = reactive({
    page: 'hosts' as 'hosts' | 'remote' | 'controller' | 'settings' | 'player',
    settingsRoute: 'video' as 'general' | 'video' | 'audioNetwork' | 'profiles' | 'consoles' | 'diagnostics' | 'about',
    hostSubpage: null as null | 'edit' | 'addresses' | 'pin',
    initialized: false,
    version: '', hosts: [] as HostSummaryDto[], candidates: [] as HostSummaryDto[], selected: null as HostDetailDto | null,
    hostPreferences: {} as Record<string, HostPreferencesDto>,
    discovery: { running: false } as HostDiscoveryStatusDto,
    discoveryError: null as string | null,
    session: null as SessionSnapshotDto | null, playback: null as PlaybackSnapshotDto | null,
    config: null as PlayerConfigDto | null, configDirty: false,
    profiles: null as ProfilesSnapshotDto | null, videoTarget: 'local' as VideoTarget,
    packetLossWarningPercent: 35, showStatsOverlay: false,
    closeContext: null as 'app' | 'stream' | null,
    remotePairing: null as RemotePairingSnapshotDto | null,
    settings: null as SettingsSnapshotDto | null,
    runtimeLogs: null as RuntimeLogStatusDto | null,
    account: null as AccountSnapshotDto | null, route: 'direct' as ConnectionRoute,
    audioDevices: [] as AudioDeviceDto[], settingsDirty: false,
    autoSaveStatus: '' as '' | 'saving' | 'saved',
    busy: new Set<string>(), error: '', notice: '', search: '',
    hostDetailOpen: false, addHostOpen: false, addHostInitialId: '', addHostRePair: false,
    manualOpen: false, manual: emptyManual(),
    pairing: { open: false, target: null as HostDetailDto | null, preparation: null as HostPreparationDto | null, input: emptyPreparation(), account: '', pin: '', completed: false },
    wakingHostId: '', pin: '', keyboard: '',
  })
  const active = computed(() => playbackActive(state.playback))
  const remotePairingActive = computed(() => !!state.remotePairing && ['opening', 'connecting', 'registering', 'cleaning'].includes(state.remotePairing.stage))
  const activeProfile = computed(() => state.profiles?.profiles.find(profile => profile.id === state.profiles?.activeProfileId))
  const visibleHosts = computed(() => state.hosts.filter(host => !state.hostPreferences[host.id]?.hidden && `${host.name} ${host.address ?? ''}`.toLowerCase().includes(state.search.toLowerCase())))
  const playbackLabel = computed(() => playbackLabels[state.playback?.phase ?? 'idle'])
  const lossPercent = computed(() => {
    const counters = state.playback?.counters
    const total = (counters?.received ?? 0) + (counters?.lost ?? 0)
    return total ? (counters?.lost ?? 0) * 100 / total : 0
  })
  const lossWarning = computed(() => active.value && lossPercent.value >= (activeProfile.value?.audioNetwork.packetLossWarningPercent ?? 35))
  const connectionHint = computed(() => {
    const host = state.selected
    if (!host) return '添加主机，开启远程游玩后开始配对。'
    if (state.route === 'direct') return host.registrationRecord
      ? host.state === 'standby' ? '连接时将唤醒主机，并等待主机就绪。' : '使用已保存的配对凭据连接主机。'
      : '首次连接需要输入主机显示的 8 位配对码。'
    if (!state.account?.signedIn) return '登录 PSN 后可使用异地连接。'
    if (host.platform === 'ps4') return host.registrationRecord?.target?.profile === 'ps4V10'
      ? '通过 PSN 连接账号的主 PS4。' : 'PS4 异地连接需要先在局域网完成 PS4 8.0 及以上主机配对。'
    const device = state.account.devices.find(device => device.hostId === host.id)
    return device?.remotePlayEnabled ? '通过 PSN 建立异地连接。' : '请查询 PSN 主机，并在目标 PS5 开启远程游玩。'
  })
  const hostLabels = { offline: '离线', standby: '待机', ready: '就绪', connecting: '连接中', connected: '已连接' }
  const unlisten: UnlistenFn[] = []
  let disposed = false, selection = 0, wakeOperation = 0, pairingOperation = 0, preparationOperation = 0
  let autoConnectAttempted = false
  let settingsTimer: ReturnType<typeof setTimeout> | undefined
  let configTimer: ReturnType<typeof setTimeout> | undefined
  let autoSaveResetTimer: ReturnType<typeof setTimeout> | undefined
  function markAutoSaved() {
    state.autoSaveStatus = 'saved'
    if (autoSaveResetTimer) clearTimeout(autoSaveResetTimer)
    autoSaveResetTimer = setTimeout(() => {
      autoSaveResetTimer = undefined
      if (!disposed && state.autoSaveStatus === 'saved') state.autoSaveStatus = ''
    }, 2200)
  }
  async function perform<T>(name: string, operation: () => Promise<T>): Promise<T | undefined> {
    if (state.busy.has(name)) return
    state.busy.add(name); state.error = ''
    try { return await operation() }
    catch (error) { state.error = error instanceof Error ? error.message : String(error) }
    finally { state.busy.delete(name) }
  }
  function applyPlayback(snapshot: PlaybackSnapshotDto) {
    if (state.playback && snapshot.generation < state.playback.generation) return
    if (state.playback?.keyboardText !== snapshot.keyboardText) state.keyboard = snapshot.keyboardText ?? ''
    if (state.playback?.generation !== snapshot.generation) state.pin = ''
    state.playback = snapshot
  }
  async function refreshSelected() {
    if (!state.selected) return
    const id = state.selected.id
    const detail = await rpc.hosts.getById({ hostId: id })
    if (state.selected?.id === id) state.selected = detail
  }
  async function refresh() {
    await perform('refresh', async () => {
      const [version, library, discovery, session, playback, settings, account, runtimeLogs, profiles, preferences, remotePairing, discoveryError] = await Promise.all([
        rpc.app.getVersion(), rpc.hosts.getLibrary(), rpc.hosts.getDiscoveryStatus(),
        rpc.session.getSnapshot(), rpc.session.getPlayback(), rpc.settings.getSnapshot(),
        rpc.account.getSnapshot(), rpc.app.getLogStatus(),
        rpc.settings.getProfiles(),
        rpc.hosts.getPreferences(),
        rpc.session.getRemotePairing(),
        rpc.hosts.getDiscoveryError(),
      ])
      state.version = version; state.hosts = library.hosts; state.candidates = library.candidates; state.discovery = discovery
      state.session = session; state.settings = settings; state.account = account; applyPlayback(playback)
      state.runtimeLogs = runtimeLogs
      state.profiles = profiles
      state.hostPreferences = preferences
      state.remotePairing = remotePairing
      state.discoveryError = discoveryError
      if (playbackActive(playback)) {
        const host = library.hosts.find(host => host.id === playback.hostId)
        state.videoTarget = host?.platform === 'ps4' ? 'ps4' : playback.route === 'direct' ? 'local' : 'ps5'
      }
      if (!state.configDirty) await loadProfileConfig()
      if (!state.initialized && state.page === 'hosts') state.page = settings.startupPage ?? 'hosts'
      state.initialized = true
      if (state.selected) await refreshSelected()
      else if (visibleHosts.value[0]) await selectHost(visibleHosts.value[0].id)
    })
  }
  let libraryRequest = 0
  async function refreshHostLibrary() {
    const request = ++libraryRequest
    const [library, preferences] = await Promise.all([rpc.hosts.getLibrary(), rpc.hosts.getPreferences()])
    if (request !== libraryRequest || disposed) return
    state.hosts = library.hosts; state.candidates = library.candidates; state.hostPreferences = preferences
    if (state.selected && !library.hosts.some(host => host.id === state.selected?.id)) {
      state.selected = null; state.hostDetailOpen = false
    }
    await refreshSelected()
  }
  function openAddHost(hostId = '', rePair = false) {
    if (active.value || remotePairingActive.value || state.busy.has('pair') || state.busy.has('connect')) return
    state.error = ''; state.addHostInitialId = hostId; state.addHostRePair = rePair
    state.hostSubpage = null; state.page = 'hosts'; state.addHostOpen = true
  }
  async function openHostDetail(hostId: string) {
    const host = await selectHost(hostId)
    if (host) { state.addHostOpen = false; state.hostSubpage = null; state.hostDetailOpen = true; state.page = 'hosts' }
  }
  function openHostSubpage(subpage: 'edit' | 'addresses' | 'pin') {
    if (!state.selected) return
    if (subpage === 'edit') {
      const host = state.selected
      state.manual = { id: host.id, name: host.name, address: host.address ?? '', platform: host.platform, labels: [...host.labels], note: host.note ?? '' }
    }
    state.error = ''; state.hostSubpage = subpage
  }
  function closeHostSubpage() { state.hostSubpage = null; state.error = '' }
  async function refreshDiscovery() {
    await perform('discovery', async () => {
      state.discovery = await rpc.hosts.updateDiscoveryStatus({ status: { ...state.discovery, running: true } })
    })
    if (state.account?.signedIn) await refreshDevices()
  }
  async function selectHost(hostId: string) {
    const request = ++selection
    return await perform(`select-${hostId}`, async () => {
      const detail = await rpc.hosts.getById({ hostId })
      if (detail.id !== hostId) throw new Error('主机查询结果与所选目标不一致，请重新选择主机')
      if (request === selection && !disposed) {
        state.selected = detail; state.route = detail.address ? 'direct' : 'psn'
        return detail
      }
    })
  }
  async function startHost(hostId: string, route?: ConnectionRoute) {
    const host = state.selected?.id === hostId ? state.selected : await selectHost(hostId)
    if (!host || state.selected?.id !== host.id) return
    if (!host.registrationRecord) { openAddHost(host.id); return }
    const resolvedRoute = route ?? (host.address ? 'direct' : 'psn')
    state.route = resolvedRoute
    if (resolvedRoute === 'psn' && !state.account?.signedIn) { await login(); return }
    if (resolvedRoute === 'psn' && host.platform === 'ps5' && !state.account?.devices.some(device => device.hostId === host.id)) {
      await refreshDevices(); if (state.error) return
    }
    await start(resolvedRoute)
  }
  async function toggleDiscovery() {
    await perform('discovery', async () => {
      state.discovery = await rpc.hosts.updateDiscoveryStatus({ status: { ...state.discovery, running: !state.discovery.running } })
    })
  }
  function openManual(host?: HostDetailDto) {
    if (!host) { openAddHost(); return }
    state.selected = host
    state.page = 'hosts'; state.hostDetailOpen = true
    openHostSubpage('edit')
  }
  async function saveManual() {
    await perform('manual', async () => {
      state.selected = await rpc.hosts.upsertManual({ draft: { ...state.manual, name: state.manual.name.trim(), address: state.manual.address.trim() } })
      state.route = state.selected.address ? 'direct' : 'psn'
      await refreshHostLibrary(); state.manualOpen = false; state.hostSubpage = null; state.notice = '主机已保存'
    })
  }
  async function addDirectAddress(rawAddress: string) {
    const host = state.selected
    if (!host || active.value) return false
    const result = await perform('host-address', async () => {
      const validated = await rpc.hosts.validateAddress({ address: rawAddress.trim() })
      const existing = state.hostPreferences[host.id]?.directAddresses ?? []
      const nextList = [...new Set([validated, ...(host.address ? [host.address] : []), ...existing])]
      await rpc.hosts.upsertManual({ draft: { id: host.id, name: host.name, address: validated, platform: host.platform, labels: host.labels, note: host.note } })
      const pref = state.hostPreferences[host.id] ?? { hidden: false, autoConnect: false }
      state.hostPreferences = await rpc.hosts.updatePreferences({ hostId: host.id, preferences: { ...pref, directAddresses: nextList } })
      await refreshHostLibrary()
      if (state.selected?.id === host.id) state.route = 'direct'
      state.notice = '连接地址已添加'
      return true
    })
    return !!result
  }
  async function selectDirectAddress(address: string) {
    const host = state.selected
    if (!host || active.value) return
    await perform('host-address', async () => {
      await rpc.hosts.upsertManual({ draft: { id: host.id, name: host.name, address, platform: host.platform, labels: host.labels, note: host.note } })
      await refreshHostLibrary(); if (state.selected?.id === host.id) state.route = 'direct'
    })
  }
  async function removeDirectAddress(address: string) {
    const host = state.selected
    if (!host || active.value) return
    await perform('host-address', async () => {
      const existing = state.hostPreferences[host.id]?.directAddresses ?? []
      const remaining = [...new Set([host.address, ...existing].filter((item): item is string => !!item && item !== address))]
      const nextAddress = remaining[0] ?? ''
      const pref = state.hostPreferences[host.id] ?? { hidden: false, autoConnect: false }
      state.hostPreferences = await rpc.hosts.updatePreferences({ hostId: host.id, preferences: { ...pref, directAddresses: remaining } })
      if (host.address === address) {
        await rpc.hosts.upsertManual({ draft: { id: host.id, name: host.name, address: nextAddress, platform: host.platform, labels: host.labels, note: host.note } })
      }
      await refreshHostLibrary()
      if (state.selected?.id === host.id) state.route = state.selected.address ? 'direct' : 'psn'
      state.notice = '连接地址已移除'
    })
  }
  async function deleteHost() {
    if (!state.selected) return
    const id = state.selected.id
    await perform('delete', async () => {
      await rpc.hosts.delete({ hostId: id }); state.selected = null
      await refreshHostLibrary(); state.hostDetailOpen = false; state.notice = '主机记录已删除'
      state.hostPreferences = await rpc.hosts.getPreferences()
    })
  }
  async function updateHostPreferences(hostId: string, patch: Partial<HostPreferencesDto>) {
    await perform('host-preferences', async () => {
      const preferences = { ...(state.hostPreferences[hostId] ?? { hidden: false, autoConnect: false }), ...patch }
      state.hostPreferences = await rpc.hosts.updatePreferences({ hostId, preferences })
      if (state.selected && state.hostPreferences[state.selected.id]?.hidden) {
        state.selected = null
        const next = visibleHosts.value[0]; if (next) await selectHost(next.id)
      }
      state.notice = '主机偏好已保存'
    })
  }
  async function autoConnect() {
    if (autoConnectAttempted || !state.initialized || active.value || remotePairingActive.value || state.busy.size || state.pairing.open || state.manualOpen || state.addHostOpen || disposed) return
    const host = state.hosts.find(host => state.hostPreferences[host.id]?.autoConnect && !state.hostPreferences[host.id]?.hidden)
    if (!host || (host.address && !['ready', 'standby'].includes(host.state))) return
    if (!host.address && !state.account?.signedIn) return
    autoConnectAttempted = true
    if (!host.address && host.platform === 'ps5' && !state.account?.devices.some(device => device.hostId === host.id)) {
      await refreshDevices()
      if (state.error || disposed) return
    }
    const selected = await selectHost(host.id)
    if (selected && !disposed) await start()
  }
  async function wake(hostId: string): Promise<boolean> {
    const operation = ++wakeOperation
    state.wakingHostId = hostId
    try {
      await rpc.hosts.wakeHost({ hostId })
      // 单播确认既定目标，手动地址和广播发现使用同一 Rust DDP 主线。
      const deadline = performance.now() + 20_000
      while (performance.now() < deadline) {
        if (disposed || operation !== wakeOperation) return false
        const ready = await rpc.hosts.probeReady({ hostId })
        if (disposed || operation !== wakeOperation) return false
        if (ready) return true
        await new Promise(resolve => setTimeout(resolve, 500))
      }
      throw new Error('唤醒已发送，等待主机就绪超时。请确认主机网络和远程启动设置。')
    }
    finally { if (operation === wakeOperation) state.wakingHostId = '' }
  }
  function cancelWake() { wakeOperation++; state.wakingHostId = '' }
  async function wakeSelected() {
    const hostId = state.selected?.id
    if (hostId) await perform('wake', async () => { if (await wake(hostId)) state.notice = '主机已就绪，可以开始连接' })
  }
  async function openPairing(target: HostDetailDto | null = state.selected, prepare = true) {
    if (!target || state.busy.has('pair') || state.busy.has('cancel-pair')) return
    pairingOperation++
    state.pairing = { open: true, target, preparation: null, input: emptyPreparation(), account: '', pin: '', completed: false }
    state.pairing.input.profile = target.registrationRecord?.target?.profile ?? (target.platform === 'ps5' ? 'ps5V1' : 'ps4V10')
    state.pairing.account = state.account?.accountId ?? ''
    if (prepare && target.id) await preparePairing()
  }
  async function preparePairing() {
    if (!state.pairing.target?.id) return
    const operation = pairingOperation, request = ++preparationOperation, hostId = state.pairing.target.id, dialog = state.pairing
    await perform(`prepare-${request}`, async () => {
      const current = () => operation === pairingOperation && request === preparationOperation && dialog.open && !disposed
      try {
        const preparation = await rpc.session.prepareRegistration({ hostId, input: dialog.input })
        if (!current()) return
        dialog.preparation = preparation
        if (preparation.profile) dialog.input.profile = preparation.profile
      }
      catch (error) { if (current()) throw error }
    })
  }
  async function pair() {
    if (!state.pairing.target?.id || active.value) return
    const hostId = state.pairing.target.id, operation = pairingOperation, dialog = state.pairing
    const input = { ...dialog.input, confirmations: { ...dialog.input.confirmations } }
    const pin = dialog.pin, account = dialog.account.trim()
    const current = () => operation === pairingOperation && dialog.open && !disposed
    await perform('pair', async () => {
      let started = false, completed = false
      try {
        if (!/^\d{8}$/.test(pin)) throw new Error('请输入主机显示的 8 位配对 PIN')
        if (!account) throw new Error('请输入配对账号标识')
        if (state.session?.phase === 'registering') state.session = (await rpc.session.cancelRegistration()).snapshot
        if (!current()) return
        const preparation = await rpc.session.prepareRegistration({ hostId, input })
        if (!current()) return
        dialog.preparation = preparation
        if (!preparation.ready) throw new Error('请完成主机准备确认，并等待主机就绪')
        const begin = await rpc.session.startRegistration({ hostId, input })
        started = true
        if (!current()) return
        state.session = begin.snapshot
        const submitted = await rpc.session.submitRegistrationPin({ pin })
        if (!current()) return
        state.session = submitted.snapshot
        const credentials = await rpc.session.submitRegistrationCredentials({ payload: account })
        if (!current()) return
        state.session = credentials.snapshot
        const finalized = await rpc.session.finalizeRegistration()
        completed = true
        if (!current()) return
        state.session = finalized.snapshot
        dialog.pin = ''; dialog.account = ''; dialog.completed = true
        state.notice = '配对已完成，凭据已存入系统钥匙串'
        await refreshHostLibrary()
      }
      catch (error) { if (current()) throw error }
      finally {
        // 每个异步步骤结束后复核取消；失败和迟到的开始响应均释放旧注册流程。
        if (started && !completed) state.session = (await rpc.session.cancelRegistration()).snapshot
      }
    })
  }
  async function closePairing() {
    pairingOperation++
    state.pairing.open = false; state.pairing.pin = ''; state.pairing.account = ''
    if ((state.busy.has('pair') && !state.pairing.completed) || state.session?.phase === 'registering') await perform('cancel-pair', async () => { state.session = (await rpc.session.cancelRegistration()).snapshot })
  }
  async function start(route: ConnectionRoute = state.route, deviceId?: string) {
    if (remotePairingActive.value) { state.error = '请等待自动配对结束或取消配对'; return }
    const host = state.selected
    if (!host || active.value || !state.config || state.busy.has('connect') || state.wakingHostId) return
    if (route === 'direct' && !host.registrationRecord) { openAddHost(host.id); return }
    await perform('connect', async () => {
      if (state.playback?.supported === false) throw new Error('当前平台的串流播放后端正在接入，请使用已支持的 macOS 或 Windows 版本')
      if (route === 'psn') {
        if (!state.account?.signedIn) throw new Error('请登录 PSN 后连接远程主机')
        deviceId ??= state.account.devices.find(device => device.hostId === host.id)?.deviceId
        if (host.platform === 'ps5' && !deviceId) throw new Error('请从 PSN 账号页查询并选择远程 PS5')
        if (host.platform === 'ps5' && !state.account.devices.some(device => device.hostId === host.id && device.deviceId === deviceId && device.remotePlayEnabled)) throw new Error('请在目标 PS5 设置中开启远程游玩，并重新查询主机')
        if (host.platform === 'ps4' && host.registrationRecord?.target?.profile !== 'ps4V10') throw new Error('PS4 远程连接需要先完成 PS4 8.0 及以上主机的局域网配对')
      }
      if (state.configDirty) {
        await saveConfig()
        if (state.configDirty) return
      }
      await loadProfileConfig(host.platform === 'ps4' ? 'ps4' : route === 'direct' ? 'local' : 'ps5')
      applyPlayback(await rpc.session.startStreaming({ hostId: host.id, route, deviceId }))
      state.configDirty = false; state.page = 'player'
    })
  }
  async function action(request: PlayerActionDto) {
    if (!state.playback) return
    await perform('player', async () => {
      const response = await rpc.session.playerAction({ generation: state.playback!.generation, request })
      // 排队确认返回操作前快照；实际变化由后端事件发布，重建的新代次立即接管。
      if (response.generation > (state.playback?.generation ?? 0)) applyPlayback(response)
    })
  }
  async function endSession(putToSleep: boolean) {
    if (state.closeContext === 'app') {
      await perform('player', () => rpc.app.confirmExit({ put_to_sleep: putToSleep }))
    } else await action({ action: 'stop', putToSleep })
    if (!state.error) state.closeContext = null
  }
  async function saveConfig(silent = false) {
    if (!state.config || !state.playback) return
    if (configTimer) { clearTimeout(configTimer); configTimer = undefined }
    state.autoSaveStatus = 'saving'
    await perform('config', async () => {
      const submitted = { ...state.config! }
      const warning = state.packetLossWarningPercent, stats = state.showStatsOverlay
      state.profiles = await rpc.settings.updateProfileConfig({ target: state.videoTarget, config: submitted, warning, stats })
      // 档案先持久化；播放中的显示和音频沿既有配置通道实时应用。
      if (active.value) {
        const snapshot = await rpc.session.configurePlayer({ generation: state.playback!.generation, config: submitted })
        const latest = state.playback
        if (latest?.generation === snapshot.generation) applyPlayback({ ...latest, config: snapshot.config })
        else if (!latest || snapshot.generation > latest.generation) applyPlayback(snapshot)
      }
      state.configDirty = JSON.stringify(state.config) !== JSON.stringify(submitted) || state.packetLossWarningPercent !== warning || state.showStatsOverlay !== stats
      if (!state.configDirty) {
        markAutoSaved()
        if (!silent) state.notice = '配置档案已保存'
      }
    })
    if (state.error) state.autoSaveStatus = ''
  }
  async function loadProfileConfig(target: VideoTarget = state.videoTarget) {
    const config = await rpc.settings.getProfileConfig({ target })
    state.videoTarget = target
    state.config = config
    state.packetLossWarningPercent = activeProfile.value?.audioNetwork.packetLossWarningPercent ?? 35
    state.showStatsOverlay = activeProfile.value?.audioNetwork.showStatsOverlay ?? false
    state.configDirty = false
  }
  async function selectVideoTarget(target: VideoTarget) {
    if (active.value) { state.error = '请结束串流后切换视频分档'; return }
    if (state.configDirty) { await saveConfig(true); if (state.configDirty) return }
    await perform('profile', () => loadProfileConfig(target))
  }
  async function changeProfile(action: 'create' | 'select' | 'delete', value: string) {
    if (active.value) { state.error = '请结束串流后管理档案'; return }
    if (state.configDirty) { await saveConfig(true); if (state.configDirty) return }
    return await perform('profile', async () => {
      state.profiles = action === 'create' ? await rpc.settings.createProfile({ name: value })
        : action === 'select' ? await rpc.settings.selectProfile({ id: value }) : await rpc.settings.deleteProfile({ id: value })
      state.config = null
      await loadProfileConfig(); state.notice = '配置档案已更新'
      return true
    })
  }
  async function exportSettings() {
    await perform('profile', async () => {
      const { path } = await rpc.settings.exportSettings()
      state.notice = `配置已导出：${path}`
    })
  }
  async function importSettings(json: string) {
    if (active.value) { state.error = '请结束串流后导入配置'; return }
    if (state.settingsDirty) { await saveSettings(true); if (state.settingsDirty) return }
    if (state.configDirty) { await saveConfig(true); if (state.configDirty) return }
    return await perform('profile', async () => {
      const imported = await rpc.settings.importSettings({ json })
      state.settings = imported.general; state.profiles = imported.profiles
      await loadProfileConfig(); state.notice = '配置已导入'
      return true
    })
  }
  function editConfig() {
    state.configDirty = true
    state.autoSaveStatus = 'saving'
    if (configTimer) clearTimeout(configTimer)
    configTimer = setTimeout(() => { configTimer = undefined; if (!disposed && state.configDirty) void saveConfig(true) }, 350)
  }
  function editSettings() {
    state.settingsDirty = true
    state.autoSaveStatus = 'saving'
    if (settingsTimer) clearTimeout(settingsTimer)
    settingsTimer = setTimeout(() => { settingsTimer = undefined; if (!disposed && state.settingsDirty) void saveSettings(true) }, 350)
  }
  async function submitPin() {
    const pin = state.pin.trim()
    if (!/^\d{4}$/.test(pin)) { state.error = '请输入 4 位主机登录 PIN'; return }
    await action({ action: 'submitPin', pin }); state.pin = ''
  }
  async function submitKeyboard(accept: boolean) {
    if (accept) await action({ action: 'setKeyboardText', text: state.keyboard })
    if (!state.error) await action({ action: 'closeKeyboard', accept })
  }
  async function login() { await perform('account', async () => { state.account = await rpc.account.beginLogin() }) }
  async function cancelLogin() { await perform('account', async () => { state.account = await rpc.account.cancelLogin() }) }
  async function logout() { await perform('account', async () => { state.account = await rpc.account.logout(); state.notice = 'PSN 账号已退出' }) }
  async function refreshDevices() {
    await perform('devices', async () => { state.account = await rpc.account.refreshDevices(); await refreshHostLibrary() })
  }
  async function connectDevice(hostId: string, deviceId?: string) {
    const host = await selectHost(hostId)
    // 只有本次选中成功的目标才能进入连接，迟到响应与选择失败保持原会话。
    if (host && state.selected?.id === host.id) await start('psn', deviceId)
  }
  async function pairRemote(hostId: string, deviceId: string) {
    await perform('remote-pair', async () => {
      state.remotePairing = { hostId, stage: 'opening', message: null }
      try {
        await rpc.session.pairRemote({ hostId, deviceId })
        await refreshHostLibrary()
        state.notice = '远程配对已完成，凭据已存入系统凭据库'
      } finally { state.remotePairing = await rpc.session.getRemotePairing() }
    })
  }
  async function cancelRemotePairing() { await perform('cancel-remote-pair', () => rpc.session.cancelRemotePairing()) }
  function openSettings(route: typeof state.settingsRoute) { state.settingsRoute = route; state.page = 'settings' }
  async function audioDevices() {
    await perform('audio-devices', async () => {
      state.audioDevices = await rpc.settings.getAudioDevices()
    })
  }
  async function saveSettings(silent = false) {
    if (!state.settings) return
    if (settingsTimer) { clearTimeout(settingsTimer); settingsTimer = undefined }
    state.autoSaveStatus = 'saving'
    await perform('settings', async () => {
      const submitted = { ...state.settings! }
      const saved = await rpc.settings.update({ settings: submitted })
      state.settingsDirty = JSON.stringify(state.settings) !== JSON.stringify(submitted)
      if (!state.settingsDirty) {
        state.settings = saved
        markAutoSaved()
        if (!silent) state.notice = '界面设置已保存'
      }
    })
    if (state.error) state.autoSaveStatus = ''
  }
  async function exportDiagnostics() {
    await perform('diagnostics', async () => { const result = await rpc.app.exportDiagnostics(); state.notice = `诊断已导出：${result.path}` })
  }
  async function openLogs() {
    await perform('runtime-logs', async () => {
      state.runtimeLogs = await rpc.app.getLogStatus()
      await rpc.app.openLogsDirectory()
    })
  }
  watch(() => state.settings?.theme, theme => {
    document.documentElement.dataset.theme = theme ?? 'system'
  }, { immediate: true })
  watch(() => state.settings?.language, language => { document.documentElement.lang = language ?? 'zh-CN' }, { immediate: true })
  onMounted(async () => {
    try {
      const listeners = [
        listenEvent('hostsUpdated', () => { void refreshHostLibrary().then(autoConnect).catch(() => {}) }),
        listenEvent('discoveryStatusChanged', discovery => { state.discovery = discovery }),
        listenEvent('discoveryFailure', error => { state.discoveryError = error }),
        listenEvent('sessionUpdated', session => { state.session = session }),
        listenEvent('playbackUpdated', applyPlayback),
        listenEvent('controllerMenu', () => { state.page = 'player' }),
        listenEvent('closeRequested', request => { state.closeContext = request.context; state.page = 'player' }),
        listenEvent('remotePairingUpdated', snapshot => { state.remotePairing = snapshot }),
        listenEvent('accountUpdated', account => { state.account = account }),
      ]
      for (const listener of listeners) { const stop = await listener; if (disposed) stop(); else unlisten.push(stop) }
      if (!disposed) { await refresh(); await autoConnect() }
    }
    catch (error) { state.error = error instanceof Error ? error.message : String(error) }
  })
  onBeforeUnmount(() => { disposed = true; pairingOperation++; cancelWake(); if (settingsTimer) clearTimeout(settingsTimer); if (configTimer) clearTimeout(configTimer); if (autoSaveResetTimer) clearTimeout(autoSaveResetTimer); unlisten.forEach(stop => stop()) })
  return { state, active, remotePairingActive, activeProfile, lossPercent, lossWarning, visibleHosts, playbackLabel, connectionHint, hostLabels, perform, refresh, refreshHostLibrary, openAddHost, openHostDetail, openHostSubpage, closeHostSubpage, refreshDiscovery, selectHost, startHost, toggleDiscovery, openManual, saveManual, selectDirectAddress, addDirectAddress, removeDirectAddress, deleteHost, updateHostPreferences, wakeSelected, cancelWake, openPairing, preparePairing, pair, closePairing, start, action, endSession, saveConfig, editConfig, editSettings, selectVideoTarget, changeProfile, exportSettings, importSettings, submitPin, submitKeyboard, login, cancelLogin, logout, refreshDevices, connectDevice, pairRemote, cancelRemotePairing, openSettings, audioDevices, saveSettings, exportDiagnostics, openLogs }
}
function emptyManual(): ManualHostDraftDto { return { name: '', address: '', platform: 'ps5', labels: [], note: '' } }
function emptyPreparation(): HostPreparationInputDto {
  return { profile: null, accountKind: 'accountId', replaceExisting: false, confirmations: { remotePlayEnabled: false, accountMatches: false, pairingScreenOpen: false, consoleReady: false } }
}
export type Workbench = ReturnType<typeof useWorkbench>
