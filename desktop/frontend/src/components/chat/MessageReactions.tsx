import { useTranslation } from '../../lib/i18n'
import { useValue } from '@legendapp/state/react'
import { shownReactions } from '../../states/reactions'
import type { Message } from '../../types'

/** The emoji people reacted with, one chip per emoji; who did is in its title. */
export function MessageReactions({ message }: { message: Message }) {
  const { t } = useTranslation()
  const reactions = useValue(() => shownReactions(message))
  if (!reactions.length) return null
  const people = new Map<string, string[]>()
  for (const reaction of reactions) {
    const name = reaction.outgoing ? t('chat.you') : reaction.from_name || reaction.from_addr
    people.set(reaction.emoji, [...(people.get(reaction.emoji) ?? []), name])
  }
  return (
    <div className="mt-2 flex flex-wrap gap-1">
      {[...people].map(([emoji, names]) => (
        <span
          key={emoji}
          role="img"
          title={names.join(', ')}
          aria-label={`${emoji} ${names.join(', ')}`}
          className="inline-flex items-center gap-1 rounded-full border border-border/40 bg-black/[0.04] px-2 py-0.5 text-sm leading-5 select-none dark:bg-white/[0.06]"
        >
          {emoji}
          {names.length > 1 && <span className="text-[0.6875rem] text-secondary">{names.length}</span>}
        </span>
      ))}
    </div>
  )
}
