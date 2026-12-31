import { useEffect, useState } from 'react'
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

// The Reply-To, Cc and Bcc the account's new mail starts with. Keeps what is
// typed locally and saves the finished addresses on every change.
export function AccountComposeDefaultsCard({ account }: { account: Account }) {
  const { t } = useTranslation()
  const [values, setValues] = useState(account.compose_defaults ?? NONE)
  const [focused, setFocused] = useState<keyof ComposeDefaults | null>(null)

  // Seed when switching accounts only, so an address half typed isn't wiped by
  // the saved list coming back.
  useEffect(() => {
    setValues(account.compose_defaults ?? NONE)
  }, [account.id])

  const change = (field: keyof ComposeDefaults, value: string) => {
    const next = { ...values, [field]: value }
    setValues(next)
    const saved = { reply_to: finished(next.reply_to), cc: finished(next.cc), bcc: finished(next.bcc) }
    const before = account.compose_defaults ?? NONE
    if (saved.reply_to === before.reply_to && saved.cc === before.cc && saved.bcc === before.bcc) return
    void setAccountComposeDefaults(account.id, saved.reply_to || saved.cc || saved.bcc ? saved : null).then((ok) => {
      if (ok) return
      // Show what new mail still gets, unless something was typed since.
      const kept = accounts$.peek().find((acc) => acc.id === account.id)?.compose_defaults ?? NONE
      setValues((current) => (current === next ? kept : current))
    })
  }

  const row = (field: keyof ComposeDefaults, title: string, hint: string) => {
    const { entries, tail } = settledRecipients(values[field])
    const unfinished = focused !== field && (!!tail.trim() || !entries.every(isCompleteRecipient))
    return (
      <SettingRow
        title={title}
        hint={hint}
        control={
          <div
            className="w-64"
            title={unfinished ? t('composer.invalidRecipient.title') : undefined}
            onFocus={() => setFocused(field)}
            onBlur={() => setFocused(null)}
          >
            <RecipientInput
              value={values[field]}
              onChange={(value) => change(field, value)}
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
