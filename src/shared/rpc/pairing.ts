export type ProtocolProfile = 'ps4V8' | 'ps4V9' | 'ps4V10' | 'ps5V1'
export interface HostPreparationInputDto {
  profile: ProtocolProfile | null
  confirmations: {
    remotePlayEnabled: boolean
    accountMatches: boolean
    pairingScreenOpen: boolean
    consoleReady: boolean
  }
  replaceExisting: boolean
  accountKind: 'accountId' | 'onlineId'
}
export interface HostPreparationDto {
  hostId: string
  deviceId: string | null
  displayName: string
  address: string
  registrationPort: number
  sessionPort: number
  profile: ProtocolProfile | null
  systemVersion: string | null
  state: string
  alreadyPaired: boolean
  discoveryFresh: boolean
  ready: boolean
  requirements: string[]
}
export interface HostRegistrationMetadataDto {
  target: { profile: ProtocolProfile, psnAccountId?: string | null }
  credentialRef: string | null
  serverMac: string
  serverNickname: string | null
  completedAt: string
}
export interface HostWakeupResultDto {
  hostId: string
  submitted: boolean
  discoveryGeneration: number
  awaitingDiscovery: boolean
}
export interface RemotePairingSnapshotDto {
  hostId: string
  stage: 'opening' | 'connecting' | 'registering' | 'cleaning' | 'completed' | 'failed' | 'cancelled'
  message: string | null
}
