import type { Account, ComposeDraft } from '../types'
import { bareAddr } from './address'
import { joinRecipients, settledRecipients } from './recipientInput'

// The Reply-To, Cc and Bcc an account's new mail starts with
// (`account.compose_defaults`), and taking them back out of a draft that moves
// to another account.

type Addressing = Pick<ComposeDraft, 'to' | 'cc' | 'bcc' | 'replyTo'>

/** What a draft got from its account's defaults, as opposed to what it was
 * seeded with or the user typed. A null `replyTo` is the user's own choice,
 * a cleared one included. */
export type AddedDefaults = { replyTo: string | null; cc: string[]; bcc: string[] }

function join(entries: string[], tail: string): string {
  return tail ? joinRecipients(entries, tail) : joinRecipients(entries.slice(0, -1), entries.at(-1) ?? '')
}

function addressesIn(list: string): string[] {
  const { entries, tail } = settledRecipients(list)
  return [...entries, tail].map(bareAddr).filter(Boolean)
}

/** `list` with `entries` after its own, before anything still being typed. */
function withEntries(list: string, entries: string[]): string {
  if (entries.length === 0) return list
  const own = settledRecipients(list)
  return join([...own.entries, ...entries], own.tail)
}

function withoutEntries(list: string, entries: string[]): string {
  const removed = new Set(entries.map(bareAddr))
  const { entries: own, tail } = settledRecipients(list)
  const kept = own.filter((entry) => !removed.has(bareAddr(entry)))
  return kept.length === own.length ? list : join(kept, tail)
}

/** Whether the draft's Reply-To is still the one its account's defaults gave it. */
export function hasDefaultReplyTo({
  replyTo,
  addedDefaults,
}: Pick<ComposeDraft, 'replyTo' | 'addedDefaults'>): boolean {
  const added = addedDefaults?.replyTo
  if (added == null) return false
  // The field may have tidied its separators.
  const written = (list: string) => {
    const { entries, tail } = settledRecipients(list)
    return join(entries, tail.trim())
  }
  return written(replyTo) === written(added)
}

/** A message's addresses with the account's defaults added: nobody it already
 * goes to is added again, and a Reply-To of its own is kept. */
export function withComposeDefaults(
  account: Account | null | undefined,
  { to, cc, bcc, replyTo }: Addressing,
): Omit<Addressing, 'to'> & { added: AddedDefaults } {
  const defaults = account?.compose_defaults
  const reached = new Set([to, cc, bcc].flatMap(addressesIn))
  const missing = (list: string | undefined) =>
    settledRecipients(list ?? '').entries.filter((entry) => {
      const addr = bareAddr(entry)
      if (reached.has(addr)) return false
      reached.add(addr)
      return true
    })
  const added = {
    replyTo: replyTo.trim() ? null : (defaults?.reply_to ?? ''),
    cc: missing(defaults?.cc),
    bcc: missing(defaults?.bcc),
  }
  return {
    cc: withEntries(cc, added.cc),
    bcc: withEntries(bcc, added.bcc),
    replyTo: added.replyTo || replyTo,
    added,
  }
}

/** A draft's Cc and Bcc without what its account's defaults put there. */
export function withoutAddedDefaults(draft: Pick<ComposeDraft, 'cc' | 'bcc' | 'addedDefaults'>): {
  cc: string
  bcc: string
} {
  return {
    cc: withoutEntries(draft.cc, draft.addedDefaults?.cc ?? []),
    bcc: withoutEntries(draft.bcc, draft.addedDefaults?.bcc ?? []),
  }
}

/**
 * Move a draft to another From account, trading the defaults it got from the
 * old one for the new one's. What the user typed, a Reply-To they changed or
 * cleared included, stays. A draft this app didn't start (a reopened one) has
 * no record of its defaults and is left as it is.
 */
export function withDefaultsForAccount(
  draft: ComposeDraft,
  partial: Partial<ComposeDraft>,
  accounts: Account[],
): Partial<ComposeDraft> {
  const before = draft.addedDefaults
  if (!partial.accountId || partial.accountId === draft.accountId || !before) return partial
  const updated = { ...draft, ...partial }
  const untouched = hasDefaultReplyTo({ replyTo: updated.replyTo, addedDefaults: before })
  const { added, ...next } = withComposeDefaults(
    accounts.find((account) => account.id === partial.accountId),
    { to: updated.to, ...withoutAddedDefaults(updated), replyTo: untouched ? '' : updated.replyTo },
  )
  if (!untouched) {
    next.replyTo = updated.replyTo
    added.replyTo = null
  }
  return {
    ...partial,
    ...next,
    addedDefaults: added,
    showCcBcc: updated.showCcBcc || added.cc.length > 0 || added.bcc.length > 0,
  }
}
