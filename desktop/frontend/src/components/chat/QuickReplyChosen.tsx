import { Reply, X } from 'lucide-react'
import { useTranslation } from '../../lib/i18n'
import { withoutQuotedTail } from '../../states/composeQuote'
import { chooseReplyTarget } from '../../states/quickReply'
import type { Message } from '../../types'

/** The message the user chose to answer, over the reply's text: its sender and
 * the first of what they wrote, or why that won't be quoted. */
export function QuickReplyChosen({
  message,
  encrypt,
  withheld,
}: {
  message: Message
  encrypt: boolean
  withheld: boolean
}) {
  const { t } = useTranslation()
  const snippet = (withoutQuotedTail(message).body ?? '').slice(0, 400).replace(/\s+/g, ' ').trim() || message.subject
  const unquoted = withheld
    ? t('crypto.quoteWithheld')
    : message.crypto?.encrypted && !encrypt
      ? t('crypto.toggle.offMessage')
      : ''
  return (
    <div className="flex items-center gap-2 pl-1.5 text-xs">
      <Reply size={14} className="shrink-0 text-accent" />
      <div className="min-w-0 flex-1">
        <div className="truncate font-medium text-accent">{message.from_name || message.from_addr}</div>
        <div className={unquoted ? 'text-secondary' : 'truncate text-secondary'}>{unquoted || snippet}</div>
      </div>
      <button
        type="button"
        aria-label={t('buttons.cancel')}
        title={t('buttons.cancel')}
        onClick={() => chooseReplyTarget(null)}
        className="flex h-6 w-6 shrink-0 cursor-pointer items-center justify-center rounded-full text-secondary hover:bg-active hover:text-primary"
      >
        <X size={13} />
      </button>
    </div>
  )
}
