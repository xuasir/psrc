import type { RpcMethod } from './types'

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
}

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
}

export interface PsrcRpcSchema {
  app: {
    getVersion: RpcMethod<void, string>
    getIdentity: RpcMethod<void, AppIdentityDto>
    ping: RpcMethod<{ message: string }, { message: string, at: string }>
  }
  hosts: {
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
  }
  session: {
    getSnapshot: RpcMethod<void, SessionSnapshotDto>
    selectHost: RpcMethod<{ hostId?: string | null }, SessionActionResultDto>
    startRegistration: RpcMethod<{ hostId: string }, SessionActionResultDto>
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
  }
  settings: {
    getSnapshot: RpcMethod<void, SettingsSnapshotDto>
  }
}
