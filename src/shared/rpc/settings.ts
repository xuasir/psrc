import type { PlayerConfigDto } from './playback'

export type VideoTarget = 'ps5' | 'ps4' | 'local'
export type VideoProfileDto = Pick<PlayerConfigDto,
  'width' | 'height' | 'fps' | 'bitrateKbps' | 'codec' | 'aspect' | 'preset' | 'displayP3' | 'forceSdr' | 'sharpening'>
export type AudioNetworkProfileDto = Omit<PlayerConfigDto, keyof VideoProfileDto> & {
  packetLossWarningPercent: number
  showStatsOverlay: boolean
}
export interface UserProfileDto {
  id: string
  name: string
  ps5: VideoProfileDto
  ps4: VideoProfileDto
  local: VideoProfileDto
  audioNetwork: AudioNetworkProfileDto
}
export interface ProfilesSnapshotDto {
  version: number
  activeProfileId: string
  profiles: UserProfileDto[]
}
