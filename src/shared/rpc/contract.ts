import type { ControllerConfigDto, ControllerSnapshotDto } from "./controllers"
import type { RpcMethod } from './types'
import type { ProfilesSnapshotDto, VideoTarget } from './settings'
import type { AccountSnapshotDto } from './account'
import type { ConnectionRoute, PlaybackSnapshotDto, PlayerActionDto, PlayerConfigDto } from './playback'
import type { HostPreparationDto, HostPreparationInputDto, HostRegistrationMetadataDto, HostWakeupResultDto, RemotePairingSnapshotDto } from './pairing'

export interface AppIdentityDto {
  name: string
  version: string
}

export type HostKind = 'discovered' | 'registered' | 'manual'
export type HostPlatform = 'unknown' | 'ps4' | 'ps5'
export type HostConnectionState = 'offline' | 'standby' | 'ready' | 'connecting' | 'connected'
export type HostCapability
  = 'localNetwork'
  | 'remoteNetwork'
  | 'wakeup'
  | 'registration'
  | 'streaming'
  | 'microphone'
  | 'haptics'

export interface HostSummaryDto {
  id: string
  name: string
  address?: string | null
  kind: HostKind
  platform: HostPlatform
  state: HostConnectionState
  capabilities: HostCapability[]
  labels: string[]
  lastSeenAt?: string | null
}

export interface HostLibraryDto { hosts: HostSummaryDto[], candidates: HostSummaryDto[] }

export interface HostDetailDto {
  id: string
  name: string
  address?: string | null
  kind: HostKind
  platform: HostPlatform
  state: HostConnectionState
  capabilities: HostCapability[]
  labels: string[]
  registeredAt?: string | null
  discovery?: HostDiscoveryObservationDto | null
  lastConnectedAt?: string | null
  lastSeenAt?: string | null
  note?: string | null
  registrationRecord?: HostRegistrationMetadataDto | null
}

export interface HostDiscoveryObservationDto {
  source: string
  protocol?: string | null
  confidence: number
  lastDiscoveredAt: string
  discoveredAddress: string
  discoveredState: HostConnectionState
}

export interface ManualHostDraftDto {
  id?: string | null
  name: string
  address: string
  platform: HostPlatform
  labels: string[]
  note?: string | null
}

export interface DiscoveredHostDraftDto {
  id: string
  name: string
  address: string
  platform: HostPlatform
  state: HostConnectionState
  capabilities: HostCapability[]
  labels: string[]
  note?: string | null
  seenAt: string
}

export interface HostDiscoveryStatusDto {
  running: boolean
  lastScanAt?: string | null
  generation?: number
}
export interface HostPreferencesDto { hidden: boolean, autoConnect: boolean, directAddresses?: string[], psnHostId?: string }

export type SessionPhase =
  | 'idle'
  | 'discovering'
  | 'registering'
  | 'connecting'
  | 'authenticating'
  | 'streaming'
  | 'disconnecting'
  | 'error'

export type RegistrationPhase =
  | 'idle'
  | 'preparing'
  | 'awaitingPin'
  | 'submittingCredentials'
  | 'finalizing'
  | 'completed'
  | 'cancelled'
  | 'failed'

export interface RegistrationSnapshotDto {
  phase: RegistrationPhase
  hostId?: string | null
  updatedAt: string
  message?: string | null
}

export interface SessionRecoverySnapshotDto {
  interrupted: boolean
  resumeAttempt: number
  resumeAttemptLimit: number
  interruptionReason?: string | null
}

export interface SessionSnapshotDto {
  phase: SessionPhase
  activeHostId?: string | null
  pendingHostId?: string | null
  registrationHostId?: string | null
  registration: RegistrationSnapshotDto
  recovery: SessionRecoverySnapshotDto
  updatedAt: string
  message?: string | null
  controlReady?: boolean
}

export interface SessionActionResultDto {
  accepted: boolean
  snapshot: SessionSnapshotDto
}

