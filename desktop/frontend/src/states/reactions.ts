import { observable } from '@legendapp/state'

import { invoke } from '../lib/bridge'
import { errorMessage } from '../lib/errors'
import { t } from '../lib/i18n'
import { threadWindowSession } from '../lib/windowSession'
import type { Message, MessageReaction } from '../types'
import { offerCertificateTrust } from './certificateTrust'
import { showToast, showUndoToast, UNDO_TOAST_MS } from './ui'

/** The emoji offered, as every client should show them (Android has the same). */
export const REACTION_EMOJI = ['👍', '❤️', '😂', '🎉', '😮', '😢', '🙏', '👀']

const RECENT_KEY = 'meron.recentReactions'
/** Two rows of the picker. */
const RECENT_LIMIT = 18

function loadRecentReactions(): string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]')
    return Array.isArray(saved) ? saved.filter((emoji) => typeof emoji === 'string').slice(0, RECENT_LIMIT) : []
  } catch {
    return []
  }
}

/** The emoji last picked from the full set, latest first. */
export const recentReactions$ = observable<string[]>(loadRecentReactions())

export function rememberReaction(emoji: string) {
  // Read again, for what another window has picked since.
  const recent = [...new Set([emoji, ...loadRecentReactions(), ...recentReactions$.peek()])].slice(0, RECENT_LIMIT)
  recentReactions$.set(recent)
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(recent))
  } catch {
    // Kept for this session when storage is unavailable or full.
  }
}

/** Removes the list kept in this browser, for signing out. */
export function forgetRecentReactions() {
  try {
    localStorage.removeItem(RECENT_KEY)
  } catch {
    // No storage, so nothing kept.
  }
}

/** The user's reactions made here, by message id: shown at once, and until a
 * reload brings their Sent copy. */
const ownReactions$ = observable<Record<string, string[]>>({})

/** Reactions held back while they can be undone. */
const waiting = new Map<string, { timer: ReturnType<typeof setTimeout>; send: () => Promise<boolean> }>()
const sending = new Set<Promise<boolean>>()

/** Every reaction to show on a message. Reactive: safe to read from a component. */
export function shownReactions(message: Message): MessageReaction[] {
  const known = message.reactions ?? []
  const own = (ownReactions$[message.id].get() ?? []).filter(
    (emoji) => !known.some((reaction) => reaction.outgoing && reaction.emoji === emoji),
  )
  return [
    ...known,
    ...own.map((emoji) => ({
      emoji,
      from_name: '',
      from_addr: '',
      outgoing: true,
    })),
  ]
}

function setOwn(messageId: string, emoji: string, shown: boolean) {
  const others = (ownReactions$[messageId].peek() ?? []).filter((known) => known !== emoji)
  ownReactions$[messageId].set(shown ? [...others, emoji] : others)
}

/** Keep the app from quitting while a reaction is not out yet: it asks for
 * them with `app.quitting`, and goes once none is left (`holdForReactions`). */
function updateQuitHold(failed = false) {
  const held = waiting.size + sending.size > 0
  void invoke('app.holdQuit', { window: threadWindowSession, held, failed }).catch(() => {})
}

let listening = false
function sendBeforeLeaving() {
  if (listening) return
  listening = true
  ;(window as any).runtime?.EventsOn?.('app.quitting', () => void settleReactions())
}

/** Mail a reaction now, keeping track of it until it is out. */
function send(message: Message, emoji: string): Promise<boolean> {
  const request = sendReaction(message, emoji)
  sending.add(request)
  updateQuitHold()
  return request.then((sent) => {
    sending.delete(request)
    updateQuitHold(!sent)
    return sent
  })
}

/** React to a message. The reaction is an email, which can't be taken back
 * once sent, so it goes out only when its Undo has passed. */
export function reactToMessage(message: Message, emoji: string) {
  if (shownReactions(message).some((reaction) => reaction.outgoing && reaction.emoji === emoji)) return
  sendBeforeLeaving()
  const key = `${message.id} ${emoji}`
  const release = () => {
    clearTimeout(waiting.get(key)?.timer)
    waiting.delete(key)
  }
  const sendNow = () => {
    release()
    return send(message, emoji)
  }
  setOwn(message.id, emoji, true)
  // The core notes the message, so that archiving it now does not stop the
  // reaction. Whatever is wrong with it, sending it says so.
  void invoke('mail.react', { message: message.id, emoji, prepare: true }).catch(() => {})
  waiting.set(key, { timer: setTimeout(() => void sendNow(), UNDO_TOAST_MS), send: sendNow })
  updateQuitHold()
  showUndoToast(t('chat.reacting', { emoji }), () => {
    if (!waiting.has(key)) return
    release()
    updateQuitHold()
    setOwn(message.id, emoji, false)
  })
}

/** False when it did not go out. */
async function sendReaction(message: Message, emoji: string): Promise<boolean> {
  setOwn(message.id, emoji, true)
  try {
    await invoke('mail.react', { message: message.id, emoji })
    return true
  } catch (error) {
    setOwn(message.id, emoji, false)
    const reason = errorMessage(error, t('chat.reactFailed'))
    if (await offerCertificateTrust(message.account_id, reason, async () => void (await send(message, emoji))))
      return false
    showToast(reason, 'error')
    return false
  }
}

/** Send the reactions still held back now, and wait for all to go out, before
 * what would send them goes away: a closing window, or signing out. False when
 * one did not go out, and the user has yet to read why. */
export async function settleReactions(): Promise<boolean> {
  for (const { send } of [...waiting.values()]) void send()
  const sent = await Promise.all(sending)
  return !sent.includes(false)
}
