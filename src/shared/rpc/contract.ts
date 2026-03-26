import type { RpcMethod } from './types'

export interface AppIdentityDto {
  name: string
  version: string
}

export interface PsrcRpcSchema {
  app: {
    getVersion: RpcMethod<void, string>
    getIdentity: RpcMethod<void, AppIdentityDto>
    ping: RpcMethod<{ message: string }, { message: string, at: string }>
  }
}
