import { computed, reactive, ref, watch } from 'vue';
import type { ChiakiLogEntry, ChiakiSessionConnectInfo, ChiakiSessionEventSnapshot } from '../../../../shared/chiaki-api';
import { useRegistManagement } from '../regist/use-regist-management';
import { useSettingsManagement } from '../settings/use-settings-management';

interface SessionState {
  running: boolean;
  loading: boolean;
  status: string;
  pollIntervalMs: number;
  logId: number | null;
  sessionId: number | null;
}

interface SessionForm {
  selectedRegisteredId: string;
  host: string;
  target: number;
  registKey: string;
  morning: string;
  ps5: boolean;
  loginPin: string;
}

interface SessionEventRow extends ChiakiSessionEventSnapshot {
  receivedAt: number;
  typeText: string;
}

const DEFAULT_LOG_MASK = 0x1f;
const SESSION_EVENT_QUIT = 9;

function normalizeError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

function sanitizeHex(raw: string): string {
  const withoutPrefix = raw.trim().replace(/^0x/i, '');
  return withoutPrefix.replace(/\s+/g, '').toLowerCase();
}

function eventTypeToText(type: number): string {
  const names: Record<number, string> = {
    0: 'connected',
    1: 'login_pin_request',
    2: 'holepunch',
    3: 'regist',
    4: 'nickname_received',
    5: 'keyboard_open',
    6: 'keyboard_text_change',
    7: 'keyboard_remote_close',
    8: 'rumble',
    9: 'quit',
    10: 'trigger_effects',
    11: 'motion_reset',
    12: 'led_color',
    13: 'player_index',
    14: 'haptic_intensity',
    15: 'trigger_intensity',
  };
  return names[type] ?? `unknown(${type})`;
}

const regist = useRegistManagement();
const settings = useSettingsManagement();
const state = reactive<SessionState>({
  running: false,
  loading: false,
  status: '待创建会话',
  pollIntervalMs: settings.values.polling.sessionMs,
  logId: null,
  sessionId: null,
});
const form = reactive<SessionForm>({
  selectedRegisteredId: '',
  host: '',
  target: 1000100,
  registKey: '',
  morning: '',
  ps5: true,
  loginPin: '',
});
const logs = ref<ChiakiLogEntry[]>([]);
const events = ref<SessionEventRow[]>([]);

let timer: ReturnType<typeof setInterval> | null = null;

const canStart = computed(() => !state.running && !state.loading);
const canStop = computed(() => state.running || state.loading);

