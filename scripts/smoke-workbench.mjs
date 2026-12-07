// 用真实 Vue 生命周期验证 RPC 迟到响应和用户取消；测试模块只在内存中编译。
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import ts from 'typescript'
import { createRenderer, h } from 'vue'

const source = await readFile(new URL('../src/composables/useWorkbench.ts', import.meta.url), 'utf8')
const addSource = await readFile(new URL('../src/composables/useAddHost.ts', import.meta.url), 'utf8')
const playback = await readFile(new URL('../src/shared/rpc/playback.ts', import.meta.url), 'utf8')
const compile = value => ts.transpileModule(value, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext } }).outputText
const moduleUrl = value => `data:text/javascript;base64,${Buffer.from(value).toString('base64')}`
const playbackUrl = moduleUrl(compile(playback))
let fixtureId = 0
globalThis.document = { documentElement: { dataset: {}, lang: '' } }

function deferred() {
  let resolve, reject
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail })
  return { promise, resolve, reject }
}
async function until(condition) {
  for (let step = 0; step < 200; step++) {
    if (condition()) return
    await new Promise(resolve => setImmediate(resolve))
  }
  assert.fail('工作台异步步骤超时')
}
async function fixture(overrides = {}, withAdd = false) {
  const calls = []
  const host = { id: 'manual-console', name: 'Console', platform: 'ps5', address: '192.0.2.10', state: 'offline', labels: [], registrationRecord: null }
  let phase = 'idle'
  const snapshot = () => ({ phase, registration: { phase: phase === 'registering' ? 'awaitingPin' : 'idle' } })
  const result = () => ({ accepted: true, snapshot: snapshot() })
  const preparation = { profile: 'ps5V1', ready: true }
  const profiles = { version: 1, activeProfileId: 'default', profiles: [{ id: 'default', name: '默认', audioNetwork: { packetLossWarningPercent: 35, showStatsOverlay: false } }] }
  const methods = {
    app: { getVersion: () => 'smoke', getLogStatus: () => null },
    hosts: { getLibrary: () => ({ hosts: methods.hosts.listHosts(), candidates: [] }), listHosts: () => [host], getDiscoveryStatus: () => ({ running: false }), getById: () => host, getPreferences: () => ({}), getDiscoveryError: () => null,
      wakeHost: () => ({ submitted: true }), probeReady: () => true },
    session: { getSnapshot: snapshot, getPlayback: () => ({ phase: 'idle', generation: 0, config: {} }), getRemotePairing: () => null,
      prepareRegistration: () => preparation,
      startRegistration: () => { assert.equal(phase, 'idle'); phase = 'registering'; return result() },
      submitRegistrationPin: result, submitRegistrationCredentials: result,
      finalizeRegistration: () => { phase = 'idle'; return result() },
      cancelRegistration: () => { phase = 'idle'; return result() } },
    settings: { getSnapshot: () => ({ theme: 'system', language: 'zh-CN' }), getProfiles: () => profiles, getProfileConfig: () => ({}), updateProfileConfig: () => profiles },
    account: { getSnapshot: () => ({ signedIn: false, devices: [] }) },
  }
  for (const [namespace, values] of Object.entries(overrides)) Object.assign(methods[namespace], values)
  const rpc = Object.fromEntries(Object.entries(methods).map(([namespace, methods]) => [namespace,
    Object.fromEntries(Object.entries(methods).map(([method, run]) => [method, async params => {
      calls.push(`${namespace}.${method}`)
      return run(params)
    }]))]))
  globalThis.__psrcWorkbenchSmoke = { rpc, listenEvent: async () => () => {} }
  const adapted = source
    .replace("from 'vue'", `from '${import.meta.resolve('vue')}'`)
    .replace("import { rpc } from '../services/rpc'", 'const rpc = globalThis.__psrcWorkbenchSmoke.rpc')
    .replace("import { listenEvent } from '../services/events'", 'const listenEvent = globalThis.__psrcWorkbenchSmoke.listenEvent')
    .replaceAll("from '../shared/rpc/playback'", `from '${playbackUrl}'`)
  const { useWorkbench } = await import(`${moduleUrl(compile(adapted))}#${++fixtureId}`)
  const addAdapted = addSource
    .replace("from 'vue'", `from '${import.meta.resolve('vue')}'`)
    .replace("import { rpc } from '../services/rpc'", 'const rpc = globalThis.__psrcWorkbenchSmoke.rpc')
  const { useAddHost } = await import(`${moduleUrl(compile(addAdapted))}#${fixtureId}`)
  delete globalThis.__psrcWorkbenchSmoke
  const renderer = createRenderer({
    createElement: () => ({}), createText: () => ({}), createComment: () => ({}),
    insert() {}, remove() {}, setElementText() {}, setText() {}, patchProp() {},
    parentNode: () => null, nextSibling: () => null,
  })
  let w, adding
  const Add = { setup() { adding = useAddHost(w); return () => null } }
  const app = renderer.createApp({ setup() { w = useWorkbench(); return () => withAdd && w.state.addHostOpen ? h(Add) : null } })
  app.mount({})
  await until(() => w.state.selected && !w.state.busy.size).catch(error => { throw new Error(`${error.message}: ${w.state.error}; busy=${[...w.state.busy]}; selected=${w.state.selected?.id}`) })
  calls.length = 0
  return { w, calls, add: () => adding, preparation, phase: () => phase, close: () => app.unmount() }
}
async function pairing(f) {
  await f.w.openPairing()
  f.w.state.pairing.pin = '12345678'
  f.w.state.pairing.account = 'example-account'
}

