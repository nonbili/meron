import { observable } from '@legendapp/state'
import type { Chat, ChatDraft, ChatMention, ChatMessage } from '../generated/protocol'
import { invoke } from '../lib/bridge'

/** How long after the last change a draft is saved. */
export const SAVE_AFTER_MS = 500

/** Unsent text by `draftKey`, and the chats whose text is being sent: one can be
 *  left and opened again meanwhile. The core keeps it for the next start, except
 *  for attachments. */
export const drafts$ = observable({
  text: {} as Record<string, string>,
  /** Whom the names in each mean. */
  mentions: {} as Record<string, ChatMention[]>,
  /** The message each is a reply to. */
  replies: {} as Record<string, ChatMessage>,
  sending: {} as Record<string, boolean>,
})

/** Those that are newer here than what the core has. */
const known = new Set<string>()
const timers = new Map<string, ReturnType<typeof setTimeout>>()
/** One after the other, so that an older text never replaces a newer one. */
let saving = Promise.resolve()

/** What was written in a chat and not sent. Reactive: safe to read from a
 *  component. */
export function draftOf(chat: Chat): string {
  const key = `${chat.account_id}:${chat.id}`
  // Read either way, to hear of the first change.
  const here = drafts$.text[key].get() ?? ''
  return (known.has(key) ? here : chat.draft).trim()
}

/** Save a draft that was changed, in a moment. */
export function keepDraft(key: string) {
  known.add(key)
  clearTimeout(timers.get(key))
  timers.set(
    key,
    setTimeout(() => save(key), SAVE_AFTER_MS),
  )
}

function save(key: string) {
  clearTimeout(timers.get(key))
  if (!timers.delete(key)) return
  const [chat, ...thread] = key.split('#')
  const colon = chat.lastIndexOf(':')
  const params = {
    account_id: chat.slice(0, colon),
    chat_id: Number(chat.slice(colon + 1)),
    thread: thread.join('#'),
    text: drafts$.text[key].peek() ?? '',
    reply_to: drafts$.replies[key].peek()?.id ?? 0,
    mentions: drafts$.mentions[key].peek() ?? [],
  }
  // It is still here, and saved again with the next change.
  saving = saving
    .then(() => invoke('chat.saveDraft', params))
    .then(
      () => {},
      () => {},
    )
}

/** Save at once what is about to be: the window may not be back. */
export function saveDrafts() {
  for (const key of [...timers.keys()]) save(key)
}

/** Take up what the core kept, unless something was written here since. */
export function restoreDraft(key: string, draft: ChatDraft | null | undefined) {
  if (!draft || known.has(key)) return
  known.add(key)
  if (draft.text) drafts$.text[key].set(draft.text)
  if (draft.mentions.length) drafts$.mentions[key].set(draft.mentions)
  if (draft.reply_to) drafts$.replies[key].set(draft.reply_to)
}

/** Those of an account that was signed out of. */
export function forgetDrafts(accountId: string) {
  const own = (key: string) => key.startsWith(`${accountId}:`)
  for (const key of [...known].filter(own)) {
    known.delete(key)
    clearTimeout(timers.get(key))
    timers.delete(key)
  }
  for (const part of [drafts$.text, drafts$.mentions, drafts$.replies, drafts$.sending])
    for (const key of Object.keys(part.peek()).filter(own)) part[key].delete()
}
