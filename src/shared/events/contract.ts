import type {
  HostDiscoveryStatusDto,
  HostSummaryDto,
  RegistrationEventDto,
  SessionSnapshotDto,
} from '../rpc/contract'

export interface AppLogEventDto {
  level: string
  scope: string
  message: string
  at: string
}

export interface PsrcEventSchema {
  hostsUpdated: HostSummaryDto[]
  discoveryStatusChanged: HostDiscoveryStatusDto
  sessionUpdated: SessionSnapshotDto
  registrationUpdated: RegistrationEventDto
  appLog: AppLogEventDto
}