test('普通音频档案实时应用，设备目录用于自动手柄路由', async () => {
  let saved, applied
  const f = await fixture({
    settings: {
      getAudioDevices: () => [
        { id: 'controller-output', name: 'Wireless Controller', input: false, output: true, controllerAudio: true },
        { id: 'controller-mic', name: 'Wireless Controller', input: true, output: false, controllerAudio: true },
        { id: 'speakers', name: 'Speakers', input: false, output: true, controllerAudio: false },
      ],
      updateProfileConfig: params => { saved = params.config; return f.w.state.profiles },
    },
    session: { configurePlayer: params => { applied = params; return { ...f.w.state.playback, config: params.config } } },
  })
  try {
    f.w.state.config = { outputDeviceId: 'speakers', inputDeviceId: 'system-mic', volume: 1 }
    f.w.state.playback = { phase: 'playing', generation: 7, config: { ...f.w.state.config } }
    await f.w.audioDevices()
    assert.equal(f.w.state.audioDevices.filter(device => device.controllerAudio).length, 2)
    assert.equal(f.w.state.configDirty, false)
    f.w.state.config.volume = 0.5
    await f.w.saveConfig()
    assert.equal(saved.outputDeviceId, 'speakers')
    assert.equal(saved.inputDeviceId, 'system-mic')
    assert.equal(applied.generation, 7)
    assert.equal(applied.config.volume, 0.5)
  } finally { f.close() }
})

test('账号提交失败后释放注册，同一弹窗重新配对成功', async () => {
  let rejected = true
  const f = await fixture({ session: { submitRegistrationCredentials() {
    if (rejected) { rejected = false; throw new Error('账号值校验失败') }
    return { accepted: true, snapshot: { phase: 'registering' } }
  } } })
  try {
    await pairing(f); await f.w.pair()
    assert.equal(f.phase(), 'idle')
    assert.equal(f.w.state.error, '账号值校验失败')
    assert.equal(f.w.state.pairing.open, true)
    assert.ok(f.calls.includes('session.cancelRegistration'))
    await f.w.pair()
    assert.equal(f.w.state.pairing.completed, true)
    assert.equal(f.w.state.error, '')
  } finally { f.close() }
})

