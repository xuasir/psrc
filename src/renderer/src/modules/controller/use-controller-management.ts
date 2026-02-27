import { reactive, ref } from 'vue';
import type { ChiakiControllerStatePatch, ChiakiControllerStateSnapshot } from '../../../../shared/chiaki-api';
import { useSessionManagement } from '../session/use-session-management';

interface ControllerState {
  loading: boolean;
  status: string;
  controllerId: number | null;
  activeTouchId: number | null;
}

interface ControllerForm {
  buttons: number;
  l2State: number;
  r2State: number;
  leftX: number;
  leftY: number;
  rightX: number;
  rightY: number;
  touchX: number;
  touchY: number;
}

interface ControllerPresetV1 {
  version: 1;
  source: 'chiaki-electron';
  createdAt: string;
  controller: {
    buttons: number;
    l2State: number;
    r2State: number;
    leftX: number;
    leftY: number;
    rightX: number;
    rightY: number;
    touchX: number;
    touchY: number;
  };
}

export const CONTROLLER_BUTTONS = [
  { label: 'CROSS', mask: 1 << 0 },
  { label: 'MOON', mask: 1 << 1 },
  { label: 'BOX', mask: 1 << 2 },
  { label: 'PYRAMID', mask: 1 << 3 },
  { label: 'DPAD_LEFT', mask: 1 << 4 },
  { label: 'DPAD_RIGHT', mask: 1 << 5 },
  { label: 'DPAD_UP', mask: 1 << 6 },
  { label: 'DPAD_DOWN', mask: 1 << 7 },
  { label: 'L1', mask: 1 << 8 },
  { label: 'R1', mask: 1 << 9 },
  { label: 'L3', mask: 1 << 10 },
  { label: 'R3', mask: 1 << 11 },
  { label: 'OPTIONS', mask: 1 << 12 },
  { label: 'SHARE', mask: 1 << 13 },
  { label: 'TOUCHPAD', mask: 1 << 14 },
  { label: 'PS', mask: 1 << 15 },
] as const;

function normalizeError(error: unknown): string {
  if (error instanceof Error) {
    return error.message;
  }
  return String(error);
}

function clampInt(value: number, min: number, max: number) {
  return Math.max(min, Math.min(max, Math.floor(value)));
}

function clampTrigger(value: number) {
  return clampInt(value, 0, 255);
}

function clampStick(value: number) {
  return clampInt(value, -32768, 32767);
}

function clampTouch(value: number) {
  return clampInt(value, 0, 65535);
}

function normalizeControllerForm(raw: Partial<ControllerForm>): ControllerForm {
  return {
    buttons: clampInt(raw.buttons ?? 0, 0, 0xffffffff),
    l2State: clampTrigger(raw.l2State ?? 0),
    r2State: clampTrigger(raw.r2State ?? 0),
    leftX: clampStick(raw.leftX ?? 0),
    leftY: clampStick(raw.leftY ?? 0),
    rightX: clampStick(raw.rightX ?? 0),
    rightY: clampStick(raw.rightY ?? 0),
    touchX: clampTouch(raw.touchX ?? 960),
    touchY: clampTouch(raw.touchY ?? 540),
  };
}

const session = useSessionManagement();
const state = reactive<ControllerState>({
  loading: false,
  status: '待创建控制器',
  controllerId: null,
  activeTouchId: null,
});
const current = ref<ChiakiControllerStateSnapshot | null>(null);
const form = reactive<ControllerForm>({
  buttons: 0,
  l2State: 0,
  r2State: 0,
  leftX: 0,
  leftY: 0,
  rightX: 0,
  rightY: 0,
  touchX: 960,
  touchY: 540,
});
const presetText = ref('');

function hasButton(mask: number) {
  return (form.buttons & mask) !== 0;
}

function toggleButton(mask: number) {
  form.buttons ^= mask;
}

