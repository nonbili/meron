import type { SendResult } from '../generated/protocol'
import { t } from '../lib/i18n'
import { showToast } from './ui'

/**
 * Who a send missed. Encrypted mail goes out as one copy per Bcc, so after
 * the others went out the server can refuse one (`undelivered`), or lose the
 * connection before confirming one it may have taken (`unconfirmed`: sending
 * that again could deliver it twice). The core reports these instead of
 * failing a send a retry would duplicate.
 */
export type Delivery = { undelivered: string[]; unconfirmed: string[] }

const addresses = (list: unknown): string[] =>
  Array.isArray(list) ? list.filter((addr): addr is string => typeof addr === 'string') : []

export function deliveryOf(result: unknown): Delivery {
  // A scheduled send answers otherwise, and has missed no one yet.
  const r = result as Partial<SendResult> | null | undefined
  return { undelivered: addresses(r?.undelivered), unconfirmed: addresses(r?.unconfirmed) }
}

/** Says who didn't get the mail, and who may have it. False when everyone did. */
export function warnUndelivered({ undelivered, unconfirmed }: Delivery): boolean {
  const parts = [
    undelivered.length ? t('compose.toast.notDeliveredTo', { addresses: undelivered.join(', ') }) : '',
    unconfirmed.length ? t('compose.toast.deliveryUnconfirmedTo', { addresses: unconfirmed.join(', ') }) : '',
  ].filter(Boolean)
  if (parts.length === 0) return false
  showToast(parts.join('. '), 'error')
  return true
}
