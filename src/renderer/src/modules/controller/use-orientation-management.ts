import { reactive } from 'vue';
import { useControllerManagement } from './use-controller-management';
import { useSessionManagement } from '../session/use-session-management';

interface OrientationState {
  loading: boolean;
  status: string;
  trackerId: number | null;
  accelZeroId: number | null;
}

interface OrientationForm {
  gx: number;
  gy: number;
  gz: number;
  ax: number;
  ay: number;
  az: number;
  useAccelZero: boolean;
  accelZeroApplied: boolean;
  autoTimestamp: boolean;
  timestampUs: number;
  zeroX: number;
  zeroY: number;
  zeroZ: number;
  realAccel: boolean;
}

const UINT32_MAX_PLUS_ONE = 0x1_0000_0000;

function normalizeError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

function clampFloat(value: number, min: number, max: number) {
  if (!Number.isFinite(value)) {
    return 0;
  }
  return Math.max(min, Math.min(max, value));
}

function toUint32(value: number) {
  if (!Number.isFinite(value)) {
    return 0;
  }
  const normalized = Math.floor(Math.max(0, value));
  return normalized % UINT32_MAX_PLUS_ONE;
}

function nowTimestampUs32() {
  // orientation 接口吃 uint32 时间戳，超过范围后按 lib 行为自然回绕
  return Math.floor(performance.now() * 1000) % UINT32_MAX_PLUS_ONE;
}

const controller = useControllerManagement();
const session = useSessionManagement();

const state = reactive<OrientationState>({
  loading: false,
  status: '待创建姿态追踪器',
  trackerId: null,
  accelZeroId: null,
});

// 手动输入参数默认对齐 lib 初始化值，便于直接验证姿态链路
const form = reactive<OrientationForm>({
  gx: 0,
  gy: 0,
  gz: 0,
  ax: 0,
  ay: 1,
  az: 0,
  useAccelZero: true,
  accelZeroApplied: false,
  autoTimestamp: true,
  timestampUs: 0,
  zeroX: 0,
  zeroY: 1,
  zeroZ: 0,
  realAccel: false,
});

function requireTrackerId() {
  if (state.trackerId === null) {
    throw new Error('trackerId 为空，请先创建 tracker');
  }
  return state.trackerId;
}

function requireAccelZeroId() {
  if (state.accelZeroId === null) {
    throw new Error('accelZeroId 为空，请先创建 accel zero');
  }
  return state.accelZeroId;
}

function requireControllerId() {
  if (controller.state.controllerId === null) {
    throw new Error('controllerId 为空，请先在控制器页面创建控制器');
  }
  return controller.state.controllerId;
}

function normalizeMotionForm() {
  form.gx = clampFloat(form.gx, -5000, 5000);
  form.gy = clampFloat(form.gy, -5000, 5000);
  form.gz = clampFloat(form.gz, -5000, 5000);
  form.ax = clampFloat(form.ax, -32, 32);
  form.ay = clampFloat(form.ay, -32, 32);
  form.az = clampFloat(form.az, -32, 32);
  form.zeroX = clampFloat(form.zeroX, -32, 32);
  form.zeroY = clampFloat(form.zeroY, -32, 32);
  form.zeroZ = clampFloat(form.zeroZ, -32, 32);
  form.timestampUs = toUint32(form.timestampUs);
}

function syncFromControllerSnapshot() {
  const snapshot = controller.current.value;
  if (!snapshot) {
    state.status = '当前没有 controller snapshot，先点击控制器面板的“刷新状态”';
    return;
  }

  form.gx = snapshot.gyroX;
  form.gy = snapshot.gyroY;
  form.gz = snapshot.gyroZ;
  form.ax = snapshot.accelX;
  form.ay = snapshot.accelY;
  form.az = snapshot.accelZ;
  form.zeroX = snapshot.accelX;
  form.zeroY = snapshot.accelY;
  form.zeroZ = snapshot.accelZ;
  state.status = '已从当前 controller snapshot 同步姿态输入';
}