test('关闭弹窗后丢弃迟到开始响应，完成清理后允许新配对', async () => {
  const started = deferred()
  let hold = true
  const f = await fixture({ session: { startRegistration: () => hold ? started.promise : ({ snapshot: { phase: 'registering' } }) } })
  try {
    await pairing(f)
    const pending = f.w.pair()
    await until(() => f.calls.includes('session.startRegistration'))
    await f.w.closePairing()
    assert.equal(f.w.state.pairing.open, false)
    started.resolve({ snapshot: { phase: 'registering' } })
    await pending
    assert.ok(!f.calls.includes('session.submitRegistrationPin'))
    assert.equal(f.w.state.session.phase, 'idle')
    assert.equal(f.w.state.error, '')
    hold = false
    await pairing(f); await f.w.pair()
    assert.equal(f.w.state.pairing.completed, true)
  } finally { f.close() }
})

test('已关闭弹窗的准备响应保留新弹窗的最新准备信息', async () => {
  const old = deferred()
  let count = 0
  const f = await fixture({ session: { prepareRegistration: () => ++count === 1 ? old.promise : ({ profile: 'ps5V1', ready: true }) } })
  try {
    const opening = f.w.openPairing()
    await until(() => count === 1)
    await f.w.closePairing(); await f.w.openPairing()
    old.resolve({ profile: 'ps4V8', ready: false })
    await opening
    assert.equal(f.w.state.pairing.input.profile, 'ps5V1')
    assert.equal(f.w.state.pairing.preparation.ready, true)
  } finally { f.close() }
})

test('最终注册等待期间关闭会主动取消，错误保持于已关闭流程', async () => {
  const finalized = deferred()
  const f = await fixture({ session: { finalizeRegistration: () => finalized.promise } })
  try {
    await pairing(f)
    const pending = f.w.pair()
    await until(() => f.calls.includes('session.finalizeRegistration'))
    await f.w.closePairing()
    assert.ok(f.calls.includes('session.cancelRegistration'))
    finalized.reject(new Error('用户取消注册'))
    await pending
    assert.equal(f.w.state.session.phase, 'idle')
    assert.equal(f.w.state.error, '')
    assert.equal(f.w.state.pairing.completed, false)
  } finally { f.close() }
})

test('旧弹窗的准备错误保持于已关闭流程', async () => {
  const old = deferred()
  let count = 0
  const f = await fixture({ session: { prepareRegistration: () => ++count === 1 ? old.promise : ({ profile: 'ps5V1', ready: true }) } })
  try {
    const opening = f.w.openPairing()
    await until(() => count === 1)
    await f.w.closePairing(); await f.w.openPairing()
    old.reject(new Error('旧主机响应超时'))
    await opening
    assert.equal(f.w.state.error, '')
    assert.equal(f.w.state.pairing.preparation.ready, true)
  } finally { f.close() }
})

test('手动地址唤醒通过单播确认就绪，广播快照保持离线时仍成功', async () => {
  let probes = 0
  const f = await fixture({ hosts: { probeReady: () => ++probes > 1 } })
  try {
    await f.w.wakeSelected()
    assert.equal(probes, 2)
    assert.equal(f.w.state.selected.state, 'offline')
    assert.equal(f.w.state.notice, '主机已就绪，可以开始连接')
    assert.equal(f.w.state.wakingHostId, '')
  } finally { f.close() }
})

test('取消唤醒后丢弃迟到就绪响应，结束等待', async () => {
  const ready = deferred()
  const f = await fixture({ hosts: { probeReady: () => ready.promise } })
  try {
    const pending = f.w.wakeSelected()
    await until(() => f.calls.includes('hosts.probeReady'))
    f.w.cancelWake(); ready.resolve(true)
    await pending
    assert.equal(f.w.state.notice, '')
    assert.equal(f.w.state.wakingHostId, '')
    assert.equal(f.calls.filter(call => call === 'hosts.probeReady').length, 1)
  } finally { f.close() }
})

