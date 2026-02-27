export const CHIAKI_TARGETS = {
  PS4_8: 800,
  PS4_9: 900,
  PS4_10: 1000,
  PS5_1: 1000100,
} as const;

export type ChiakiTargets = typeof CHIAKI_TARGETS;

export const CORE_METHODS = [
  'libInit',
  'errorString',
  'rpVersionString',
  'rpApplicationReasonString',
  'quitReasonString',
  'quitReasonIsError',
  'targetIsPs5',
  'timeNowMonotonicUs',
  'timeNowMonotonicMs',
  'connectVideoProfilePreset',
  'discoveryHostStateString',
  'logLevelChar',
] as const;

export const LOG_METHODS = ['logCreate', 'logSetLevel', 'logDestroy', 'logPoll'] as const;

export const DISCOVERY_METHODS = [
  'discoveryServiceCreate',
  'discoveryServiceDestroy',
  'discoveryServicePollHosts',
  'discoveryWakeup',
] as const;

export const HOLEPUNCH_METHODS = [
  'holepunchGenerateClientDeviceUid',
  'holepunchListDevices',
  'holepunchSessionCreate',
  'holepunchSessionDestroy',
  'holepunchSessionCreateRemote',
  'holepunchSessionStart',
  'holepunchSessionUpnpDiscover',
  'holepunchSessionPunchHole',
  'holepunchSessionCancel',
] as const;

export const CONTROLLER_METHODS = [
  'controllerCreate',
  'controllerDestroy',
  'controllerSetIdle',
  'controllerPatch',
  'controllerGet',
  'controllerStartTouch',
  'controllerStopTouch',
  'controllerSetTouchPos',
  'controllerOr',
  'controllerEquals',
] as const;

export const ORIENTATION_METHODS = [
  'orientationTrackerCreate',
  'orientationTrackerDestroy',
  'accelZeroCreate',
  'accelZeroDestroy',
  'accelZeroSetActive',
  'accelZeroSetInactive',
  'orientationTrackerUpdate',
  'orientationTrackerApplyToController',
] as const;

export const REGIST_METHODS = [
  'registCreate',
  'registStart',
  'registPollEvents',
  'registStop',
  'registDestroy',
] as const;

export const SESSION_METHODS = [
  'sessionCreate',
  'sessionStart',
  'sessionStop',
  'sessionJoin',
  'sessionDestroy',
  'sessionSetControllerState',
  'sessionSetLoginPin',
  'sessionGoHome',
  'sessionGoToBed',
  'sessionToggleMicrophone',
  'sessionConnectMicrophone',
  'sessionPollEvents',
] as const;

export const CHIAKI_METHODS = [
  ...CORE_METHODS,
  ...LOG_METHODS,
  ...DISCOVERY_METHODS,
  ...HOLEPUNCH_METHODS,
  ...CONTROLLER_METHODS,
  ...ORIENTATION_METHODS,
  ...REGIST_METHODS,
  ...SESSION_METHODS,
] as const;

export type ChiakiMethodName = (typeof CHIAKI_METHODS)[number];

export interface ChiakiLogEntry {
  level: number;
  message: string;
}

export interface ChiakiDiscoveryHostSnapshot {
  ps5: boolean;
  state: number;
  stateText: string | null;
  target: number;
  hostRequestPort: number;
  hostAddr: string;
  systemVersion: string;
  deviceDiscoveryProtocolVersion: string;
  hostName: string;
  hostType: string;
  hostId: string;
  runningAppTitleid: string;
  runningAppName: string;
}

export interface ChiakiDiscoverySnapshot {
  generation: number;
  hosts: ChiakiDiscoveryHostSnapshot[];
}

export interface ChiakiRegisteredHostSnapshot {
  target: number;
  serverNickname: string;
  serverMacHex: string;
  rpRegistKeyHex: string;
  rpKeyType: number;
  rpKeyHex: string;
  consolePin: number;
}

export interface ChiakiRegistEventSnapshot {
  type: number;
  registeredHost?: ChiakiRegisteredHostSnapshot;
}

export interface ChiakiRegistCreateInfo {
  target?: number;
  host: string;
  broadcast?: boolean;
  psnOnlineId?: string;
  psnAccountId?: string;
  pin?: number;
  consolePin?: number;
}