function syncFormFromCurrent(snapshot: ChiakiControllerStateSnapshot) {
  const normalized = normalizeControllerForm({
    buttons: snapshot.buttons,
    l2State: snapshot.l2State,
    r2State: snapshot.r2State,
    leftX: snapshot.leftX,
    leftY: snapshot.leftY,
    rightX: snapshot.rightX,
    rightY: snapshot.rightY,
    touchX: form.touchX,
    touchY: form.touchY,
  });
  form.buttons = normalized.buttons;
  form.l2State = normalized.l2State;
  form.r2State = normalized.r2State;
  form.leftX = normalized.leftX;
  form.leftY = normalized.leftY;
  form.rightX = normalized.rightX;
  form.rightY = normalized.rightY;
  form.touchX = normalized.touchX;
  form.touchY = normalized.touchY;
}

function buildPatch(): ChiakiControllerStatePatch {
  return {
    buttons: form.buttons >>> 0,
    l2State: clampTrigger(form.l2State),
    r2State: clampTrigger(form.r2State),
    leftX: clampStick(form.leftX),
    leftY: clampStick(form.leftY),
    rightX: clampStick(form.rightX),
    rightY: clampStick(form.rightY),
  };
}

function requireControllerId(): number {
  if (state.controllerId === null) {
    throw new Error('controllerId 为空，请先创建控制器');
  }
  return state.controllerId;
}

function buildPresetFromForm(): ControllerPresetV1 {
  // 导出结构固定为 v1，后续升级时由 version 做分流
  return {
    version: 1,
    source: 'chiaki-electron',
    createdAt: new Date().toISOString(),
    controller: {
      buttons: form.buttons >>> 0,
      l2State: clampTrigger(form.l2State),
      r2State: clampTrigger(form.r2State),
      leftX: clampStick(form.leftX),
      leftY: clampStick(form.leftY),
      rightX: clampStick(form.rightX),
      rightY: clampStick(form.rightY),
      touchX: clampTouch(form.touchX),
      touchY: clampTouch(form.touchY),
    },
  };
}

function applyPresetToForm(preset: ControllerPresetV1) {
  const normalized = normalizeControllerForm(preset.controller);
  form.buttons = normalized.buttons;
  form.l2State = normalized.l2State;
  form.r2State = normalized.r2State;
  form.leftX = normalized.leftX;
  form.leftY = normalized.leftY;
  form.rightX = normalized.rightX;
  form.rightY = normalized.rightY;
  form.touchX = normalized.touchX;
  form.touchY = normalized.touchY;
}

function parsePresetText(raw: string): ControllerPresetV1 {
  // 不做旧格式兼容，统一收敛到 chiaki-electron v1
  const parsed = JSON.parse(raw) as Partial<ControllerPresetV1>;
  if (parsed.version !== 1 || parsed.source !== 'chiaki-electron') {
    throw new Error('仅支持 chiaki-electron v1 映射配置');
  }
  if (!parsed.controller) {
    throw new Error('映射配置缺少 controller 字段');
  }
  return {
    version: 1,
    source: 'chiaki-electron',
    createdAt: typeof parsed.createdAt === 'string' ? parsed.createdAt : new Date().toISOString(),
    controller: normalizeControllerForm(parsed.controller),
  };
}

async function refresh() {
  const controllerId = requireControllerId();
  const snapshot = await window.chiakiApi.controller.controllerGet(controllerId);
  current.value = snapshot;
  syncFormFromCurrent(snapshot);
}

