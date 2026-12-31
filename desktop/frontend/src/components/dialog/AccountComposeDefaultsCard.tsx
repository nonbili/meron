import { useEffect, useRef, useState } from 'react'
import { useTranslation } from '../../lib/i18n'
import { isCompleteRecipient, joinRecipients, settledRecipients } from '../../lib/recipientInput'
import { accounts$, setAccountComposeDefaults } from '../../states/accounts'
import type { Account, ComposeDefaults } from '../../types'
import { RecipientInput } from '../composer/RecipientInput'
import { SettingRow, SettingsGroup } from './AccountSettingsRows'

const NONE: ComposeDefaults = { reply_to: '', cc: '', bcc: '' }

/** The whole addresses in a field: one still being typed, or that is no address, isn't saved. */
function finished(value: string): string {
  const entries = settledRecipients(value).entries.filter(isCompleteRecipient)
  return joinRecipients(entries.slice(0, -1), entries.at(-1) ?? '')
}

function isFinished(value: string): boolean {
  const { entries, tail } = settledRecipients(value)
  return !tail.trim() && entries.every(isCompleteRecipient)
}

// The Reply-To, Cc and Bcc the account's new mail starts with. Saved once the
// user leaves a field or the card goes, never while typing: `ada@example.co` is
// a whole address on the way to `ada@example.com`. Mount with the account as key.
export function AccountComposeDefaultsCard({ account }: { account: Account }) {
  const { t } = useTranslation()
  // The fields typed in; the others show the account's, wherever it changes.
  const [edits, setEdits] = useState<Partial<ComposeDefaults>>({})
  const unsaved = useRef(new Set<keyof ComposeDefaults>())
  const [focused, setFocused] = useState<keyof ComposeDefaults | null>(null)
  const values = { ...(account.compose_defaults ?? NONE), ...edits }

  const save = () => {
    const fields = [...unsaved.current]
    unsaved.current.clear()
    const current = accounts$.peek().find((acc) => acc.id === account.id)
    if (!current || fields.length === 0) return
    const before = current.compose_defaults ?? NONE
    const saved = { ...before }
    for (const field of fields) saved[field] = finished(values[field])
    // What is whole shows as the account has it from here on, a failed save
    // included; anything unfinished stays to be corrected.
    setEdits((now) => {
      const kept = { ...now }
      for (const field of fields) if (now[field] === values[field] && isFinished(values[field])) delete kept[field]
      return kept
    })
    if (saved.reply_to === before.reply_to && saved.cc === before.cc && saved.bcc === before.bcc) return
    void setAccountComposeDefaults(account.id, saved.reply_to || saved.cc || saved.bcc ? saved : null)
  }

  // Closed with the keyboard, a field goes without a blur.
  const saveRef = useRef(save)
  saveRef.current = save
  useEffect(() => () => saveRef.current(), [])

  const row = (field: keyof ComposeDefaults, title: string, hint: string) => {
    const unfinished = focused !== field && !isFinished(values[field])
    return (
      <SettingRow
        title={title}
        hint={hint}
        control={
          <div
            className="w-64"
            title={unfinished ? t('composer.invalidRecipient.title') : undefined}
            onFocus={() => setFocused(field)}
            onBlur={(event) => {
              if (event.currentTarget.contains(event.relatedTarget)) return
              setFocused(null)
              save()
            }}
          >
            <RecipientInput
              value={values[field]}
              onChange={(value) => {
                unsaved.current.add(field)
                setEdits((now) => ({ ...now, [field]: value }))
              }}
              accountId={account.id}
              label={title}
              placeholder="name@example.com"
              className={`w-full rounded-lg border bg-chats px-2.5 py-1 text-xs font-medium text-primary placeholder-secondary outline-none transition-colors ${
                unfinished ? 'border-rose-400' : 'border-border focus:border-accent'
              }`}
            />
          </div>
        }
      />
    )
  }

  return (
    <SettingsGroup title={t('settings.account.composeDefaults')} overflowVisible>
      {row('reply_to', t('chat.replyTo'), t('settings.account.defaultReplyToHint'))}
      {row('cc', t('composer.fields.cc'), t('settings.account.defaultCopiesHint'))}
      {row('bcc', t('composer.fields.bcc'), t('settings.account.defaultCopiesHint'))}
    </SettingsGroup>
  )
}
