import { useValue } from '@legendapp/state/react'
import { useRef, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { accounts$, isSendableAccount, accountIdentities, sendsThrough } from '../../states/accounts'
import { settings$ } from '../../states/settings'
import type { Account, Alias, ComposeDraft } from '../../types'
import { joinRecipients, settledRecipients, splitRecipients } from '../../lib/recipientInput'
import { RecipientInput, type RecipientDrag } from './RecipientInput'

type RecipientField = 'to' | 'cc' | 'bcc'

/** The three fields after a chip moved from one to another (or within one)
 * to land before chip `at` of `field`; null when the chip is no longer where
 * the drag found it. The `focused` field's token is being typed, so it stays
 * text even when it reads as a whole address, as that field shows it. */
export function moveRecipient(
  fields: Record<RecipientField, string>,
  from: { field: RecipientField; index: number; entry: string },
  field: RecipientField,
  at: number,
  focused: RecipientField | null = null,
): Partial<Record<RecipientField, string>> | null {
  const chips = (name: RecipientField) =>
    name === focused ? splitRecipients(fields[name]) : settledRecipients(fields[name])
  const lists = { to: chips('to'), cc: chips('cc'), bcc: chips('bcc') }
  const source = lists[from.field]
  if (source.entries[from.index] !== from.entry) return null
  if (from.field === field && (at === from.index || at === from.index + 1)) return null
  source.entries.splice(from.index, 1)
  const target = lists[field]
  // Within one field, the chips after the moved one have moved up by one.
  const index = from.field === field && at > from.index ? at - 1 : at
  target.entries.splice(Math.min(index, target.entries.length), 0, from.entry)
  const changed: Partial<Record<RecipientField, string>> = {
    [from.field]: joinRecipients(source.entries, source.tail),
  }
  changed[field] = joinRecipients(target.entries, target.tail)
  return changed
}

const fieldClass = 'flex-1 bg-transparent text-[0.8125rem] text-primary placeholder-secondary outline-none'

// The rows share one label column, as wide as the widest label: a translated
// label longer than the English ones would otherwise break mid-word. Past 40%
// of the row, as in a narrow window at a large text size, its labels wrap
// between words instead, leaving the inputs room.
const rowClass = 'col-span-full grid grid-cols-subgrid'
const labelClass = 'min-w-12 text-[0.6875rem] font-bold text-secondary'
// A recipient row's chips can wrap onto more lines: its label and button
// stay level with the first, a chip's height.
const recipientRowClass = `${rowClass} items-start border-b border-border/60 py-1.5`
const recipientLabelClass = `${labelClass} leading-5.5`

// The From/To/Cc/Bcc/Subject header block of the composer.
export function ComposerHeaderFields({
  draft,
  update,
  focusTo,
  onFocusBody,
}: {
  draft: ComposeDraft
  update: (partial: Partial<ComposeDraft>) => void
  focusTo: boolean
  onFocusBody: () => boolean
}) {
  const { t } = useTranslation()
  const toRef = useRef<HTMLInputElement>(null)
  const ccRef = useRef<HTMLInputElement>(null)
  const bccRef = useRef<HTMLInputElement>(null)
  const ccBccRef = useRef<HTMLDivElement>(null)
  const subjectRef = useRef<HTMLInputElement>(null)
  // The latest draft, for a drag that ends after renders have moved on.
  const draftRef = useRef(draft)
  draftRef.current = draft
  // Cc and Bcc opened for a chip being dragged, to fold away again if it
  // landed elsewhere.
  const revealedForDrag = useRef(false)
  // Unique across windows too: each composer window is its own webview.
  // (randomUUID needs a secure context, which Linux's wails:// is not.)
  const [composerId] = useState(() => `composer-${Date.now()}-${Math.random().toString(36).slice(2)}`)
  const recipientDrag = (field: RecipientField) => ({
    source: composerId,
    field,
    onMove: (from: RecipientDrag, at: number) => {
      const current = draftRef.current
      const active = toRef.current?.ownerDocument.activeElement
      const focused =
        active === toRef.current ? 'to' : active === ccRef.current ? 'cc' : active === bccRef.current ? 'bcc' : null
      const changed = moveRecipient(
        { to: current.to, cc: current.cc, bcc: current.bcc },
        { field: from.field as RecipientField, index: from.index, entry: from.entry },
        field,
        at,
        focused,
      )
      if (changed) update(changed)
    },
    onStart: () => {
      if (draftRef.current.showCcBcc) return
      revealedForDrag.current = true
      // After the drag has begun: changing the page as it starts can cancel it.
      setTimeout(() => update({ showCcBcc: true }))
    },
    onEnd: () => {
      if (!revealedForDrag.current) return
      revealedForDrag.current = false
      setTimeout(() => {
        const current = draftRef.current
        if (!current.cc.trim() && !current.bcc.trim()) update({ showCcBcc: false })
      })
    },
  })
  const accounts = useValue(accounts$)
  // Reply-To shows for a message that has one, or whose account sets one, and
  // stays once shown, so clearing it doesn't take the field away.
  const hasReplyTo =
    !!draft.replyTo.trim() || !!accounts.find((acc) => acc.id === draft.accountId)?.compose_defaults?.reply_to
  const [replyToShown, setReplyToShown] = useState(hasReplyTo)
  if (hasReplyTo && !replyToShown) setReplyToShown(true)
  const spellCheck = useValue(settings$.spellCheck)
  const sendable = accounts.filter(isSendableAccount)
  // Each account contributes its primary plus any aliases as pickable From
  // identities; show the selector whenever more than one exists.
  const identityCount = sendable.reduce((n, acc) => n + accountIdentities(acc).length, 0)
  const fromAccount = sendable.find((acc) => acc.id === draft.accountId)
  // An alias sent through another account's server, or its own, says so: the
  // same address can then be offered twice, once under each account.
  const identityLabel = (acc: Account, identity: Alias) => {
    const address = identity.name ? `${identity.name} <${identity.email}>` : identity.email
    const via = sendsThrough(acc, identity.email, accounts)
    return via ? `${address} · ${t('composer.fields.sendsVia', { account: via })}` : address
  }

  return (
    <div className="grid shrink-0 grid-cols-[fit-content(40%)_minmax(0,1fr)] gap-x-2 border-b border-border/60 bg-chat px-4 py-2 select-none">
      {identityCount > 1 && (
        <div className={`${rowClass} items-center border-b border-border/60 py-1.5`}>
          <span className={labelClass}>{t('composer.fields.from')}</span>
          <select
            value={`${draft.accountId}|${draft.fromEmail || fromAccount?.email || ''}`}
            onChange={(e) => {
              const sep = e.target.value.indexOf('|')
              const accId = e.target.value.slice(0, sep)
              const email = e.target.value.slice(sep + 1)
              update({ accountId: accId, fromEmail: email })
            }}
            className="min-w-0 bg-transparent text-[0.8125rem] text-primary outline-none cursor-pointer"
          >
            {sendable.flatMap((acc) =>
              accountIdentities(acc).map((identity) => (
                <option key={`${acc.id}|${identity.email}`} value={`${acc.id}|${identity.email}`} className="bg-chats">
                  {identityLabel(acc, identity)}
                </option>
              )),
            )}
          </select>
        </div>
      )}

      <div className={recipientRowClass}>
        <span className={recipientLabelClass}>{t('composer.fields.to')}</span>
        <div className="flex min-w-0 items-start gap-2">
          <RecipientInput
            inputRef={toRef}
            autoFocus={focusTo}
            onTab={() => (draft.showCcBcc ? ccRef.current : subjectRef.current)?.focus()}
            value={draft.to}
            onChange={(to) => update({ to })}
            accountId={draft.accountId}
            placeholder={t('composer.placeholders.recipient')}
            chips
            drag={recipientDrag('to')}
          />
          <button
            onClick={() => {
              // Hidden while typing in one of them, the focus goes up to To rather
              // than out with the field, where keys would run the app's shortcuts.
              const active = ccBccRef.current?.ownerDocument.activeElement
              if (draft.showCcBcc && active && ccBccRef.current?.contains(active)) toRef.current?.focus()
              update({ showCcBcc: !draft.showCcBcc })
            }}
            className="max-w-[50%] text-right text-[0.6875rem] leading-5.5 font-semibold text-accent hover:underline cursor-pointer"
          >
            {draft.showCcBcc ? t('composer.actions.hideCcBcc') : t('composer.actions.ccBcc')}
          </button>
        </div>
      </div>

      {draft.showCcBcc && (
        <div ref={ccBccRef} className={rowClass}>
          <div className={recipientRowClass}>
            <span className={recipientLabelClass}>{t('composer.fields.cc')}</span>
            <RecipientInput
              inputRef={ccRef}
              value={draft.cc}
              onChange={(cc) => update({ cc })}
              accountId={draft.accountId}
              chips
              drag={recipientDrag('cc')}
              placeholder={t('composer.placeholders.commaSeparated')}
            />
          </div>
          <div className={recipientRowClass}>
            <span className={recipientLabelClass}>{t('composer.fields.bcc')}</span>
            <RecipientInput
              inputRef={bccRef}
              value={draft.bcc}
              onChange={(bcc) => update({ bcc })}
              accountId={draft.accountId}
              chips
              drag={recipientDrag('bcc')}
              placeholder={t('composer.placeholders.commaSeparated')}
            />
          </div>
        </div>
      )}

      {replyToShown && (
        <div className={recipientRowClass}>
          <span className={recipientLabelClass}>{t('chat.replyTo')}</span>
          <RecipientInput
            value={draft.replyTo}
            onChange={(replyTo) => update({ replyTo })}
            accountId={draft.accountId}
            chips
            placeholder={t('composer.placeholders.recipient')}
          />
        </div>
      )}

      <div className={`${rowClass} items-center py-1.5`}>
        <span className={labelClass}>{t('composer.fields.subject')}</span>
        <input
          ref={subjectRef}
          value={draft.subject}
          onChange={(e) => update({ subject: e.target.value })}
          onKeyDown={(e) => {
            if (e.key === 'Tab' && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
              if (onFocusBody()) e.preventDefault()
            }
          }}
          placeholder={t('composer.fields.subject')}
          spellCheck={spellCheck}
          className={fieldClass}
        />
      </div>
    </div>
  )
}
