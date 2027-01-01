import { useEffect, useState } from 'react'
import { useValue } from '@legendapp/state/react'
import type { Attendee, Guest, GuestSender } from '../../generated/protocol'
import { formatContact } from '../../lib/contacts'
import { useTranslation } from '../../lib/i18n'
import { joinRecipients, parseRecipient, splitRecipients } from '../../lib/recipientInput'
import { accounts$, isSendableAccount } from '../../states/accounts'
import { loadGuestSender } from '../../states/calendar'
import { RecipientInput } from '../composer/RecipientInput'
import { SelectInput } from '../field/Field'

/** Who an event invites, as the editor's two fields hold them. */
export type GuestText = { required: string; optional: string }

export const NO_GUESTS: GuestText = { required: '', optional: '' }

export function guestText(attendees: Attendee[], organizer: string): GuestText {
  const text = (optional: boolean) =>
    joinRecipients(
      attendees
        .filter((attendee) => !!attendee.optional === optional)
        .filter((attendee) => attendee.addr.toLowerCase() !== organizer.toLowerCase())
        .map((attendee) => formatContact(attendee)),
    )
  return { required: text(false), optional: text(true) }
}

/** The guests the fields name; someone in both is needed. */
export function guestsOf(text: GuestText): Guest[] {
  const seen = new Set<string>()
  const read = (field: string, optional: boolean) => {
    const { entries, tail } = splitRecipients(field)
    return [...entries, tail.trim()].filter(Boolean).flatMap((entry): Guest[] => {
      const { name, addr } = parseRecipient(entry)
      const key = addr.toLowerCase()
      if (seen.has(key)) return []
      seen.add(key)
      return [{ name, addr, optional }]
    })
  }
  return [...read(text.required, false), ...read(text.optional, true)]
}

/** Whether both name the same people, each as needed or not. */
export function sameGuests(left: GuestText, right: GuestText): boolean {
  const key = (text: GuestText) =>
    guestsOf(text)
      .map((guest) => `${guest.addr?.toLowerCase()} ${guest.optional}`)
      .sort()
      .join('\n')
  return key(left) === key(right)
}

// Who an event invites, needed or optional, and who will mail them: the
// calendar's server, or a mail account here. Mirrors mobile's GuestRows.
export function GuestFields({
  guests,
  eventId,
  calendar,
  sendFrom,
  sent,
  onChange,
  onSendFrom,
}: {
  guests: GuestText
  /** The event being edited; empty for a new one. */
  eventId: string
  calendar: string
  /** The mail account chosen to send from; empty for the usual one. */
  sendFrom: string
  /** Someone was invited already, from an account the event then keeps. */
  sent: boolean
  onChange: (guests: GuestText) => void
  onSendFrom: (account: string) => void
}) {
  const { t } = useTranslation()
  const accounts = useValue(accounts$).filter(isSendableAccount)
  const [sender, setSender] = useState<GuestSender | null | undefined>(undefined)
  const invites = guestsOf(guests).length > 0
  useEffect(() => {
    if (!invites) return
    let stale = false
    void loadGuestSender(eventId, calendar, sendFrom).then((found) => {
      if (stale) return
      setSender(found)
      // The usual account has to sign in again: one that can send stands in.
      const usable = accounts.some((account) => account.id === found?.account)
      if (found && !found.server && !sent && !sendFrom && !usable && accounts[0]) onSendFrom(accounts[0].id)
    })
    return () => {
      stale = true
    }
  }, [invites, eventId, calendar, sendFrom])

  const field = (key: keyof GuestText, label: string) => (
    <div className="rounded-lg border border-border bg-chats px-2.5 py-1 transition-colors focus-within:border-accent">
      <RecipientInput
        chips
        value={guests[key]}
        onChange={(value) => onChange({ ...guests, [key]: value })}
        accountId={sender?.account || accounts[0]?.id || ''}
        label={label}
        placeholder={label}
      />
    </div>
  )
  return (
    <div className="flex flex-col gap-2">
      {field('required', t('calendar.participants'))}
      {(invites || guests.optional) && field('optional', t('calendar.optionalParticipants'))}
      {invites && sender === null && (
        <p role="alert" className="text-xs text-red-600 dark:text-red-400">
          {t('calendar.guests.unavailable')}
        </p>
      )}
      {invites && sender?.server && (
        <p className="text-xs text-secondary">{t('calendar.guests.sentByServer', { address: sender.from })}</p>
      )}
      {invites && sender && !sender.server && (
        <div className="flex min-w-0 items-center gap-2 text-xs text-secondary">
          <span className="shrink-0">{t('calendar.guests.sendFrom')}</span>
          {accounts.length > 1 && !sent ? (
            <SelectInput
              wrapperClassName="min-w-0 flex-1"
              aria-label={t('calendar.guests.sendFrom')}
              value={sender.account}
              onChange={(event) => onSendFrom(event.target.value)}
            >
              {accounts.map((account) => (
                <option key={account.id} value={account.id}>
                  {account.email}
                </option>
              ))}
            </SelectInput>
          ) : (
            <span className="min-w-0 truncate">{sender.from}</span>
          )}
        </div>
      )}
    </div>
  )
}
