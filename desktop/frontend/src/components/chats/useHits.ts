import { useEffect, useRef, useState } from 'react'
import type { ChatHit } from '../../generated/protocol'
import { errorMessage } from '../../lib/errors'
import { chats$, searchChats } from '../../states/chats'

const SEARCH_DELAY_MS = 250
const SEARCH_AGAIN_MS = 1_000

/** Messages with the words typed, looked up once the typing pauses: in one
 *  account's chats, in all with an empty `account`, or only in `chat`. */
export function useHits(query: string, account: string, chat = 0) {
  const [state, setState] = useState({ asked: '', hits: [] as ChatHit[], more: false, error: '' })
  // How much had changed when the newest search began.
  const searched = useRef(0)
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  const asked = JSON.stringify([account, chat, query])
  const current = useRef(asked)
  current.current = asked
  const busy = useRef(false)
  const search = () => {
    busy.current = true
    searched.current = chats$.changes.peek()
    const wanted = () => current.current === asked
    searchChats(query, account, chat)
      .then(
        ({ hits, more }) => wanted() && setState({ asked, hits, more, error: '' }),
        (error) => wanted() && setState({ asked, hits: [], more: false, error: errorMessage(error, '') }),
      )
      .finally(() => {
        if (wanted()) busy.current = false
      })
  }
  useEffect(() => {
    busy.current = false
    clearTimeout(timer.current)
    if (query) timer.current = setTimeout(search, SEARCH_DELAY_MS)
    return () => clearTimeout(timer.current)
  }, [asked])
  const done = state.asked === asked
  // What was found may be gone since, and there may be more. Looked up now and
  // then, not each time: a first sync changes something all the while.
  useEffect(() => {
    if (!query || !done) return
    const again = setInterval(() => {
      if (!busy.current && searched.current !== chats$.changes.peek()) search()
    }, SEARCH_AGAIN_MS)
    return () => clearInterval(again)
  }, [asked, done])
  return { ...state, done }
}