test('远程目标选择失败时保持原主机且不会发起串流', async () => {
  const f = await fixture({ hosts: { getById({ hostId }) {
    if (hostId === 'missing-remote-host') throw new Error('远程主机已移除')
    return { id: 'manual-console', name: 'Console', platform: 'ps5', address: '192.0.2.10', state: 'offline', labels: [], registrationRecord: null }
  } }, session: { startStreaming() { assert.fail('选择失败仍发起串流') } } })
  try {
    await f.w.connectDevice('missing-remote-host', 'remote-device')
    assert.equal(f.w.state.selected.id, 'manual-console')
    assert.equal(f.w.state.error, '远程主机已移除')
    assert.ok(!f.calls.includes('session.startStreaming'))
  } finally { f.close() }
})

test('远程主机缺少远程游玩能力时保留连接前置提示', async () => {
  const f = await fixture({ account: { getSnapshot: () => ({ signedIn: true, devices: [
    { hostId: 'manual-console', deviceId: 'remote-device', remotePlayEnabled: false },
  ] }) }, session: { startStreaming() { assert.fail('目标未开启远程游玩仍启动') } } })
  try {
    await f.w.connectDevice('manual-console', 'remote-device')
    assert.match(f.w.state.error, /开启远程游玩/)
    assert.ok(!f.calls.includes('session.startStreaming'))
  } finally { f.close() }
})

test('首次直连打开配对流程，凭据校验前保持会话空闲', async () => {
  const f = await fixture({ session: { startStreaming() { assert.fail('未配对直接启动') } } })
  try {
    await f.w.start('direct')
    assert.equal(f.w.state.addHostOpen, true)
    assert.equal(f.w.state.addHostInitialId, 'manual-console')
    assert.ok(!f.calls.includes('session.startStreaming'))
  } finally { f.close() }
})

test('视频分档读取失败保持原编辑目标，保存失败保留修改', async () => {
  const f = await fixture({ settings: { getProfileConfig: ({ target }) => {
    if (target === 'ps4') throw new Error('分档读取失败')
    return { codec: 'hevc', bitrateKbps: 20000 }
  }, updateProfileConfig: () => { throw new Error('保存失败') } } })
  try {
    await f.w.selectVideoTarget('ps4')
    assert.equal(f.w.state.videoTarget, 'local')
    assert.equal(f.w.state.config.codec, 'hevc')
    f.w.state.config.bitrateKbps = 15000; f.w.editConfig()
    await f.w.saveConfig()
    assert.equal(f.w.state.configDirty, true)
    assert.equal(f.w.state.config.bitrateKbps, 15000)
    assert.equal(f.w.state.error, '保存失败')
  } finally { f.close() }
})

test('PS4 启动读取 PS4 档案并交由 Rust 选择实际配置', async () => {
  let selectedTarget, request
  const f = await fixture({ hosts: { getById: () => ({ id: 'manual-console', platform: 'ps4', address: '192.0.2.10', state: 'ready', registrationRecord: { target: { profile: 'ps4V10' } } }) },
    settings: { getProfileConfig: ({ target }) => { selectedTarget = target; return { codec: 'h264' } } },
    session: { startStreaming: params => { request = params; return { phase: 'connecting', generation: 1, config: {} } } } })
  try {
    await f.w.start('direct')
    assert.equal(selectedTarget, 'ps4')
    assert.equal(request.hostId, 'manual-console')
    assert.equal(request.route, 'direct')
    assert.equal(Object.hasOwn(request, 'config'), false)
  } finally { f.close() }
})