export interface ChiakiSessionVideoProfile {
  width?: number;
  height?: number;
  maxFps?: number;
  bitrate?: number;
  codec?: number;
}

export interface ChiakiSessionConnectInfo {
  host: string;
  registKey: string;
  morning: string;
  target?: number;
  ps5?: boolean;
  videoProfile?: ChiakiSessionVideoProfile;
  videoProfileAutoDowngrade?: boolean;
  enableKeyboard?: boolean;
  enableDualsense?: boolean;
  audioVideoDisabled?: number;
  autoRegist?: boolean;
  packetLossMax?: number;
  psnAccountId?: string;
  holepunchSessionId?: number;
}

export interface ChiakiSessionEventSnapshot {
  type: number;
  reason?: number;
  reasonStr?: string;
  pinIncorrect?: boolean;
  finished?: boolean;
  text?: string;
  serverNickname?: string;
  unknown?: number;
  left?: number;
  right?: number;
  typeLeft?: number;
  typeRight?: number;
  leftHex?: string;
  rightHex?: string;
  ledHex?: string;
  playerIndex?: number;
  registeredHost?: {
    target: number;
    serverNickname: string;
    rpRegistKeyHex: string;
    rpKeyType: number;
    rpKeyHex: string;
  };
  intensity?: number;
}

export interface ChiakiControllerTouch {
  id: number;
  x: number;
  y: number;
}

export interface ChiakiControllerStateSnapshot {
  buttons: number;
  l2State: number;
  r2State: number;
  leftX: number;
  leftY: number;
  rightX: number;
  rightY: number;
  gyroX: number;
  gyroY: number;
  gyroZ: number;
  accelX: number;
  accelY: number;
  accelZ: number;
  orientX: number;
  orientY: number;
  orientZ: number;
  orientW: number;
  touches: ChiakiControllerTouch[];
}

export interface ChiakiControllerStatePatch {
  buttons?: number;
  l2State?: number;
  r2State?: number;
  leftX?: number;
  leftY?: number;
  rightX?: number;
  rightY?: number;
  gyroX?: number;
  gyroY?: number;
  gyroZ?: number;
  accelX?: number;
  accelY?: number;
  accelZ?: number;
  orientX?: number;
  orientY?: number;
  orientZ?: number;
  orientW?: number;
}

export interface ChiakiCoreApi {
  readonly targets: ChiakiTargets;
  libInit: () => Promise<number>;
  errorString: (code: number) => Promise<string>;
  rpVersionString: (target: number) => Promise<string | null>;
  rpApplicationReasonString: (reason: number) => Promise<string>;
  quitReasonString: (reason: number) => Promise<string>;
  quitReasonIsError: (reason: number) => Promise<boolean>;
  targetIsPs5: (target: number) => Promise<boolean>;
  timeNowMonotonicUs: () => Promise<number>;
  timeNowMonotonicMs: () => Promise<number>;
  connectVideoProfilePreset: (
    resolutionPreset: number,
    fpsPreset: number,
  ) => Promise<Record<string, unknown>>;
  discoveryHostStateString: (state: number) => Promise<string>;
  logLevelChar: (level: number) => Promise<string>;
}

export interface ChiakiLogApi {
  logCreate: (levelMask: number) => Promise<number>;
  logSetLevel: (logId: number, levelMask: number) => Promise<number>;
  logDestroy: (logId: number) => Promise<void>;
  logPoll: (logId: number) => Promise<ChiakiLogEntry[]>;
}

export interface ChiakiDiscoveryApi {
  discoveryServiceCreate: (logId: number, options: Record<string, unknown>) => Promise<number>;
  discoveryServiceDestroy: (serviceId: number) => Promise<void>;
  discoveryServicePollHosts: (serviceId: number) => Promise<ChiakiDiscoverySnapshot>;
  discoveryWakeup: (
    logId: number,
    serviceIdOrNull: number | null,
    host: string,
    credential: number | bigint,
    ps5: boolean,
  ) => Promise<number>;
}

