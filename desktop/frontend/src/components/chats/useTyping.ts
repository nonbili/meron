import { useEffect, useMemo } from 'react'
import type { Chat } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'

/** How often to say it again. */
const AGAIN_AFTER = 4_000
/** Without a key pressed for this long, it is over. */
const IDLE = 5_000

/** Tells the others in a chat while the user is writing. */
export function useTyping({ account_id, id: chat_id }: Chat) {
  const typing = useMemo(() => {
    let told = 0
    let idle: ReturnType<typeof setTimeout> | undefined
    // Nothing depends on whether they hear of it.
    const tell = (typing: boolean) => void invoke('chat.typing', { account_id, chat_id, typing }).catch(() => {})
    const stop = () => {
      clearTimeout(idle)
      if (told) tell(false)
      told = 0
    }
    const typed = (text: string) => {
      if (!text.trim()) return stop()
      clearTimeout(idle)
      idle = setTimeout(stop, IDLE)
      if (Date.now() - told < AGAIN_AFTER) return
      told = Date.now()
      tell(true)
    }
    return { typed, stop }
  }, [account_id, chat_id])
  useEffect(() => typing.stop, [typing])
  return typing
}
