import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import type { Chat, ChatMember, ChatMembers } from '../../generated/protocol'
import { invoke } from '../../lib/bridge'
import { mentionAt } from './compose'
import { useChatLabels } from './labels'

type Suggested = { start: number; end: number; members: ChatMember[]; active: number }

/** Suggests whom to mention while an `@` is being typed. */
export function useMentions(chat: Chat, put: (start: number, end: number, member: ChatMember) => void) {
  const label = useChatLabels()
  const [suggested, setSuggested] = useState<Suggested | null>(null)
  /** Only the last answer counts. */
  const asked = useRef(0)
  /** One at a time: the next has what was typed since. */
  const asking = useRef<string | null>(null)
  /** Where the name being typed ends. */
  const caret = useRef(0)
  const active = useRef<HTMLButtonElement>(null)

  const close = () => {
    asked.current++
    setSuggested(null)
  }

  /** Elsewhere, what is typed next isn't the name any more. */
  const moved = (start: number, end: number) => {
    if (start !== caret.current || end !== start) close()
  }

  const look = (text: string, at: number) => {
    caret.current = at
    const found = chat.kind === 'direct' ? null : mentionAt(text, at)
    if (!found) return close()
    const turn = ++asked.current
    const ask = async (typed: string) => {
      asking.current = typed
      try {
        // Without them there is nothing to suggest, which is no trouble.
        const answer = await invoke<ChatMembers>('chat.members', {
          account_id: chat.account_id,
          chat_id: chat.id,
          typed,
        }).catch(() => null)
        return answer?.members ?? []
      } finally {
        asking.current = null
      }
    }
    // While one is on its way, wait for it and see whether this still matters.
    const start = async () => {
      while (asking.current !== null) {
        await new Promise((resolve) => setTimeout(resolve, 60))
        if (turn !== asked.current) return
      }
      const members = await ask(found.typed)
      if (turn !== asked.current) return
      setSuggested(members.length ? { start: found.start, end: at, members, active: 0 } : null)
    }
    void start()
  }

  const pick = (member: ChatMember) => {
    if (suggested) put(suggested.start, suggested.end, member)
    close()
  }

  useEffect(() => {
    // Not returned: newer browsers answer with a promise, which isn't a cleanup.
    active.current?.scrollIntoView?.({ block: 'nearest' })
  }, [suggested?.active])

  /** Whether the key was for the list. */
  const onKey = (event: KeyboardEvent) => {
    if (!suggested) return false
    const { members, active } = suggested
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key]
    if (step) setSuggested({ ...suggested, active: (active + step + members.length) % members.length })
    else if ((event.key === 'Enter' && !event.shiftKey) || event.key === 'Tab') pick(members[active])
    else if (event.key === 'Escape') close()
    else return false
    event.preventDefault()
    event.stopPropagation()
    return true
  }

  const list = suggested && (
    <div
      role="listbox"
      aria-label={label('mention')}
      className="absolute inset-x-0 bottom-full z-20 mb-2 max-h-56 overflow-y-auto rounded-xl border border-border bg-raised p-1 shadow-xl"
    >
      {suggested.members.map((member, index) => (
        <button
          key={member.id || member.text}
          ref={index === suggested.active ? active : undefined}
          type="button"
          role="option"
          aria-selected={index === suggested.active}
          // The text keeps the focus.
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => pick(member)}
          className={`flex w-full items-baseline gap-2 rounded-lg px-3 py-1.5 text-left text-xs ${
            index === suggested.active ? 'bg-accent/15' : 'hover:bg-accent/10'
          }`}
        >
          <span className="truncate font-semibold text-primary">{member.name}</span>
          {member.handle && member.handle !== member.name && (
            <span className="truncate text-secondary">
              {member.handle.startsWith('@') ? member.handle : `@${member.handle}`}
            </span>
          )}
        </button>
      ))}
    </div>
  )
  return { look, moved, close, onKey, list }
}
