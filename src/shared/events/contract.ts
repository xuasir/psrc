import type { ControllerNavigation, ControllerSnapshotDto } from "../rpc/controllers"
import type {
  HostDiscoveryStatusDto,
  HostSummaryDto,
  RegistrationEventDto,
  SessionSnapshotDto,
} from '../rpc/contract'
import type { PlaybackSnapshotDto } from '../rpc/playback'
import type { AccountSnapshotDto } from '../rpc/account'
import type { RemotePairingSnapshotDto } from '../rpc/pairing'

export interface AppLogEventDto {
  level: string
  scope: string
  message: string
  at: string
}

export interface PsrcEventSchema {
  controllersUpdated: ControllerSnapshotDto
  controllerNavigation: ControllerNavigation
  controllerMenu: Record<string, never>
  discoveryFailure: string | null
  closeRequested: { context: 'app' | 'stream' }
  remotePairingUpdated: RemotePairingSnapshotDto
  hostsUpdated: HostSummaryDto[]
  discoveryStatusChanged: HostDiscoveryStatusDto
  sessionUpdated: SessionSnapshotDto
  playbackUpdated: PlaybackSnapshotDto
  accountUpdated: AccountSnapshotDto
  registrationUpdated: RegistrationEventDto
  appLog: AppLogEventDto
}
