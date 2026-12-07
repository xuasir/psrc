import { computed, onBeforeUnmount, onMounted, reactive, ref, watch } from 'vue'
import type { Workbench } from './useWorkbench'
import type { HostDetailDto, HostPlatform, HostSummaryDto } from '../shared/rpc/contract'
import { rpc } from '../services/rpc'

export function useAddHost(w: Workbench) {
  const s = w.state
  const a = reactive({ step: 1, mode: 'automatic', address: '', name: '', platform: 'ps5' as HostPlatform,
    target: null as HostDetailDto | null, method: 'code', associateWith: '', globalIdentity: true,
    busy: false, confirmsExit: false, error: '' })
  const registered = ref<HostDetailDto[]>([])
  const owned = new Set<string>()
  let generation = 0, disposed = false, pending: Promise<void> | undefined
  const lan = computed(() => s.candidates.filter(host => !host.id.startsWith('psn-') && ['ready', 'standby'].includes(host.state)))
  const psn = computed(() => s.candidates.filter(host => s.account?.devices.some(device => device.hostId === host.id)))
  // 同台主机若同时出现在局域网与 PSN 发现结果中，按稳定 id 合并为一张候选卡，消除选择困惑。
  const unifiedCandidates = computed(() => {
    const byId = new Map<string, { host: HostSummaryDto; hasLan: boolean; hasPsn: boolean; alreadySaved: boolean; remotePlayEnabled: boolean | null }>()
    const savedIds = new Set(s.hosts.map(host => host.id))
    for (const host of lan.value) {
      byId.set(host.id, { host, hasLan: true, hasPsn: false, alreadySaved: savedIds.has(host.id), remotePlayEnabled: null })
    }
    for (const host of psn.value) {
      const dev = s.account?.devices.find(item => item.hostId === host.id)
      const existing = byId.get(host.id)
      if (existing) {
        existing.hasPsn = true
        existing.remotePlayEnabled = dev?.remotePlayEnabled ?? null
      } else {
        byId.set(host.id, { host, hasLan: false, hasPsn: true, alreadySaved: savedIds.has(host.id), remotePlayEnabled: dev?.remotePlayEnabled ?? null })
      }
    }
    return [...byId.values()].sort((left, right) => {
      if (left.alreadySaved !== right.alreadySaved) return left.alreadySaved ? 1 : -1
      if (left.hasLan !== right.hasLan) return left.hasLan ? -1 : 1
      return left.host.name.localeCompare(right.host.name)
    })
  })
  const device = computed(() => s.account?.devices.find(device => device.hostId === a.target?.id))
  const offersRemote = computed(() => a.target?.platform === 'ps5' && (a.target.id.startsWith('psn-') || !!device.value || !!s.hostPreferences[a.target.id]?.psnHostId))
  const alreadyPaired = computed(() => !!a.target?.registrationRecord && !s.addHostRePair)
  const eligible = computed(() => registered.value.filter(host => host.id !== a.target?.id && host.platform === a.target?.platform
    && (!a.target?.id.startsWith('psn-') || (!!device.value && !!s.account?.accountId && host.registrationRecord?.target?.psnAccountId === s.account.accountId))))
  const remoteBlocker = computed(() => !s.account?.signedIn ? '登录 PSN 后可使用异地连接。'
    : !device.value ? '请查询 PSN 主机，并在目标 PS5 开启远程游玩。'
    : !device.value.remotePlayEnabled ? '请在目标 PS5 设置中开启远程游玩，并重新查询主机' : '')
  const usesOnlineId = computed(() => ['ps4V8', 'ps4V9'].includes(s.pairing.input.profile ?? ''))
  const normalizedPin = computed(() => s.pairing.pin.replace(/\D/g, '').slice(0, 8))
  const inputValid = computed(() => {
    if (!/^\d{8}$/.test(normalizedPin.value)) return false
    if (usesOnlineId.value) return !!s.pairing.account.trim()
    try { return atob(s.pairing.account.trim()).length === 8 } catch { return false }
  })
  const pairedBusy = computed(() => s.busy.has('pair') || s.busy.has('remote-pair') || s.busy.has('cancel-pair') || s.busy.has('cancel-remote-pair'))
  const busy = computed(() => a.busy || pairedBusy.value)

  function fillIdentity() {
    s.pairing.input.accountKind = usesOnlineId.value ? 'onlineId' : 'accountId'
    if (a.globalIdentity) s.pairing.account = (usesOnlineId.value ? s.account?.onlineId : s.account?.accountId) ?? ''
  }
  watch(() => [s.account?.accountId, s.account?.onlineId, s.pairing.input.profile, a.globalIdentity], fillIdentity)
  function run(operation: (current: () => boolean) => Promise<void>) {
    if (a.busy || disposed) return Promise.resolve()
    a.busy = true; a.error = ''; s.error = ''
    const token = generation
    const current = () => token === generation && !disposed
    const task = (async () => {
      try { await operation(current) }
      catch (error) { if (current()) a.error = error instanceof Error ? error.message : String(error) }
      finally { a.busy = false }
    })()
    pending = task
    return task
  }
  async function configure(target: HostDetailDto) {
    a.target = target; a.step = 2; a.associateWith = ''
    a.globalIdentity = !!s.account?.signedIn
    // 局域网/直连可达时优先推荐 8 位配对码（更稳定且不依赖 PSN）；仅 PSN 可达时自动选用远程自动配对。
    a.method = !target.address && offersRemote.value ? 'remote' : 'code'
    await w.openPairing(target, false)
    s.pairing.input.replaceExisting = s.addHostRePair
    fillIdentity()
  }
  async function select(host: HostSummaryDto) {
    await run(async current => {
      const detail = await rpc.hosts.getById({ hostId: host.id })
      if (current()) await configure(detail)
    })
  }
  async function nextManual() {
    await run(async current => {
      const address = await rpc.hosts.validateAddress({ address: a.address })
      if (!current()) return
      a.address = address
      await configure({ id: '', name: a.name.trim() || (a.platform === 'ps4' ? 'PlayStation 4' : 'PlayStation 5'),
        address, platform: a.platform, kind: 'manual', state: 'offline', capabilities: [], labels: [], registrationRecord: null })
    })
  }
  async function useAddress() {
    await run(async current => {
      const address = await rpc.hosts.validateAddress({ address: a.address })
      if (current() && a.target) { a.target.address = address; s.pairing.target = a.target }
    })
  }
  async function ensureTarget(current: () => boolean) {
    if (!a.target) return null
    const target = a.target
    if (!target.id) {
      const created = await rpc.hosts.stageManual({ draft: { name: a.name.trim(), address: target.address ?? '', platform: target.platform, labels: [] } })
      owned.add(created.id)
      if (!current()) return null
      a.target = created; s.pairing.target = created
    } else if (a.method === 'code' && target.address) {
      const stored = await rpc.hosts.getById({ hostId: target.id })
      if (!current()) return null
      if (stored.address !== target.address) {
        const updated = await rpc.hosts.upsertManual({ draft: { id: target.id, name: target.name, address: target.address, platform: target.platform, labels: target.labels, note: target.note } })
        if (!current()) return null
        a.target = updated; s.pairing.target = updated
      }
    }
    return current() ? a.target : null
  }
  async function save() {
    await run(async current => {
      const target = await ensureTarget(current)
      if (!target) return
      const associatedRemote = !!a.associateWith && offersRemote.value
      const saved = await rpc.hosts.saveHost({ hostId: target.id, associateWith: a.associateWith || null })
      await w.refreshHostLibrary()
      if (!current()) return
      a.target = saved; a.step = 3
      await w.closePairing()
      if (associatedRemote && s.account?.signedIn) await w.refreshDevices()
    })
  }
  async function pair() {
    await run(async current => {
      const target = await ensureTarget(current)
      if (!target) return
      if (a.method === 'remote' && offersRemote.value) {
        if (remoteBlocker.value || !device.value) throw new Error(remoteBlocker.value)
        await w.pairRemote(target.id, device.value.deviceId)
        if (!current() || s.remotePairing?.stage !== 'completed') return
      } else {
        s.pairing.pin = normalizedPin.value
        if (!inputValid.value) throw new Error('请输入有效的账号标识和 8 位配对码')
        // 提交配对码代表用户已按准备说明开启远程游玩、开机并打开配对页。
        s.pairing.input.confirmations = { remotePlayEnabled: true, accountMatches: true, pairingScreenOpen: true, consoleReady: true }
        await w.pair()
        if (!current() || !s.pairing.completed) return
      }
      const saved = await rpc.hosts.getById({ hostId: target.id })
      if (current()) { a.target = saved; a.step = 3; await w.closePairing() }
    })
  }
  async function releaseOwned() {
    for (const hostId of owned) { await rpc.hosts.discardStaged({ hostId }); owned.delete(hostId) }
    await w.refreshHostLibrary()
  }
  async function cancelPairing() {
    const oldReference = a.target?.registrationRecord?.credentialRef
    generation++
    if (s.busy.has('remote-pair')) await w.cancelRemotePairing()
    await w.closePairing()
    await pending
    a.error = ''; s.error = ''
    if (a.target?.id) {
      const stored = await rpc.hosts.getById({ hostId: a.target.id })
      a.target = stored
      if (stored.registrationRecord && stored.registrationRecord.credentialRef !== oldReference) { a.step = 3; return }
    }
    if (a.target) { await w.openPairing(a.target, false); s.pairing.input.replaceExisting = s.addHostRePair; fillIdentity() }
  }
  async function chooseAgain() {
    if (busy.value) return
    await run(async current => {
      await w.closePairing(); await releaseOwned()
      if (current()) { a.target = null; a.step = 1; s.addHostRePair = false }
    })
  }
  function requestClose() {
    if (a.step === 3 || (!a.target && !a.address && !a.name && !busy.value)) void close()
    else a.confirmsExit = true
  }
  async function close() {
    a.confirmsExit = false
    generation++
    if (s.busy.has('remote-pair')) await w.cancelRemotePairing()
    await w.closePairing(); await pending
    await run(async () => { await releaseOwned(); s.addHostOpen = false })
  }
  async function openHost() {
    const id = a.target?.id
    await close()
    if (id) await w.openHostDetail(id)
  }
  async function playNow() {
    const id = a.target?.id
    const route = a.target?.address ? 'direct' : 'psn'
    await close()
    if (id) await w.startHost(id, route)
  }
  watch(() => s.account?.signedIn, (signedIn, previous) => {
    if (signedIn && !previous && !disposed) void w.refreshDevices()
  })
  onMounted(() => {
    void run(async current => {
      registered.value = await Promise.all(s.hosts.filter(host => host.kind === 'registered').map(host => rpc.hosts.getById({ hostId: host.id })))
      if (!current()) return
      if (s.addHostInitialId) {
        const target = await rpc.hosts.getById({ hostId: s.addHostInitialId })
        if (current()) await configure(target)
      } else void w.refreshDiscovery()
    })
  })
  onBeforeUnmount(() => { disposed = true; generation++ })
  return { a, lan, psn, unifiedCandidates, eligible, offersRemote, alreadyPaired, remoteBlocker, usesOnlineId, normalizedPin, inputValid, busy,
    select, nextManual, useAddress, save, pair, cancelPairing, chooseAgain, requestClose, close, openHost, playNow }
}
