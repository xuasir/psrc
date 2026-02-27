import { computed, reactive, ref, watch } from 'vue';
import type {
  ChiakiLogEntry,
  ChiakiRegistCreateInfo,
  ChiakiRegistEventSnapshot,
  ChiakiRegisteredHostSnapshot,
} from '../../../../shared/chiaki-api';
import { useHostManagement } from '../hosts/use-host-management';
import { useSettingsManagement } from '../settings/use-settings-management';

interface RegistState {
  running: boolean;
  loading: boolean;
  status: string;
  pollIntervalMs: number;
  logId: number | null;
  registId: number | null;
}

interface RegistForm {
  selectedHostId: string;
  host: string;
  target: number;
  broadcast: boolean;
  pin: number;
  consolePin: number;
  psnOnlineId: string;
  psnAccountId: string;
}

interface RegistEventRow extends ChiakiRegistEventSnapshot {
  receivedAt: number;
  typeText: string;
}

export interface RegisteredHostRecord {
  id: string;
  host: string;
  target: number;
  serverNickname: string;
  serverMacHex: string;
  rpRegistKeyHex: string;
  rpKeyType: number;
  rpKeyHex: string;
  consolePin: number;
  createdAt: number;
}

const REGIST_EVENT_CANCELED = 0;
const REGIST_EVENT_FAILED = 1;
const REGIST_EVENT_SUCCESS = 2;

const DEFAULT_LOG_MASK = 0x1f;
const STORAGE_KEY = 'chiaki.gui.registered-hosts.v1';

function normalizeError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

function eventTypeToText(type: number): string {
  if (type === REGIST_EVENT_CANCELED) {
    return 'canceled';
  }
  if (type === REGIST_EVENT_FAILED) {
    return 'failed';
  }
  if (type === REGIST_EVENT_SUCCESS) {
    return 'success';
  }
  return `unknown(${type})`;
}

function sanitizeHex(raw: string): string {
  const withoutPrefix = raw.trim().replace(/^0x/i, '');
  return withoutPrefix.replace(/\s+/g, '').toLowerCase();
}

function nowIso() {
  return new Date().toISOString();
}