test('待机主机启动交给 Rust 实时准备，并进入播放器', async () => {
  const host = { id: 'manual-console', platform: 'ps5', address: '192.0.2.10', state: 'standby', registrationRecord: { target: { profile: 'ps5V1' } } }
  const f = await fixture({ hosts: { getById: () => host,
    wakeHost: () => assert.fail('串流准备应由 Rust 执行'), probeReady: () => assert.fail('串流准备应由 Rust 执行') },
    session: { startStreaming: params => { assert.equal(params.route, 'direct'); return { phase: 'connecting', generation: 1, config: {} } } } })
  try {
    await f.w.start('direct')
    assert.equal(f.w.state.page, 'player')
    assert.equal(f.w.state.playback.phase, 'connecting')
    assert.equal(f.w.state.error, '')
    assert.ok(f.calls.includes('session.startStreaming'))
  } finally { f.close() }
})

test('启动远程自动连接时先查询真实 PSN 设备信息', async () => {
  const host = { id: 'manual-console', platform: 'ps5', address: null, state: 'offline', registrationRecord: null }
  let queries = 0, request
  const f = await fixture({
    hosts: { getLibrary: () => ({ hosts: [host], candidates: [] }), listHosts: () => [host], getById: () => host, getPreferences: () => ({ 'manual-console': { hidden: false, autoConnect: true } }) },
    account: { getSnapshot: () => ({ signedIn: true, devices: [] }), refreshDevices: () => { queries++; return { signedIn: true, devices: [{ hostId: host.id, deviceId: 'remote-device', remotePlayEnabled: true }] } } },
    session: { startStreaming: params => { assert.equal(queries, 1); request = params; return { phase: 'connecting', generation: 1, config: {} } } },
  })
  try {
    await until(() => request)
    assert.equal(request.route, 'psn')
    assert.equal(request.deviceId, 'remote-device')
  } finally { f.close() }
})

function addRepository() {
  const initial = { id: 'manual-console', name: 'Console', platform: 'ps5', kind: 'manual', address: '192.0.2.10', state: 'offline', labels: [], capabilities: [], registrationRecord: null }
  const records = new Map([[initial.id, initial]])
  const saved = new Set([initial.id])
  let failSave = false
  const hosts = {
    getLibrary: () => ({ hosts: [...records.values()].filter(host => saved.has(host.id)), candidates: [] }),
    getById: ({ hostId }) => records.get(hostId),
    updateDiscoveryStatus: () => ({ running: true }),
    validateAddress: ({ address }) => { if (address === 'invalid address') throw new Error('地址无效'); return address.trim().toLowerCase() },
    stageManual: ({ draft }) => { const host = { ...initial, ...draft, id: 'draft-console', name: draft.name || 'PlayStation 5' }; records.set(host.id, host); return host },
    saveHost: ({ hostId }) => { if (failSave) throw new Error('保存失败'); saved.add(hostId); return records.get(hostId) },
    discardStaged: ({ hostId }) => { if (!saved.has(hostId)) records.delete(hostId); return { discarded: true } },
  }
  return { hosts, records, saved, fail: value => { failSave = value } }
}

test('三步添加先验证地址，名称可选，保存失败保留准备草稿并可重试', async () => {
  const repo = addRepository()
  const f = await fixture({ hosts: repo.hosts }, true)
  try {
    f.w.openAddHost()
    await until(() => f.add() && !f.add().busy.value)
    const add = f.add()
    add.a.address = 'invalid address'; await add.nextManual()
    assert.equal(add.a.step, 1)
    assert.equal(add.a.error, '地址无效')
    assert.ok(!f.calls.includes('hosts.stageManual'))
    add.a.address = ' CONSOLE.EXAMPLE '; await add.nextManual()
    assert.equal(add.a.step, 2)
    assert.equal(add.a.target.name, 'PlayStation 5')
    assert.equal(add.a.target.address, 'console.example')
    assert.ok(!f.calls.includes('hosts.stageManual'))
    repo.fail(true); await add.save()
    assert.equal(add.a.step, 2)
    assert.equal(add.a.error, '保存失败')
    assert.equal(f.w.state.hosts.length, 1)
    repo.fail(false); await add.save()
    assert.equal(add.a.step, 3)
    assert.equal(f.w.state.hosts.length, 2)
    assert.equal(f.calls.filter(call => call === 'hosts.stageManual').length, 1)
    await add.openHost()
    assert.equal(f.w.state.addHostOpen, false)
    assert.equal(f.w.state.hostDetailOpen, true)
    assert.equal(f.w.state.selected.id, 'draft-console')
    assert.ok(repo.records.has('draft-console'))
  } finally { f.close() }
})