const registeredCandidates = computed(() =>
  regist.registeredHosts.value.map((item) => ({
    id: item.id,
    label: `${item.serverNickname || item.serverMacHex} (${item.host})`,
    host: item.host,
    target: item.target,
    registKey: item.rpRegistKeyHex,
    morning: item.rpKeyHex,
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
  // 会话事件频率较高，轮询间隔默认更短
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

function pickRegisteredHost(id: string) {
  form.selectedRegisteredId = id;
  const item = registeredCandidates.value.find((candidate) => candidate.id === id);
  if (!item) {
    return;
  }
  form.host = item.host;
  form.target = item.target;
  form.registKey = item.registKey;
  form.morning = item.morning;
  form.ps5 = item.target >= 1000000;
}

function buildConnectInfo(): ChiakiSessionConnectInfo | null {
  const host = form.host.trim();
  const registKey = sanitizeHex(form.registKey);
  const morning = sanitizeHex(form.morning);
  if (!host) {
    state.status = '参数错误: host 不能为空';
    return null;
  }
  if (!/^[0-9a-f]{32}$/.test(registKey)) {
    state.status = '参数错误: registKey 必须是 32 位十六进制';
    return null;
  }
  if (!/^[0-9a-f]{32}$/.test(morning)) {
    state.status = '参数错误: morning 必须是 32 位十六进制';
    return null;
  }

  return {
    host,
    registKey,
    morning,
    target: form.target,
    ps5: form.ps5,
    autoRegist: settings.values.sessionDefaults.autoRegist,
    audioVideoDisabled: settings.values.sessionDefaults.audioVideoDisabled,
    packetLossMax: settings.values.sessionDefaults.packetLossMax,
    videoProfileAutoDowngrade: settings.values.sessionDefaults.videoProfileAutoDowngrade,
    enableKeyboard: settings.values.sessionDefaults.enableKeyboard,
    enableDualsense: settings.values.sessionDefaults.enableDualsense,
    videoProfile: {
      width: settings.values.sessionDefaults.videoProfile.width,
      height: settings.values.sessionDefaults.videoProfile.height,
      maxFps: settings.values.sessionDefaults.videoProfile.maxFps,
      bitrate: settings.values.sessionDefaults.videoProfile.bitrate,
      codec: settings.values.sessionDefaults.videoProfile.codec,
    },
  };
}

async function cleanupHandles(callStop: boolean) {
  stopPollingTimer();

  if (state.sessionId !== null) {
    const sessionId = state.sessionId;
    if (callStop) {
      try {
        await window.chiakiApi.session.sessionStop(sessionId);
      } catch {
        // stop 失败不影响后续 destroy
      }
    }
    try {
      await window.chiakiApi.session.sessionDestroy(sessionId);
    } catch {
      // destroy 失败直接忽略，避免清理链中断
    }
    state.sessionId = null;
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

async function startSession() {
  if (state.running || state.loading) {
    return;
  }
  const connectInfo = buildConnectInfo();
  if (!connectInfo) {
    return;
  }

  state.loading = true;
  state.status = '会话启动中...';
  try {
    await ensureLibReady();
    events.value = [];
    logs.value = [];

    state.logId = await window.chiakiApi.log.logCreate(DEFAULT_LOG_MASK);
    state.sessionId = await window.chiakiApi.session.sessionCreate(state.logId, connectInfo);

    const err = await window.chiakiApi.session.sessionStart(state.sessionId);
    if (err !== 0) {
      const message = await window.chiakiApi.core.errorString(err);
      throw new Error(`sessionStart 失败: code=${err}, message=${message}`);
    }

    state.running = true;
    state.status = '会话运行中';
    await pollOnce();
    startPollingTimer();
  } catch (error) {
    state.status = `启动失败: ${normalizeError(error)}`;
    await cleanupHandles(true);
  } finally {
    state.loading = false;
  }
}

async function stopSession() {
  state.loading = true;
  try {
    await cleanupHandles(true);
    state.status = '会话已停止';
  } catch (error) {
    state.status = `停止失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function joinSession() {
  if (state.sessionId === null) {
    state.status = 'join 失败: sessionId 为空';
    return;
  }
  try {
    const err = await window.chiakiApi.session.sessionJoin(state.sessionId);
    if (err !== 0) {
      const message = await window.chiakiApi.core.errorString(err);
      state.status = `join 失败: code=${err}, message=${message}`;
      return;
    }
    state.status = 'sessionJoin 完成';
  } catch (error) {
    state.status = `join 异常: ${normalizeError(error)}`;
  }
}

async function sendLoginPin() {
  if (state.sessionId === null) {
    state.status = '设置 PIN 失败: sessionId 为空';
    return;
  }
  try {
    const err = await window.chiakiApi.session.sessionSetLoginPin(state.sessionId, form.loginPin.trim());
    if (err !== 0) {
      const message = await window.chiakiApi.core.errorString(err);
      state.status = `设置 PIN 失败: code=${err}, message=${message}`;
      return;
    }
    state.status = 'PIN 已提交';
  } catch (error) {
    state.status = `设置 PIN 异常: ${normalizeError(error)}`;
  }
}

async function goHome() {
  if (state.sessionId === null) {
    return;
  }
  const err = await window.chiakiApi.session.sessionGoHome(state.sessionId);
  const message = await window.chiakiApi.core.errorString(err);
  state.status = `goHome: code=${err}, message=${message}`;
}

async function goToBed() {
  if (state.sessionId === null) {
    return;
  }
  const err = await window.chiakiApi.session.sessionGoToBed(state.sessionId);
  const message = await window.chiakiApi.core.errorString(err);
  state.status = `goToBed: code=${err}, message=${message}`;
}

async function pollOnce() {
  if (state.sessionId === null || state.logId === null) {
    return;
  }

  try {
    const [nextEvents, nextLogs] = await Promise.all([
      window.chiakiApi.session.sessionPollEvents(state.sessionId),
      window.chiakiApi.log.logPoll(state.logId),
    ]);

    if (nextLogs.length > 0) {
      logs.value = [...logs.value, ...nextLogs].slice(-400);
    }

    if (nextEvents.length === 0) {
      return;
    }

    const rows: SessionEventRow[] = nextEvents.map((event) => ({
      ...event,
      typeText: eventTypeToText(event.type),
      receivedAt: Date.now(),
    }));
    events.value = [...rows, ...events.value].slice(0, 400);

    let shouldFinish = false;
    for (const event of rows) {
      if (event.type === 0) {
        state.status = 'session connected';
      } else if (event.type === 1) {
        state.status = `需要登录 PIN，pinIncorrect=${event.pinIncorrect ? 'true' : 'false'}`;
      } else if (event.type === SESSION_EVENT_QUIT) {
        state.status = `session quit: ${event.reasonStr || event.reason || 'unknown'}`;
        shouldFinish = true;
      }
    }

    if (shouldFinish) {
      await cleanupHandles(false);
    }
  } catch (error) {
    state.status = `轮询失败: ${normalizeError(error)}`;
  }
}

function applyPollInterval(intervalMs: number) {
  state.pollIntervalMs = Math.max(200, Math.floor(intervalMs));
  settings.values.polling.sessionMs = state.pollIntervalMs;
  if (state.running) {
    startPollingTimer();
  }
}

watch(
  () => settings.values.polling.sessionMs,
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

export function useSessionManagement() {
  return {
    regist,
    settings,
    state,
    form,
    logs,
    events,
    registeredCandidates,
    canStart,
    canStop,
    pickRegisteredHost,
    startSession,
    stopSession,
    joinSession,
    sendLoginPin,
    goHome,
    goToBed,
    pollOnce,
    applyPollInterval,
  };
}