function safeParseRegistered(raw: string | null): RegisteredHostRecord[] {
  if (!raw) {
    return [];
  }
  try {
    const parsed = JSON.parse(raw) as RegisteredHostRecord[];
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

const hostMgmt = useHostManagement();
const settings = useSettingsManagement();
const state = reactive<RegistState>({
  running: false,
  loading: false,
  status: '待发起注册',
  pollIntervalMs: settings.values.polling.registMs,
  logId: null,
  registId: null,
});
const form = reactive<RegistForm>({
  selectedHostId: '',
  host: '',
  target: 1000100,
  broadcast: false,
  pin: 0,
  consolePin: 0,
  psnOnlineId: '',
  psnAccountId: '',
});

const events = ref<RegistEventRow[]>([]);
const logs = ref<ChiakiLogEntry[]>([]);
const registeredHosts = ref<RegisteredHostRecord[]>(
  safeParseRegistered(localStorage.getItem(STORAGE_KEY)),
);

let timer: ReturnType<typeof setInterval> | null = null;

watch(
  registeredHosts,
  () => {
    // 注册结果先本地持久化，后续迁移到统一配置存储
    localStorage.setItem(STORAGE_KEY, JSON.stringify(registeredHosts.value));
  },
  { deep: true },
);

const canStart = computed(() => !state.running && !state.loading);
const canStop = computed(() => state.running || state.loading);

const hostCandidates = computed(() =>
  hostMgmt.hostView.value.map((item) => ({
    id: item.id,
    label: `${item.name} (${item.address}) [${item.source}]`,
    address: item.address,
    target: item.target,
  })),
);

function stopPollingTimer() {
  if (!timer) {
    return;
  }
  clearInterval(timer);
  timer = null;
}

function startPollingTimer() {
  stopPollingTimer();
  if (!state.running) {
    return;
  }
  // 注册事件在 native 线程产生，renderer 轮询读取并更新 UI
  timer = setInterval(() => {
    void pollOnce();
  }, state.pollIntervalMs);
}

async function ensureLibReady() {
  const code = await window.chiakiApi.core.libInit();
  if (code === 0) {
    return;
  }
  const message = await window.chiakiApi.core.errorString(code);
  throw new Error(`libInit 失败: code=${code}, message=${message}`);
}

function pickHostCandidate(candidateId: string) {
  form.selectedHostId = candidateId;
  const candidate = hostCandidates.value.find((item) => item.id === candidateId);
  if (!candidate) {
    return;
  }
  form.host = candidate.address;
  form.target = candidate.target;
}

function buildRegistInfo(): ChiakiRegistCreateInfo | null {
  const host = form.host.trim();
  if (!host) {
    state.status = '参数错误: host 不能为空';
    return null;
  }

  const info: ChiakiRegistCreateInfo = {
    host,
    target: form.target,
    broadcast: form.broadcast,
    pin: form.pin,
    consolePin: form.consolePin,
  };

  const psnOnlineId = form.psnOnlineId.trim();
  if (psnOnlineId) {
    info.psnOnlineId = psnOnlineId;
  }

  const psnAccountId = sanitizeHex(form.psnAccountId);
  if (psnAccountId) {
    if (!/^[0-9a-f]+$/.test(psnAccountId) || psnAccountId.length !== 16) {
      state.status = '参数错误: psnAccountId 必须是 16 位十六进制';
      return null;
    }
    info.psnAccountId = psnAccountId;
  }

  return info;
}

async function cleanupHandles(callStop: boolean) {
  stopPollingTimer();

  if (state.registId !== null) {
    const registId = state.registId;
    if (callStop) {
      try {
        await window.chiakiApi.regist.registStop(registId);
      } catch {
        // stop 失败不阻塞后续 destroy
      }
    }
    try {
      await window.chiakiApi.regist.registDestroy(registId);
    } catch {
      // destroy 失败直接忽略，避免清理链中断
    }
    state.registId = null;
  }

  if (state.logId !== null) {
    const logId = state.logId;
    try {
      await window.chiakiApi.log.logDestroy(logId);
    } catch {
      // log destroy 失败不阻塞状态回收
    }
    state.logId = null;
  }

  state.running = false;
}

function upsertRegisteredHost(host: ChiakiRegisteredHostSnapshot, registHost: string) {
  const record: RegisteredHostRecord = {
    id: `${host.serverMacHex}-${Date.now()}`,
    host: registHost,
    target: host.target,
    serverNickname: host.serverNickname,
    serverMacHex: host.serverMacHex,
    rpRegistKeyHex: host.rpRegistKeyHex,
    rpKeyType: host.rpKeyType,
    rpKeyHex: host.rpKeyHex,
    consolePin: host.consolePin,
    createdAt: Date.now(),
  };

  const existingIndex = registeredHosts.value.findIndex(
    (item) => item.serverMacHex === host.serverMacHex && item.host === registHost,
  );
  if (existingIndex >= 0) {
    const next = [...registeredHosts.value];
    next[existingIndex] = record;
    registeredHosts.value = next;
    return;
  }
  registeredHosts.value = [record, ...registeredHosts.value];
}

async function startRegist() {
  if (state.running || state.loading) {
    return;
  }
  const info = buildRegistInfo();
  if (!info) {
    return;
  }

  state.loading = true;
  state.status = '注册启动中...';
  try {
    await ensureLibReady();
    events.value = [];
    logs.value = [];

    state.logId = await window.chiakiApi.log.logCreate(DEFAULT_LOG_MASK);
    state.registId = await window.chiakiApi.regist.registCreate(state.logId, info);

    const err = await window.chiakiApi.regist.registStart(state.registId);
    if (err !== 0) {
      const message = await window.chiakiApi.core.errorString(err);
      throw new Error(`registStart 失败: code=${err}, message=${message}`);
    }

    state.running = true;
    state.status = '注册进行中';
    await pollOnce();
    startPollingTimer();
  } catch (error) {
    state.status = `启动失败: ${normalizeError(error)}`;
    await cleanupHandles(true);
  } finally {
    state.loading = false;
  }
}

async function stopRegist() {
  state.loading = true;
  try {
    await cleanupHandles(true);
    state.status = '注册已停止';
  } catch (error) {
    state.status = `停止失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function pollOnce() {
  if (state.registId === null || state.logId === null) {
    return;
  }

  try {
    const [nextEvents, nextLogs] = await Promise.all([
      window.chiakiApi.regist.registPollEvents(state.registId),
      window.chiakiApi.log.logPoll(state.logId),
    ]);

    if (nextLogs.length > 0) {
      logs.value = [...logs.value, ...nextLogs].slice(-300);
    }

    if (nextEvents.length === 0) {
      return;
    }

    const rows: RegistEventRow[] = nextEvents.map((event) => ({
      ...event,
      typeText: eventTypeToText(event.type),
      receivedAt: Date.now(),
    }));
    events.value = [...rows, ...events.value].slice(0, 200);

    let shouldFinish = false;
    for (const event of rows) {
      if (event.type === REGIST_EVENT_SUCCESS && event.registeredHost) {
        upsertRegisteredHost(event.registeredHost, form.host.trim());
      }
      if (
        event.type === REGIST_EVENT_CANCELED ||
        event.type === REGIST_EVENT_FAILED ||
        event.type === REGIST_EVENT_SUCCESS
      ) {
        shouldFinish = true;
        state.status = `注册结束: ${event.typeText} @ ${nowIso()}`;
      }
    }

    if (shouldFinish) {
      await cleanupHandles(false);
    }
  } catch (error) {
    state.status = `轮询失败: ${normalizeError(error)}`;
  }
}

function removeRegisteredHost(id: string) {
  registeredHosts.value = registeredHosts.value.filter((item) => item.id !== id);
}

function applyPollInterval(intervalMs: number) {
  state.pollIntervalMs = Math.max(200, Math.floor(intervalMs));
  settings.values.polling.registMs = state.pollIntervalMs;
  if (state.running) {
    startPollingTimer();
  }
}

watch(
  () => settings.values.polling.registMs,
  (next) => {
    const normalized = Math.max(200, Math.floor(next));
    if (normalized === state.pollIntervalMs) {
      return;
    }
    state.pollIntervalMs = normalized;
    if (state.running) {
      startPollingTimer();
    }
  },
);

export function useRegistManagement() {
  return {
    hostMgmt,
    state,
    form,
    events,
    logs,
    hostCandidates,
    registeredHosts,
    canStart,
    canStop,
    pickHostCandidate,
    startRegist,
    stopRegist,
    pollOnce,
    removeRegisteredHost,
    applyPollInterval,
  };
}
