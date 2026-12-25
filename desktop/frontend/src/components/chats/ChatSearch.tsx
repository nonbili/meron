import { useValue } from '@legendapp/state/react'
import { AlertCircle, ChevronDown, ChevronUp, Search, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { Chat } from '../../generated/protocol'
import { useTranslation } from '../../lib/i18n'
import { chats$ } from '../../states/chats'
import { IconButton } from '../button/IconButton'
import { useChatLabels } from './labels'
import { useHits } from './useHits'

/** Finds words in the open chat, and goes from one message with them to the
 *  next, from the newest one up. */
export function ChatSearch({ chat, onShow }: { chat: Chat; onShow: (messageId: number) => void }) {
  const { t } = useTranslation()
  const label = useChatLabels()
  const input = useRef<HTMLInputElement>(null)
  const focus = useValue(chats$.searchFocus)
  const [typed, setTyped] = useState('')
  const query = typed.trim()
  const { hits: found, more, error, done } = useHits(query, chat.account_id, chat.id)
  const hits = query && done ? found : []
  const [current, setCurrent] = useState(0)
  const at = hits.findIndex((hit) => hit.message_id === current)

  useEffect(() => {
    input.current?.focus()
    input.current?.select()
  }, [focus])

  const go = (id: number) => {
    setCurrent(id)
    onShow(id)
  }
  // Once for each query: what comes in later must not move the chat.
  const answered = useRef('')
  useEffect(() => {
    if (!query) {
      answered.current = ''
      setCurrent(0)
    }
    if (!query || !done || answered.current === query) return
    answered.current = query
    // More letters of the same word can still be in the same message.
    if (hits.length && at < 0) go(hits[0].message_id)
  }, [query, done])

  const step = (by: 1 | -1) => {
    if (!hits.length) return
    go(hits[at < 0 ? 0 : (at + by + hits.length) % hits.length].message_id)
  }
  const close = () => chats$.searching.set('')

  return (
    <div role="search" className="flex min-w-0 flex-1 items-center">
      <Search size={14} aria-hidden="true" className="ml-2 shrink-0 text-secondary" />
      <input
        ref={input}
        autoFocus
        value={typed}
        onChange={(event) => setTyped(event.target.value)}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing || event.keyCode === 229) return
          if (event.key === 'Enter') step(event.shiftKey ? -1 : 1)
          else if (event.key === 'Escape') close()
          else return
          event.preventDefault()
          event.stopPropagation()
        }}
        placeholder={label('searchInChat')}
        aria-label={label('searchInChat')}
        className="ml-2 w-40 min-w-0 flex-1 border-none bg-transparent text-xs text-primary placeholder-secondary outline-none"
      />
      {error && query ? (
        <span role="alert" aria-label={error} title={error} className="mx-1 shrink-0 text-rose-500">
          <AlertCircle size={14} />
        </span>
      ) : (
        <span role="status" className="min-w-10 shrink-0 px-1 text-center text-[0.625rem] font-semibold text-secondary">
          {query && done ? `${at + 1}/${hits.length}${more ? '+' : ''}` : ''}
        </span>
      )}
      <IconButton icon={ChevronUp} label={t('chat.previousMatch')} disabled={!hits.length} onClick={() => step(1)} />
      <IconButton icon={ChevronDown} label={t('chat.nextMatch')} disabled={!hits.length} onClick={() => step(-1)} />
      <IconButton icon={X} label={label('close')} onClick={close} />
    </div>
  )
}
