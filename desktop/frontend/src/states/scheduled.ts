import { observable } from '@legendapp/state'
import { useValue } from '@legendapp/state/react'
import { useEffect } from 'react'
import type { ScheduledContent as CoreScheduledContent, ScheduledItem } from '../generated/protocol'
import { invoke } from '../lib/bridge'
import { onMeronServer } from '../lib/gateway'
import { t } from '../lib/i18n'
import { isNarrowWindow } from '../lib/useNarrowWindow'
import type { SystemCheck } from '../types'
import { showToast, ui$ } from './ui'

export type ScheduledMessage = {
  id: string
  send_at: number
  retry_at: number
  status:
    | 'queued'
    | 'sending'
    | 'failed'
    | 'uncertain'
    | 'partial'
    | 'cancelling'
    | 'cancelled'
    | 'orphaned'
    /** Sent, at `send_at`, but its copy did not reach Sent. */
    | 'unsaved'
  detail: string
  subject: string
  to: string
  account: string
}

/** Whether mail can be kept to send later: a Meron server says so, one that
 * works in the background for its users. */
export function canSendLater(): boolean {
  return !onMeronServer() || ui$.system.get()?.send_later === true
}

/** Learns what [canSendLater] says in a window that doesn't boot(). One that
 * can't tell offers no send later. */
export async function loadSendLater() {
  if (!onMeronServer() || ui$.system.peek()) return
  await invoke<SystemCheck>('system.check')
    .then((system) => ui$.system.set(system))
    .catch(console.error)
}

/** Whether a message is stuck until the user acts on it. */
export function needsAttention({ status, retry_at }: ScheduledMessage): boolean {
  return (
    (status === 'queued' && retry_at > 0) ||
    status === 'failed' ||
    status === 'uncertain' ||
    status === 'partial' ||
    status === 'cancelled' ||
    status === 'orphaned' ||
    status === 'unsaved'
  )
}

/** What the rail and header need: whether anything is scheduled, and whether any of it is stuck. */
export const scheduledSummary$ = observable({ count: 0, attention: false })

export function setScheduledItems(items: ScheduledMessage[]) {
  scheduledSummary$.set({ count: items.length, attention: items.some(needsAttention) })
}

let request = 0

export async function refreshScheduled() {
  const current = ++request
  try {
    const { items } = await invoke<{ items: ScheduledMessage[] }>('scheduled.list')
    if (current === request) setScheduledItems(items)
  } catch {
    // Startup and engine errors are handled by the app.
  }
}

let watchers = 0
let unwatch: (() => void) | undefined

function watch() {
  const refresh = () => void refreshScheduled()
  const eventsOn = (window as any).runtime?.EventsOn
  const offs = ['scheduled.changed', 'ready', 'sync.applied', 'configuration.changed'].map((name) =>
    eventsOn?.(name, refresh),
  )
  // Gone from the list once sent, so say it went: Sent then has the copy, dated when it went out.
  const offSent = eventsOn?.('scheduled.sent', (detail: { to?: string }) =>
    showToast(
      t('scheduled.sent', {
        defaultValue: 'Scheduled message sent to {to}',
        to: detail?.to?.trim() || '…',
      }),
    ),
  )
  window.addEventListener('focus', refresh)
  refresh()
  return () => {
    offs.forEach((off) => off?.())
    offSent?.()
    window.removeEventListener('focus', refresh)
  }
}

/** The scheduled-mail summary, kept fresh while any component shows it. */
export function useScheduledSummary() {
  useEffect(() => {
    if (watchers++ === 0) unwatch = watch()
    return () => {
      if (--watchers === 0) {
        unwatch?.()
        unwatch = undefined
      }
    }
  }, [])
  return useValue(scheduledSummary$)
}

/** A stored message as the reader shows it: see `scheduled::readable` in the core. */
export type ScheduledContent = {
  from: string
  to: string
  cc: string
  bcc: string
  subject: string
  body: string
  /** Iframe-ready, or null for a plain-text message. */
  html: string | null
  attachments: { filename: string; mime: string; size: number }[]
}

/** Compile-time checks that the core's answers, as generated, still fit the
 * types read here: a field changed in the core fails the typecheck. The core
 * sends `status` as a string, so only the rest of an item is checked. */
type Fits<T extends true> = T
export type CoreScheduledItemFits = Fits<
  Omit<ScheduledItem, 'status'> extends Omit<ScheduledMessage, 'status'> ? true : false
>
export type CoreScheduledContentFits = Fits<CoreScheduledContent extends ScheduledContent ? true : false>

/** The Scheduled view: the full list while it is open, and the message picked from it. */
export const scheduledView$ = observable({
  items: null as ScheduledMessage[] | null,
  loadError: '',
  selected: '',
})

/** Show Scheduled in the main pane, as the rail's calendar item does the calendar. */
export function openScheduled() {
  if (isNarrowWindow()) ui$.contactsOpen.set(false)
  ui$.calendarOpen.set(false)
  ui$.chatsOpen.set(false)
  ui$.scheduledOpen.set(true)
}

/** Keep the list fresh while the view shows it: sends, retries and failures happen on their own. */
export async function pollScheduled(closed: () => boolean) {
  try {
    const { items } = await invoke<{ items: ScheduledMessage[] }>('scheduled.list')
    if (closed()) return
    scheduledView$.assign({ items, loadError: '' })
    setScheduledItems(items)
    // A message that went out or back to Drafts leaves the reader with it.
    const selected = scheduledView$.selected.peek()
    if (selected && !items.some((item) => item.id === selected)) scheduledView$.selected.set('')
  } catch (error) {
    if (!closed()) scheduledView$.loadError.set(String(error))
  }
}
