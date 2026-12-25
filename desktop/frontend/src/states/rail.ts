import type { ChatAccount } from '../generated/protocol'
import type { Account } from '../types'
import { accounts$, reorderAccountIds } from './accounts'
import { chats$ } from './chats'
import { settings$ } from './settings'

/** An account in the rail: of mail or feeds, or of a chat service. */
export type RailAccount = { id: string; account?: Account; chat?: ChatAccount }

/** Every account in the rail's order. Mail accounts keep the order they have
 *  everywhere else; the saved one says where chat accounts come between them. */
function orderedAccounts(): RailAccount[] {
  const accounts = accounts$.get()
  const chats = chats$.accounts.get()
  const mailIds = new Set(accounts.map(({ id }) => id))
  const mail = accounts.map((account) => ({ id: account.id, account }))
  const chat = new Map(chats.map((one) => [one.id, { id: one.id, chat: one }]))
  const ordered = settings$.sideNavAccountOrder.get().flatMap((id): RailAccount[] => {
    const next = mailIds.has(id) ? mail.shift() : chat.get(id)
    chat.delete(id)
    return next ? [next] : []
  })
  return [...ordered, ...mail, ...chat.values()]
}

/** The accounts the rail shows, in order. */
export function railAccounts(): RailAccount[] {
  const hidden = new Set(settings$.hiddenSideNavAccounts.get())
  return orderedAccounts().filter(({ id }) => !hidden.has(id))
}

/** Whether a tile for all chats has a use: with several accounts, or where one
 *  has no tile of its own. */
export function railOffersAllChats(): boolean {
  const accounts = chats$.accounts.get()
  const hidden = settings$.hiddenSideNavAccounts.get()
  return accounts.length > 1 || accounts.some(({ id }) => hidden.includes(id))
}

/** Whether the rail has that tile, which the user can hide. */
export const railShowsAllChats = () => settings$.showAllChatsInSideNav.get() && railOffersAllChats()

/** Move a shown account to where another is. */
export function moveRailAccount(id: string, overId: string) {
  const visible = railAccounts().map((one) => one.id)
  const from = visible.indexOf(id)
  const to = visible.indexOf(overId)
  if (from < 0 || to < 0 || from === to) return
  visible.splice(to, 0, ...visible.splice(from, 1))

  // Among the mail accounts, hidden ones stay in place.
  const accounts = accounts$.peek().map((account) => account.id)
  const isMail = new Set(accounts)
  const moved = visible.filter((one) => isMail.has(one))
  const shown = new Set(moved)
  const mail = accounts.map((one) => (shown.has(one) ? moved.shift()! : one))
  if (chats$.accounts.peek().length) {
    // Each hidden one goes right before the next that is shown.
    const left = [...mail]
    const order = visible.flatMap((one) => (isMail.has(one) ? left.splice(0, left.indexOf(one) + 1) : [one]))
    order.push(...left)
    const placed = new Set(order)
    const before = orderedAccounts().map((one) => one.id)
    before.forEach((one, index) => {
      if (placed.has(one)) return
      const next = before.slice(index).find((other) => placed.has(other))
      order.splice(next ? order.indexOf(next) : order.length, 0, one)
    })
    settings$.sideNavAccountOrder.set(order)
  }
  if (mail.some((one, index) => one !== accounts[index])) void reorderAccountIds(mail)
}

/** What the rail's number shortcuts open, from the top down. */
export type RailItem = { kind: 'unified' | 'chats' | 'view' | 'board' | 'account' | 'chat'; id: string }

export function railItems(): RailItem[] {
  return [
    ...(settings$.showUnifiedInboxInSideNav.get() ? [{ kind: 'unified' as const, id: '' }] : []),
    ...(railShowsAllChats() ? [{ kind: 'chats' as const, id: '' }] : []),
    ...settings$.customViews.get().map(({ id }) => ({ kind: 'view' as const, id })),
    ...settings$.kanbanBoards.get().map(({ id }) => ({ kind: 'board' as const, id })),
    ...railAccounts().map(({ id, chat }) => ({ kind: chat ? ('chat' as const) : ('account' as const), id })),
  ]
}

/** Where an item is among them, or -1. */
export const railSlot = (items: RailItem[], kind: RailItem['kind'], id = '') =>
  items.findIndex((item) => item.kind === kind && item.id === id)
