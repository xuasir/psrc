export interface RemoteDeviceDto {
  hostId: string
  deviceId: string
  name: string
  remotePlayEnabled: boolean
}
export interface AccountSnapshotDto {
  signedIn: boolean
  authorizing: boolean
  accountId: string | null
  onlineId: string | null
  expiresAt: number | null
  devices: RemoteDeviceDto[]
  error: string | null
}