export interface ChiakiHolepunchApi {
  holepunchGenerateClientDeviceUid: () => Promise<string>;
  holepunchListDevices: (logId: number, oauthToken: string, consoleType: string) => Promise<unknown[]>;
  holepunchSessionCreate: (logId: number, oauthToken: string) => Promise<number>;
  holepunchSessionDestroy: (sessionId: number) => Promise<void>;
  holepunchSessionCreateRemote: (sessionId: number) => Promise<number>;
  holepunchSessionStart: (sessionId: number, deviceUidHex: string, consoleType: string) => Promise<number>;
  holepunchSessionUpnpDiscover: (sessionId: number) => Promise<number>;
  holepunchSessionPunchHole: (sessionId: number, portType: number) => Promise<number>;
  holepunchSessionCancel: (sessionId: number, stopThread: boolean) => Promise<number>;
}

export interface ChiakiControllerApi {
  controllerCreate: () => Promise<number>;
  controllerDestroy: (controllerId: number) => Promise<void>;
  controllerSetIdle: (controllerId: number) => Promise<void>;
  controllerPatch: (controllerId: number, patch: ChiakiControllerStatePatch) => Promise<void>;
  controllerGet: (controllerId: number) => Promise<ChiakiControllerStateSnapshot>;
  controllerStartTouch: (controllerId: number, x: number, y: number) => Promise<number>;
  controllerStopTouch: (controllerId: number, touchId: number) => Promise<void>;
  controllerSetTouchPos: (controllerId: number, touchId: number, x: number, y: number) => Promise<void>;
  controllerOr: (outControllerId: number, aControllerId: number, bControllerId: number) => Promise<void>;
  controllerEquals: (aControllerId: number, bControllerId: number) => Promise<boolean>;
}

export interface ChiakiOrientationApi {
  orientationTrackerCreate: () => Promise<number>;
  orientationTrackerDestroy: (trackerId: number) => Promise<void>;
  accelZeroCreate: (realAccel: boolean) => Promise<number>;
  accelZeroDestroy: (accelZeroId: number) => Promise<void>;
  accelZeroSetActive: (
    accelZeroId: number,
    x: number,
    y: number,
    z: number,
    realAccel: boolean,
  ) => Promise<void>;
  accelZeroSetInactive: (accelZeroId: number, realAccel: boolean) => Promise<void>;
  orientationTrackerUpdate: (
    trackerId: number,
    gx: number,
    gy: number,
    gz: number,
    ax: number,
    ay: number,
    az: number,
    accelZeroIdOrNull: number | null,
    accelZeroApplied: boolean,
    timestampUs: number,
  ) => Promise<void>;
  orientationTrackerApplyToController: (trackerId: number, controllerId: number) => Promise<void>;
}

export interface ChiakiRegistApi {
  registCreate: (logId: number, info: ChiakiRegistCreateInfo) => Promise<number>;
  registStart: (registId: number) => Promise<number>;
  registPollEvents: (registId: number) => Promise<ChiakiRegistEventSnapshot[]>;
  registStop: (registId: number) => Promise<number>;
  registDestroy: (registId: number) => Promise<void>;
}

export interface ChiakiSessionApi {
  sessionCreate: (logId: number, connectInfo: ChiakiSessionConnectInfo) => Promise<number>;
  sessionStart: (sessionId: number) => Promise<number>;
  sessionStop: (sessionId: number) => Promise<number>;
  sessionJoin: (sessionId: number) => Promise<number>;
  sessionDestroy: (sessionId: number) => Promise<void>;
  sessionSetControllerState: (sessionId: number, controllerId: number) => Promise<number>;
  sessionSetLoginPin: (sessionId: number, pin: string) => Promise<number>;
  sessionGoHome: (sessionId: number) => Promise<number>;
  sessionGoToBed: (sessionId: number) => Promise<number>;
  sessionToggleMicrophone: (sessionId: number, muted: boolean) => Promise<number>;
  sessionConnectMicrophone: (sessionId: number) => Promise<number>;
  sessionPollEvents: (sessionId: number) => Promise<ChiakiSessionEventSnapshot[]>;
}

export interface ChiakiApi {
  readonly core: ChiakiCoreApi;
  readonly log: ChiakiLogApi;
  readonly discovery: ChiakiDiscoveryApi;
  readonly holepunch: ChiakiHolepunchApi;
  readonly controller: ChiakiControllerApi;
  readonly orientation: ChiakiOrientationApi;
  readonly regist: ChiakiRegistApi;
  readonly session: ChiakiSessionApi;
}