export type ControlSignalType =
  | 'loginPinRequested'
  | 'authenticated'
  | 'transportInterrupted'
  | 'transportRestored'
  | 'disconnected'

export interface RegistrationEventDto {
  registration: RegistrationSnapshotDto
  sessionPhase: SessionPhase
}

export interface SettingsSnapshotDto {
  theme: string
  language: string
  windowMode: string
  videoResolution: string
  videoFps: number
  startupPage: 'hosts' | 'remote' | 'controller' | 'settings'
  streamerMode: boolean
  keepScreenAwake: boolean
  disconnectAction: 'none' | 'sleepConsole' | 'askEveryTime'
  suspendAction: 'pauseOnly' | 'disconnect' | 'disconnectAndSleep'
}
export interface AudioDeviceDto { id: string, name: string, input: boolean, output: boolean, controllerAudio?: boolean }
export interface RuntimeLogStatusDto {
  directory: string
  tracePath: string
  droppedRecords: number
  ioFailures: number
}

export interface PsrcRpcSchema {
  controllers: {
    getSnapshot: RpcMethod<void, ControllerSnapshotDto>
    select: RpcMethod<{ id: string | null }, ControllerSnapshotDto>
    configure: RpcMethod<{ config: ControllerConfigDto }, ControllerSnapshotDto>
    capture: RpcMethod<{ enabled: boolean }, ControllerSnapshotDto>
    testRumble: RpcMethod<void, ControllerSnapshotDto>
    testTriggers: RpcMethod<void, ControllerSnapshotDto>
    testHaptics: RpcMethod<void, ControllerSnapshotDto>
    testSpeaker: RpcMethod<void, ControllerSnapshotDto>
    testMicrophone: RpcMethod<void, ControllerSnapshotDto>
    testLights: RpcMethod<void, ControllerSnapshotDto>
    focusStream: RpcMethod<void, ControllerSnapshotDto>
  }
  account: {
    getSnapshot: RpcMethod<void, AccountSnapshotDto>
    beginLogin: RpcMethod<void, AccountSnapshotDto>
    cancelLogin: RpcMethod<void, AccountSnapshotDto>
    refreshDevices: RpcMethod<void, AccountSnapshotDto>
    logout: RpcMethod<void, AccountSnapshotDto>
  }
  app: {
    confirmExit: RpcMethod<{ put_to_sleep: boolean }, Record<string, never>>
    getVersion: RpcMethod<void, string>
    getIdentity: RpcMethod<void, AppIdentityDto>
    ping: RpcMethod<{ message: string }, { message: string, at: string }>
    exportDiagnostics: RpcMethod<void, { path: string }>
    getLogStatus: RpcMethod<void, RuntimeLogStatusDto | null>
    openLogsDirectory: RpcMethod<void, Record<string, never>>
  }
  hosts: {
    getLibrary: RpcMethod<void, HostLibraryDto>
    validateAddress: RpcMethod<{ address: string }, string>
    stageManual: RpcMethod<{ draft: ManualHostDraftDto }, HostDetailDto>
    saveHost: RpcMethod<{ hostId: string, associateWith?: string | null }, HostDetailDto>
    discardStaged: RpcMethod<{ hostId: string }, { discarded: boolean }>
    getDiscoveryError: RpcMethod<void, string | null>
    getPreferences: RpcMethod<void, Record<string, HostPreferencesDto>>
    updatePreferences: RpcMethod<{ hostId: string, preferences: HostPreferencesDto }, Record<string, HostPreferencesDto>>
    getPinStatus: RpcMethod<{ hostId: string }, { saved: boolean }>
    savePin: RpcMethod<{ hostId: string, pin: string }, { saved: boolean }>
    clearPin: RpcMethod<{ hostId: string }, { saved: boolean }>
    listHosts: RpcMethod<void, HostSummaryDto[]>
    getById: RpcMethod<{ hostId: string }, HostDetailDto>
    upsertManual: RpcMethod<{ draft: ManualHostDraftDto }, HostDetailDto>
    ingestDiscoverySnapshot: RpcMethod<{
      hosts: DiscoveredHostDraftDto[]
      scannedAt?: string | null
    }, HostSummaryDto[]>
    delete: RpcMethod<{ hostId: string }, { deleted: boolean }>
    updateDiscoveryStatus: RpcMethod<{ status: HostDiscoveryStatusDto }, HostDiscoveryStatusDto>
    getDiscoveryStatus: RpcMethod<void, HostDiscoveryStatusDto>
    wakeHost: RpcMethod<{ hostId: string }, HostWakeupResultDto>
    probeReady: RpcMethod<{ hostId: string }, boolean>
  }
  session: {
    pairRemote: RpcMethod<{ hostId: string, deviceId: string }, { paired: boolean }>
    getRemotePairing: RpcMethod<void, RemotePairingSnapshotDto | null>
    cancelRemotePairing: RpcMethod<void, Record<string, never>>
    getSnapshot: RpcMethod<void, SessionSnapshotDto>
    getPlayback: RpcMethod<void, PlaybackSnapshotDto>
    startStreaming: RpcMethod<{ hostId: string, config?: PlayerConfigDto, route: ConnectionRoute, deviceId?: string | null }, PlaybackSnapshotDto>
    configurePlayer: RpcMethod<{ generation: number, config: PlayerConfigDto }, PlaybackSnapshotDto>
    playerAction: RpcMethod<{ generation: number, request: PlayerActionDto }, PlaybackSnapshotDto>
    selectHost: RpcMethod<{ hostId?: string | null }, SessionActionResultDto>
    prepareRegistration: RpcMethod<{ hostId: string, input: HostPreparationInputDto }, HostPreparationDto>
    startRegistration: RpcMethod<{ hostId: string, input?: HostPreparationInputDto }, SessionActionResultDto>
    submitRegistrationPin: RpcMethod<{ pin: string }, SessionActionResultDto>
    submitRegistrationCredentials: RpcMethod<{ payload: string }, SessionActionResultDto>
    finalizeRegistration: RpcMethod<void, SessionActionResultDto>
    submitControlLoginPin: RpcMethod<{ pin: string }, SessionActionResultDto>
    applyControlSignal: RpcMethod<{
      signalType: ControlSignalType
      pinIncorrect?: boolean
      reason?: string | null
    }, SessionActionResultDto>
    pollControlSignal: RpcMethod<void, SessionActionResultDto>
    reportTransportInterruption: RpcMethod<{ reason: string }, SessionActionResultDto>
    resumeSession: RpcMethod<void, SessionActionResultDto>
    cancelRegistration: RpcMethod<void, SessionActionResultDto>
    connect: RpcMethod<{ hostId: string }, SessionActionResultDto>
    disconnect: RpcMethod<void, SessionActionResultDto>
    connectRemote: RpcMethod<{ hostId: string, deviceId?: string | null }, SessionActionResultDto>
  }
  settings: {
    getSnapshot: RpcMethod<void, SettingsSnapshotDto>
    update: RpcMethod<{ settings: SettingsSnapshotDto }, SettingsSnapshotDto>
    getAudioDevices: RpcMethod<void, AudioDeviceDto[]>
    getProfiles: RpcMethod<void, ProfilesSnapshotDto>
    getProfileConfig: RpcMethod<{ target: VideoTarget }, PlayerConfigDto>
    updateProfileConfig: RpcMethod<{ target: VideoTarget, config: PlayerConfigDto, warning: number, stats: boolean }, ProfilesSnapshotDto>
    createProfile: RpcMethod<{ name: string }, ProfilesSnapshotDto>
    selectProfile: RpcMethod<{ id: string }, ProfilesSnapshotDto>
    deleteProfile: RpcMethod<{ id: string }, ProfilesSnapshotDto>
    exportSettings: RpcMethod<void, { json: string, path: string }>
    importSettings: RpcMethod<{ json: string }, { general: SettingsSnapshotDto, profiles: ProfilesSnapshotDto }>
  }
}