async function createController() {
  state.loading = true;
  try {
    state.controllerId = await window.chiakiApi.controller.controllerCreate();
    state.activeTouchId = null;
    await refresh();
    state.status = `控制器已创建: id=${state.controllerId}`;
  } catch (error) {
    state.status = `创建失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function destroyController() {
  if (state.controllerId === null) {
    state.status = '无需销毁: controllerId 为空';
    return;
  }
  state.loading = true;
  try {
    const id = state.controllerId;
    await window.chiakiApi.controller.controllerDestroy(id);
    state.controllerId = null;
    state.activeTouchId = null;
    current.value = null;
    state.status = `控制器已销毁: id=${id}`;
  } catch (error) {
    state.status = `销毁失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function setIdle() {
  state.loading = true;
  try {
    const id = requireControllerId();
    await window.chiakiApi.controller.controllerSetIdle(id);
    await refresh();
    state.status = '控制器已置为 idle';
  } catch (error) {
    state.status = `setIdle 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function applyPatch() {
  state.loading = true;
  try {
    const id = requireControllerId();
    await window.chiakiApi.controller.controllerPatch(id, buildPatch());
    await refresh();
    state.status = '控制器状态已更新';
  } catch (error) {
    state.status = `patch 失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function startTouch() {
  state.loading = true;
  try {
    const id = requireControllerId();
    const touchId = await window.chiakiApi.controller.controllerStartTouch(
      id,
      clampTouch(form.touchX),
      clampTouch(form.touchY),
    );
    state.activeTouchId = touchId >= 0 ? touchId : null;
    await refresh();
    state.status = touchId >= 0 ? `touch start: id=${touchId}` : 'touch start 失败: 无可用 slot';
  } catch (error) {
    state.status = `touch start 异常: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function moveTouch() {
  if (state.activeTouchId === null) {
    state.status = 'move touch 失败: activeTouchId 为空';
    return;
  }
  state.loading = true;
  try {
    const id = requireControllerId();
    await window.chiakiApi.controller.controllerSetTouchPos(
      id,
      state.activeTouchId,
      clampTouch(form.touchX),
      clampTouch(form.touchY),
    );
    await refresh();
    state.status = `touch move: id=${state.activeTouchId}`;
  } catch (error) {
    state.status = `touch move 异常: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function stopTouch() {
  if (state.activeTouchId === null) {
    state.status = 'stop touch 失败: activeTouchId 为空';
    return;
  }
  state.loading = true;
  try {
    const id = requireControllerId();
    const touchId = state.activeTouchId;
    await window.chiakiApi.controller.controllerStopTouch(id, touchId);
    state.activeTouchId = null;
    await refresh();
    state.status = `touch stop: id=${touchId}`;
  } catch (error) {
    state.status = `touch stop 异常: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

async function sendToSession() {
  if (session.state.sessionId === null) {
    state.status = '发送失败: 当前没有运行中的 session';
    return;
  }
  state.loading = true;
  try {
    const controllerId = requireControllerId();
    const err = await window.chiakiApi.session.sessionSetControllerState(
      session.state.sessionId,
      controllerId,
    );
    const message = await window.chiakiApi.core.errorString(err);
    state.status = `sessionSetControllerState => code=${err}, message=${message}`;
  } catch (error) {
    state.status = `发送失败: ${normalizeError(error)}`;
  } finally {
    state.loading = false;
  }
}

function exportPresetText() {
  presetText.value = JSON.stringify(buildPresetFromForm(), null, 2);
  state.status = '映射配置已导出到文本框';
}

function importPresetText() {
  try {
    const preset = parsePresetText(presetText.value.trim());
    applyPresetToForm(preset);
    state.status = '映射配置已加载到表单';
  } catch (error) {
    state.status = `导入配置失败: ${normalizeError(error)}`;
  }
}

function clearPresetText() {
  presetText.value = '';
  state.status = '映射配置文本已清空';
}

export function useControllerManagement() {
  return {
    session,
    state,
    current,
    form,
    presetText,
    buttons: CONTROLLER_BUTTONS,
    hasButton,
    toggleButton,
    createController,
    destroyController,
    refresh,
    setIdle,
    applyPatch,
    startTouch,
    moveTouch,
    stopTouch,
    sendToSession,
    exportPresetText,
    importPresetText,
    clearPresetText,
  };
}
