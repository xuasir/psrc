import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type { PsrcEventSchema } from '../shared/events/contract'

export async function listenEvent<TKey extends keyof PsrcEventSchema>(
  event: TKey,
  handler: (payload: PsrcEventSchema[TKey]) => void,
): Promise<UnlistenFn> {
  return listen<PsrcEventSchema[TKey]>(event, message => {
    handler(message.payload)
  })
}
