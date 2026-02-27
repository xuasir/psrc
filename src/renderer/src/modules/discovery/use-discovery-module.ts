import { computed, reactive, ref, watch } from 'vue';
import type { ChiakiDiscoveryHostSnapshot, ChiakiLogEntry } from '../../../../shared/chiaki-api';
import { useSettingsManagement } from '../settings/use-settings-management';

interface DiscoveryOptions {
  hostsMax: number;
  hostDropPings: number;
  pingMs: number;
  pingInitialMs: number;
  family: 4 | 6;
}

interface DiscoveryState {
  running: boolean;
  loading: boolean;
  generation: number;
  status: string;
  pollIntervalMs: number;
}

const DEFAULT_OPTIONS: DiscoveryOptions = {
  hostsMax: 16,
  hostDropPings: 3,
  pingMs: 500,
  pingInitialMs: 50,
  family: 4,
};

function normalizeError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

function parseCredential(raw: string): bigint | null {
  const value = raw.trim();
  if (!value) {
    return null;
  }
  if (!/^\d+$/.test(value)) {
    return null;
  }
  try {
    return BigInt(value);
  } catch {
    return null;
  }
}

export function useDiscoveryModule() {
  return discoveryStore;
}

const options = reactive<DiscoveryOptions>({ ...DEFAULT_OPTIONS });
const state = reactive<DiscoveryState>({
  running: false,
  loading: false,
  generation: 0,
  status: '待启动',
  pollIntervalMs: 1000,
});
const hosts = ref<ChiakiDiscoveryHostSnapshot[]>([]);
const logs = ref<ChiakiLogEntry[]>([]);

let logId: number | null = null;
let serviceId: number | null = null;
let timer: ReturnType<typeof setInterval> | null = null;

const canStart = computed(() => !state.running && !state.loading);
const canStop = computed(() => state.running || state.loading);
const settings = useSettingsManagement();

// 首次加载时采用 settings 中的默认轮询间隔
state.pollIntervalMs = settings.values.polling.discoveryMs;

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
  // 轮询逻辑保持在 renderer，便于后续替换为 worker/消息流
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

async function start() {
  if (state.running || state.loading) {
    return;
  }
  state.loading = true;
  state.status = '启动中...';
  try {
    await ensureLibReady();
    logId = await window.chiakiApi.log.logCreate(0x1f);
    serviceId = await window.chiakiApi.discovery.discoveryServiceCreate(logId, {
      hostsMax: options.hostsMax,
      hostDropPings: options.hostDropPings,
      pingMs: options.pingMs,
      pingInitialMs: options.pingInitialMs,
      family: options.family,
    });
    state.running = true;
    state.status = '发现服务运行中';
    await pollOnce();
    startPollingTimer();
  } catch (error) {
    state.status = `启动失败: ${normalizeError(error)}`;
    await destroyHandles();
  } finally {
    state.loading = false;
  }
}

async function destroyHandles() {
  stopPollingTimer();
  if (serviceId !== null) {
    await window.chiakiApi.discovery.discoveryServiceDestroy(serviceId);
    serviceId = null;
  }
  if (logId !== null) {
    await window.chiakiApi.log.logDestroy(logId);
    logId = null;
  }
  state.running = false;
}

async function stop() {
  state.loading = true;
  try {
    await destroyHandles();
    state.status = '已停止';
  } catch (error) {
    state.status = `停止失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function pollOnce() {
  if (serviceId === null || logId === null) {
    return;
  }
  try {
    const snapshot = await window.chiakiApi.discovery.discoveryServicePollHosts(serviceId);
    const newLogs = await window.chiakiApi.log.logPoll(logId);
    state.generation = snapshot.generation;
    hosts.value = snapshot.hosts;
    // 日志只保留最近 300 条，避免页面越来越卡
    logs.value = [...logs.value, ...newLogs].slice(-300);
    state.status = `已刷新，主机 ${snapshot.hosts.length} 台`;
  } catch (error) {
    state.status = `轮询失败: ${normalizeError(error)}`;
  }
}

async function wakeup(host: ChiakiDiscoveryHostSnapshot, credentialRaw: string) {
  if (logId === null || serviceId === null) {
    throw new Error('发现服务尚未启动');
  }
  const credential = parseCredential(credentialRaw);
  if (credential === null) {
    throw new Error('credential 需要十进制 uint64');
  }
  return window.chiakiApi.discovery.discoveryWakeup(
    logId,
    serviceId,
    host.hostAddr,
    credential,
    host.ps5,
  );
}

function applyPollInterval(pollIntervalMs: number) {
  state.pollIntervalMs = Math.max(200, Math.floor(pollIntervalMs));
  settings.values.polling.discoveryMs = state.pollIntervalMs;
  if (state.running) {
    startPollingTimer();
  }
}

watch(
  () => settings.values.polling.discoveryMs,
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

const discoveryStore = {
  options,
  state,
  hosts,
  logs,
  canStart,
  canStop,
  start,
  stop,
  pollOnce,
  wakeup,
  applyPollInterval,
};
