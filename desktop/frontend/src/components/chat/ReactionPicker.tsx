import { useTranslation } from '../../lib/i18n'
import { REACTION_EMOJI, reactToMessage, shownReactions } from '../../states/reactions'
import type { Message } from '../../types'
import { useValue } from '@legendapp/state/react'

/** The emoji to react to a message with, at the top of its menu. */
export function ReactionPicker({ message, onClose }: { message: Message; onClose: () => void }) {
  const { t } = useTranslation()
  const mine = useValue(() => shownReactions(message).flatMap((r) => (r.outgoing ? [r.emoji] : [])))
  return (
    <div role="group" aria-label={t('chat.actions.react')} className="px-1.5 py-1">
      <div className="flex">
        {REACTION_EMOJI.map((emoji) => {
          const reacted = mine.includes(emoji)
          return (
            <button
              key={emoji}
              type="button"
              disabled={reacted}
              aria-pressed={reacted}
              aria-label={`${t('chat.actions.react')} ${emoji}`}
              onClick={() => {
                onClose()
                reactToMessage(message, emoji)
              }}
              className={`flex h-8 w-8 items-center justify-center rounded-lg text-lg transition-colors ${
                reacted ? 'bg-accent/15' : 'cursor-pointer hover:bg-hover'
              }`}
            >
              {emoji}
            </button>
          )
        })}
      </div>
      {/* People whose mail app doesn't know reactions get a message for each. */}
      <p className="w-0 min-w-full px-1 pt-1 text-[0.6875rem] text-secondary">{t('chat.reactNote')}</p>
    </div>
  )
}