test('添加重新选择保持未提交，退出等待迟到暂存并清理本轮草稿', async () => {
  const repo = addRepository(), staged = deferred()
  const f = await fixture({ hosts: { ...repo.hosts, stageManual: () => staged.promise } }, true)
  try {
    f.w.openAddHost()
    await until(() => f.add() && !f.add().busy.value)
    const add = f.add()
    add.a.address = '192.0.2.11'; await add.nextManual(); await add.chooseAgain()
    assert.equal(add.a.step, 1)
    assert.ok(!f.calls.includes('hosts.stageManual'))
    await add.nextManual()
    const saving = add.save()
    await until(() => f.calls.includes('hosts.stageManual'))
    const closing = add.close()
    staged.resolve(repo.hosts.stageManual({ draft: { address: '192.0.2.11' } }))
    await saving; await closing
    assert.equal(f.w.state.addHostOpen, false)
    assert.ok(f.calls.includes('hosts.discardStaged'))
    assert.ok(!f.calls.includes('hosts.saveHost'))
    assert.ok(!repo.records.has('draft-console'))
    assert.equal(f.w.state.hosts.length, 1)
  } finally { f.close() }
})

test('通用设置修改后 350ms 自动防抖保存并清除脏标记', async () => {
  let updated = null
  const f = await fixture({
    settings: {
      update: params => { updated = params.settings; return params.settings },
    },
  })
  try {
    assert.equal(f.w.state.settingsRoute, 'video')
    f.w.state.settings.theme = 'light'
    f.w.state.settings.streamerMode = true
    f.w.editSettings()
    assert.equal(f.w.state.settingsDirty, true)
    assert.equal(f.w.state.autoSaveStatus, 'saving')
    await new Promise(resolve => setTimeout(resolve, 420))
    await until(() => !f.w.state.settingsDirty && updated !== null)
    assert.equal(updated.theme, 'light')
    assert.equal(updated.streamerMode, true)
    assert.equal(f.w.state.autoSaveStatus, 'saved')
  } finally { f.close() }
})

test('移除默认直连地址后自动切回下一地址，全清空时切至 PSN 路径', async () => {
  const host = { id: 'manual-console', name: 'Console', platform: 'ps5', address: '192.0.2.10', state: 'ready', labels: [], registrationRecord: null }
  let prefs = { 'manual-console': { hidden: false, autoConnect: false, directAddresses: ['192.0.2.10', '10.0.0.8'] } }
  const f = await fixture({
    hosts: {
      listHosts: () => [host],
      getById: () => ({ ...host }),
      getPreferences: () => prefs,
      updatePreferences: ({ hostId, preferences }) => { prefs = { ...prefs, [hostId]: preferences }; return prefs },
      upsertManual: ({ draft }) => { host.address = draft.address || null; return { ...host } },
    },
  })
  try {
    await f.w.removeDirectAddress('192.0.2.10')
    assert.equal(host.address, '10.0.0.8')
    assert.deepEqual(prefs['manual-console'].directAddresses, ['10.0.0.8'])
    assert.equal(f.w.state.route, 'direct')
    await f.w.removeDirectAddress('10.0.0.8')
    assert.equal(host.address, null)
    assert.deepEqual(prefs['manual-console'].directAddresses, [])
    assert.equal(f.w.state.route, 'psn')
  } finally { f.close() }
})