async function createTracker() {
  state.loading = true;
  try {
    state.trackerId = await window.chiakiApi.orientation.orientationTrackerCreate();
    state.status = `tracker 已创建: id=${state.trackerId}`;
  } catch (error) {
    state.status = `创建 tracker 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function destroyTracker() {
  if (state.trackerId === null) {
    state.status = '无需销毁: trackerId 为空';
    return;
  }
  state.loading = true;
  try {
    const id = state.trackerId;
    await window.chiakiApi.orientation.orientationTrackerDestroy(id);
    state.trackerId = null;
    state.status = `tracker 已销毁: id=${id}`;
  } catch (error) {
    state.status = `销毁 tracker 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function createAccelZero() {
  state.loading = true;
  try {
    state.accelZeroId = await window.chiakiApi.orientation.accelZeroCreate(form.realAccel);
    state.status = `accel zero 已创建: id=${state.accelZeroId}`;
  } catch (error) {
    state.status = `创建 accel zero 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function destroyAccelZero() {
  if (state.accelZeroId === null) {
    state.status = '无需销毁: accelZeroId 为空';
    return;
  }
  state.loading = true;
  try {
    const id = state.accelZeroId;
    await window.chiakiApi.orientation.accelZeroDestroy(id);
    state.accelZeroId = null;
    state.status = `accel zero 已销毁: id=${id}`;
  } catch (error) {
    state.status = `销毁 accel zero 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function setAccelZeroActive() {
  state.loading = true;
  try {
    normalizeMotionForm();
    const accelZeroId = requireAccelZeroId();
    await window.chiakiApi.orientation.accelZeroSetActive(
      accelZeroId,
      form.zeroX,
      form.zeroY,
      form.zeroZ,
      form.realAccel,
    );
    state.status = `accel zero 已激活: id=${accelZeroId}`;
  } catch (error) {
    state.status = `设置 accel zero active 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function setAccelZeroInactive() {
  state.loading = true;
  try {
    const accelZeroId = requireAccelZeroId();
    await window.chiakiApi.orientation.accelZeroSetInactive(accelZeroId, form.realAccel);
    state.status = `accel zero 已置为 inactive: id=${accelZeroId}`;
  } catch (error) {
    state.status = `设置 accel zero inactive 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function updateTracker() {
  state.loading = true;
  try {
    normalizeMotionForm();
    const trackerId = requireTrackerId();
    const accelZeroIdOrNull = form.useAccelZero ? requireAccelZeroId() : null;
    const timestampUs = form.autoTimestamp ? nowTimestampUs32() : toUint32(form.timestampUs);
    form.timestampUs = timestampUs;

    await window.chiakiApi.orientation.orientationTrackerUpdate(
      trackerId,
      form.gx,
      form.gy,
      form.gz,
      form.ax,
      form.ay,
      form.az,
      accelZeroIdOrNull,
      form.accelZeroApplied,
      timestampUs,
    );

    state.status = `tracker 已更新: ts=${timestampUs}`;
  } catch (error) {
    state.status = `tracker update 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function applyToController() {
  state.loading = true;
  try {
    const trackerId = requireTrackerId();
    const controllerId = requireControllerId();
    // tracker 结果写回 controller 状态，后续可直接用于 sessionSetControllerState
    await window.chiakiApi.orientation.orientationTrackerApplyToController(trackerId, controllerId);
    await controller.refresh();
    state.status = `姿态已应用到 controller: tracker=${trackerId}, controller=${controllerId}`;
  } catch (error) {
    state.status = `应用到 controller 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function applyToSession() {
  if (session.state.sessionId === null) {
    state.status = '发送失败: 当前没有运行中的 session';
    return;
  }

  state.loading = true;
  try {
    const trackerId = requireTrackerId();
    const controllerId = requireControllerId();

    // 先把姿态应用到 controller，再把 controller 注入当前 session
    await window.chiakiApi.orientation.orientationTrackerApplyToController(trackerId, controllerId);
    const err = await window.chiakiApi.session.sessionSetControllerState(
      session.state.sessionId,
      controllerId,
    );
    const message = await window.chiakiApi.core.errorString(err);
    await controller.refresh();

    state.status = `姿态已注入 session: code=${err}, message=${message}`;
  } catch (error) {
    state.status = `发送到 session 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

export function useOrientationManagement() {
  return {
    controller,
    session,
    state,
    form,
    syncFromControllerSnapshot,
    createTracker,
    destroyTracker,
    createAccelZero,
    destroyAccelZero,
    setAccelZeroActive,
    setAccelZeroInactive,
    updateTracker,
    applyToController,
    applyToSession,
  };
}
