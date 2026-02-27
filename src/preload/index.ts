import { contextBridge, ipcRenderer } from 'electron';
import {
  CHIAKI_TARGETS,
  type ChiakiApi,
  type ChiakiControllerStatePatch,
  type ChiakiControllerStateSnapshot,
  type ChiakiDiscoverySnapshot,
  type ChiakiLogEntry,
  type ChiakiMethodName,
  type ChiakiRegistCreateInfo,
  type ChiakiRegistEventSnapshot,
  type ChiakiSessionConnectInfo,
  type ChiakiSessionEventSnapshot,
} from '../shared/chiaki-api';

function callAddon<T>(method: ChiakiMethodName, ...args: unknown[]) {
  return ipcRenderer.invoke('chiaki:call', method, ...args) as Promise<T>;
}

const chiakiApi: ChiakiApi = {
  // 按模块分组导出，渲染层不再直接拼 method 字符串
  core: {
    targets: CHIAKI_TARGETS,
    libInit: () => callAddon<number>('libInit'),
    errorString: (code) => callAddon<string>('errorString', code),
    rpVersionString: (target) => callAddon<string | null>('rpVersionString', target),
    rpApplicationReasonString: (reason) =>
      callAddon<string>('rpApplicationReasonString', reason),
    quitReasonString: (reason) => callAddon<string>('quitReasonString', reason),
    quitReasonIsError: (reason) => callAddon<boolean>('quitReasonIsError', reason),
    targetIsPs5: (target) => callAddon<boolean>('targetIsPs5', target),
    timeNowMonotonicUs: () => callAddon<number>('timeNowMonotonicUs'),
    timeNowMonotonicMs: () => callAddon<number>('timeNowMonotonicMs'),
    connectVideoProfilePreset: (resolutionPreset, fpsPreset) =>
      callAddon<Record<string, unknown>>('connectVideoProfilePreset', resolutionPreset, fpsPreset),
    discoveryHostStateString: (state) => callAddon<string>('discoveryHostStateString', state),
    logLevelChar: (level) => callAddon<string>('logLevelChar', level),
  },
  log: {
    logCreate: (levelMask) => callAddon<number>('logCreate', levelMask),
    logSetLevel: (logId, levelMask) => callAddon<number>('logSetLevel', logId, levelMask),
    logDestroy: (logId) => callAddon<void>('logDestroy', logId),
    logPoll: (logId) => callAddon<ChiakiLogEntry[]>('logPoll', logId),
  },
  discovery: {
    discoveryServiceCreate: (logId, options) =>
      callAddon<number>('discoveryServiceCreate', logId, options),
    discoveryServiceDestroy: (serviceId) => callAddon<void>('discoveryServiceDestroy', serviceId),
    discoveryServicePollHosts: (serviceId) =>
      callAddon<ChiakiDiscoverySnapshot>('discoveryServicePollHosts', serviceId),
    discoveryWakeup: (logId, serviceIdOrNull, host, credential, ps5) =>
      callAddon<number>('discoveryWakeup', logId, serviceIdOrNull, host, credential, ps5),
  },
  holepunch: {
    holepunchGenerateClientDeviceUid: () => callAddon<string>('holepunchGenerateClientDeviceUid'),
    holepunchListDevices: (logId, oauthToken, consoleType) =>
      callAddon<unknown[]>('holepunchListDevices', logId, oauthToken, consoleType),
    holepunchSessionCreate: (logId, oauthToken) =>
      callAddon<number>('holepunchSessionCreate', logId, oauthToken),
    holepunchSessionDestroy: (sessionId) => callAddon<void>('holepunchSessionDestroy', sessionId),
    holepunchSessionCreateRemote: (sessionId) =>
      callAddon<number>('holepunchSessionCreateRemote', sessionId),
    holepunchSessionStart: (sessionId, deviceUidHex, consoleType) =>
      callAddon<number>('holepunchSessionStart', sessionId, deviceUidHex, consoleType),
    holepunchSessionUpnpDiscover: (sessionId) =>
      callAddon<number>('holepunchSessionUpnpDiscover', sessionId),
    holepunchSessionPunchHole: (sessionId, portType) =>
      callAddon<number>('holepunchSessionPunchHole', sessionId, portType),
    holepunchSessionCancel: (sessionId, stopThread) =>
      callAddon<number>('holepunchSessionCancel', sessionId, stopThread),
  },
  controller: {
    controllerCreate: () => callAddon<number>('controllerCreate'),
    controllerDestroy: (controllerId) => callAddon<void>('controllerDestroy', controllerId),
    controllerSetIdle: (controllerId) => callAddon<void>('controllerSetIdle', controllerId),
    controllerPatch: (controllerId, patch: ChiakiControllerStatePatch) =>
      callAddon<void>('controllerPatch', controllerId, patch),
    controllerGet: (controllerId) =>
      callAddon<ChiakiControllerStateSnapshot>('controllerGet', controllerId),
    controllerStartTouch: (controllerId, x, y) =>
      callAddon<number>('controllerStartTouch', controllerId, x, y),
    controllerStopTouch: (controllerId, touchId) =>
      callAddon<void>('controllerStopTouch', controllerId, touchId),
    controllerSetTouchPos: (controllerId, touchId, x, y) =>
      callAddon<void>('controllerSetTouchPos', controllerId, touchId, x, y),
    controllerOr: (outControllerId, aControllerId, bControllerId) =>
      callAddon<void>('controllerOr', outControllerId, aControllerId, bControllerId),
    controllerEquals: (aControllerId, bControllerId) =>
      callAddon<boolean>('controllerEquals', aControllerId, bControllerId),
  },
  orientation: {
    orientationTrackerCreate: () => callAddon<number>('orientationTrackerCreate'),
    orientationTrackerDestroy: (trackerId) => callAddon<void>('orientationTrackerDestroy', trackerId),
    accelZeroCreate: (realAccel) => callAddon<number>('accelZeroCreate', realAccel),
    accelZeroDestroy: (accelZeroId) => callAddon<void>('accelZeroDestroy', accelZeroId),
    accelZeroSetActive: (accelZeroId, x, y, z, realAccel) =>
      callAddon<void>('accelZeroSetActive', accelZeroId, x, y, z, realAccel),
    accelZeroSetInactive: (accelZeroId, realAccel) =>
      callAddon<void>('accelZeroSetInactive', accelZeroId, realAccel),
    orientationTrackerUpdate: (
      trackerId,
      gx,
      gy,
      gz,
      ax,
      ay,
      az,
      accelZeroIdOrNull,
      accelZeroApplied,
      timestampUs,
    ) =>
      callAddon<void>(
        'orientationTrackerUpdate',
        trackerId,
        gx,
        gy,
        gz,
        ax,
        ay,
        az,
        accelZeroIdOrNull,
        accelZeroApplied,
        timestampUs,
      ),
    orientationTrackerApplyToController: (trackerId, controllerId) =>
      callAddon<void>('orientationTrackerApplyToController', trackerId, controllerId),
  },
  regist: {
    registCreate: (logId, info: ChiakiRegistCreateInfo) =>
      callAddon<number>('registCreate', logId, info),
    registStart: (registId) => callAddon<number>('registStart', registId),
    registPollEvents: (registId) =>
      callAddon<ChiakiRegistEventSnapshot[]>('registPollEvents', registId),
    registStop: (registId) => callAddon<number>('registStop', registId),
    registDestroy: (registId) => callAddon<void>('registDestroy', registId),
  },
  session: {
    sessionCreate: (logId, connectInfo: ChiakiSessionConnectInfo) =>
      callAddon<number>('sessionCreate', logId, connectInfo),
    sessionStart: (sessionId) => callAddon<number>('sessionStart', sessionId),
    sessionStop: (sessionId) => callAddon<number>('sessionStop', sessionId),
    sessionJoin: (sessionId) => callAddon<number>('sessionJoin', sessionId),
    sessionDestroy: (sessionId) => callAddon<void>('sessionDestroy', sessionId),
    sessionSetControllerState: (sessionId, controllerId) =>
      callAddon<number>('sessionSetControllerState', sessionId, controllerId),
    sessionSetLoginPin: (sessionId, pin) =>
      callAddon<number>('sessionSetLoginPin', sessionId, pin),
    sessionGoHome: (sessionId) => callAddon<number>('sessionGoHome', sessionId),
    sessionGoToBed: (sessionId) => callAddon<number>('sessionGoToBed', sessionId),
    sessionToggleMicrophone: (sessionId, muted) =>
      callAddon<number>('sessionToggleMicrophone', sessionId, muted),
    sessionConnectMicrophone: (sessionId) =>
      callAddon<number>('sessionConnectMicrophone', sessionId),
    sessionPollEvents: (sessionId) =>
      callAddon<ChiakiSessionEventSnapshot[]>('sessionPollEvents', sessionId),
  },
};

contextBridge.exposeInMainWorld('chiakiApi', chiakiApi);
