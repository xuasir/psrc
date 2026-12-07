import type { PsrcRpcSchema } from '../shared/rpc/contract'
import type { RpcEnvelope, RpcInvokePayload } from '../shared/rpc/protocol'
import type { RpcClient } from '../shared/rpc/types'
import { createRpcClient } from '../shared/rpc/client'
import { invoke } from '@tauri-apps/api/core'
import { recordFrontendEvent } from './diagnostics'

let rpcRequestSeq = 0

interface RpcCallError extends Error {
  code?: string
  details?: unknown
}

async function invokeByTauri(payload: RpcInvokePayload): Promise<unknown> {
  const requestId = ++rpcRequestSeq
  const startedAt = performance.now()
  // 参数可能携带账号、PIN 或授权回调；日志只记录方法和耗时。

  try {
    const envelope = (await invoke('rpc_invoke', { payload })) as RpcEnvelope
    const duration = Math.round(performance.now() - startedAt)

    if (envelope.ok) {
      console.info(
        `[ui->rust][rpc][out][#${requestId}] ${payload.namespace}.${payload.method} ok ${duration}ms`,
      )
      return envelope.data
    }

    const error = new Error(envelope.error?.message ?? 'Unknown RPC error') as RpcCallError
    error.code = envelope.error?.code
    error.details = envelope.error?.details
    throw error
  }
  catch (error) {
    if (!(error instanceof Error && 'code' in error)) recordFrontendEvent('rpc-transport-error')
    const duration = Math.round(performance.now() - startedAt)
    console.error(
      `[ui->rust][rpc][out][#${requestId}] ${payload.namespace}.${payload.method} err ${duration}ms`,
    )
    throw error
  }
}

// 统一暴露函数式 RPC 门面，保持与参考项目相同的调用方式。
export const rpc: RpcClient<PsrcRpcSchema> = createRpcClient<PsrcRpcSchema>(invokeByTauri)
