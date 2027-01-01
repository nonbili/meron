import type { Account, Alias, Message } from '../types'
import { ui$ } from './ui'
import { accounts$, isSendableAccount, accountIdentities, defaultSenderFrom, sendsThrough } from './accounts'
import { mail$, getActiveThread } from './mail'
import { isDraftFolder, isInboxFolder } from './mailFolders'
import { bareAddr, splitAddressList } from '../lib/address'
import { withComposeDefaults } from '../lib/composeDefaults'
import { compose$ } from './composeState'
import { settings$ } from './settings'

// Reply addressing: which message to answer, from which identity, and to whom.

// The reply prefixes the core's `strip_reply_prefix` takes off, with an
// optional count (`Re[2]:`) and a full-width colon.
const REPLY_PREFIXES = /^\s*((re|fwd?|aw|sv|vs|rv|res|tr|antw|wg|答复|回复|转发)(\[\d+\]|\(\d+\))?\s*[:：]\s*)+/i

// An encrypted message's subject until it is decrypted (RFC 9788 protected
// headers: `[...]`, Thunderbird `...`), reply prefixes aside.
function isEncryptedPlaceholder(subject: string): boolean {
  const core = subject.replace(REPLY_PREFIXES, '').trim()
  return core === '[...]' || core === '...'
}

/**
 * A reply's subject: `Re: ` before `subject` unless it has one. When `subject`
 * is still an encrypted message's placeholder, the decrypted subject of the
 * message being answered (`target`, from `pickReplyTarget`) stands in, so an
 * encrypted reply never carries `Re: [...]` inside its encryption: that subject
 * groups as no subject at all and splits the thread for whoever reads it. Only
 * that message: scanning loaded messages once took another thread's subject.
 * With it undecrypted too, the reply has no subject rather than one made from
 * the placeholder.
 */
export function replySubject(subject: string, target?: Message): string {
  let base = subject
  if (isEncryptedPlaceholder(subject)) {
    if (!target || isEncryptedPlaceholder(target.subject)) return ''
    base = target.subject
  }
  return base.startsWith('Re:') ? base : `Re: ${base}`
}

/** The message the user chose to answer in this thread, as loaded now (its body
 * may have arrived since), or null. Reactive. */
export function chosenReplyTarget(threadId: string | undefined): Message | null {
  const chosen = compose$.quickReplyChosen.get()
  if (!chosen || chosen.threadId !== threadId) return null
  return mail$.messages.get().find((m) => m.id === chosen.message.id) ?? chosen.message
}

/** Whether the quick reply can answer `message` by name: one that was sent or
 * received, so not a draft or a reply still on its way out. */
export function canAnswerByName(message: Message): boolean {
  return !!message.message_id && !message.send_status && !isDraftFolder(message.folder_id, message.account_id)
}

/** The message the quick reply answers: the one the user chose, or else the
 * conversation's own ({@link conversationReplyTarget}). */
export function pickReplyTarget(activeT: Message): Message {
  return chosenReplyTarget(activeT.thread_id) ?? conversationReplyTarget(activeT)
}

/** Pick the source message to reply to: the most recent loaded message in the
 * active thread that wasn't sent by us — its headers are the ones we should
 * honor — preferring one that accepts replies, so a no-reply
 * notification or a bounce doesn't take the reply (the core decides which, see
 * `accepts_replies`). Falls back to the thread header when no loaded message
 * matches. */
export function conversationReplyTarget(activeT: Message, excludedId = ''): Message {
  const messages = mail$.messages.get()
  const accounts = accounts$.get()
  const inThread = messages.filter((m) => m.thread_id === activeT.thread_id && m.id !== excludedId)
  const received = inThread.filter((m) => !sentByUs(m, accounts))
  const replyable = received.filter((m) => m.reply?.accepts_replies !== false)
  return replyable[replyable.length - 1] ?? received[received.length - 1] ?? inThread[inThread.length - 1] ?? activeT
}

/** The message the conversation's action bar replies to and forwards: picked
 * as {@link conversationReplyTarget} picks, but only from loaded messages, whose
 * headers and body a reply or forward needs (the thread row has neither), and
 * never a draft, which would answer a message never sent. Null until one has
 * loaded. Reactive. */
export function actionBarTarget(): Message | null {
  const thread = getActiveThread()
  if (!thread) return null
  const accounts = accounts$.get()
  const inThread = mail$.messages.get().filter(
    (m) =>
      m.thread_id === thread.thread_id &&
      // By the message's own role first: a localized Drafts name can miss.
      m.folder_role !== 'drafts' &&
      !isDraftFolder(m.folder_id, m.account_id),
  )
  const received = inThread.filter((m) => !sentByUs(m, accounts))
  const replyable = received.filter((m) => m.reply?.accepts_replies !== false)
  return replyable[replyable.length - 1] ?? received[received.length - 1] ?? inThread[inThread.length - 1] ?? null
}

/** Whether a loaded message is one we sent, as opposed to one we received.
 * The core settles this from the message's own delivery headers whenever it has
 * the body cached. Until then `outgoing` — like the address fallback kept here
 * for rows shaped before that flag existed — falls back to matching From against
 * our identities, which also fires for a colleague's mail from a shared alias;
 * sitting in the inbox vetoes that match. Only an address of the message's own
 * account that no other account has (or its primary) counts, as in the core's reply rule: mail
 * another of the user's accounts sent is received mail here, and answered like
 * any other. An optimistic send (`send_status`) is ours whatever folder it
 * claims. */
function sentByUs(m: Message, accounts: Account[]): boolean {
  if (m.send_status) return true
  if (isInboxFolder(m.folder_id, m.account_id)) return false
  if (m.outgoing === true) return true
  const from = (m.from_addr || '').trim().toLowerCase()
  if (!from) return false
  const has = (acc: Account) => accountIdentities(acc).some((id) => id.email.trim().toLowerCase() === from)
  const own = accounts.find((acc) => acc.id === m.account_id)
  if (!own || !has(own)) return false
  // The account's primary stays its own even when another account can send as it.
  return own.email.trim().toLowerCase() === from || !accounts.some((acc) => acc.id !== m.account_id && has(acc))
}

/** The identity of the account a message was delivered to: the one (primary or
 * an alias) in its To/Cc, otherwise the sole one sharing a recipient's domain.
 * Undefined when there is no clear match. */
function receivingIdentity(target: Message, acc: Account): Alias | undefined {
  const recipients = new Set(
    [...splitAddressList(target.to), ...splitAddressList(target.cc)].map((e) => bareAddr(e).toLowerCase()),
  )
  const identities = accountIdentities(acc)
  const match = identities.find((id) => recipients.has(id.email.trim().toLowerCase()))
  if (match) return match
  const domain = (email: string) => {
    const at = email.lastIndexOf('@')
    return at > 0
      ? email
          .slice(at + 1)
          .trim()
          .toLowerCase()
      : ''
  }
  const domains = new Set([...recipients].map(domain).filter(Boolean))
  const matches = new Map(
    identities.filter((id) => domains.has(domain(id.email.trim()))).map((id) => [id.email.trim().toLowerCase(), id]),
  )
  return matches.size === 1 ? matches.values().next().value : undefined
}

/** An identity's address as a draft's From, where "" stands for the primary. */
function draftFrom(identity: Alias, acc: Account): string {
  return identity.email.toLowerCase() === acc.email.toLowerCase() ? '' : identity.email
}

/** The alias a message was delivered to. "" is the primary, also when there is
 * no clear match. */
export function detectAliasFrom(target: Message, acc: Account): string {
  const match = receivingIdentity(target, acc)
  return match ? draftFrom(match, acc) : ''
}

/** The send-as address for a reply: the identity the original was delivered to,
 * or the account's default From when there is no clear match. "" stands for the
 * primary. */
export function detectReplyFrom(target: Message, acc: Account): string {
  const match = receivingIdentity(target, acc)
  return match ? draftFrom(match, acc) : defaultSenderFrom(acc)
}

/** The send-as address for a copy of a message ("Edit as New"): the identity
 * the original was sent from, when it is one of this account's; otherwise the
 * account's default From. "" stands for the primary. */
export function detectSenderFrom(message: Message, acc: Account): string {
  const from = (message.from_addr || '').trim().toLowerCase()
  const match = accountIdentities(acc).find((id) => id.email.trim().toLowerCase() === from)
  return match ? draftFrom(match, acc) : defaultSenderFrom(acc)
}

/** Continue a thread with the identity used by its most recent outgoing
 * message. Returns null when the loaded thread has no message from one of this
 * account's configured identities; an empty string means the primary identity. */
function detectRecentThreadFrom(target: Message, acc: Account): string | null {
  const identities = accountIdentities(acc)
  const byEmail = new Map(identities.map((identity) => [identity.email.trim().toLowerCase(), identity.email]))
  const accounts = accounts$.get()
  const messages = mail$.messages.get()
  for (let i = messages.length - 1; i >= 0; i--) {
    const message = messages[i]
    if (
      message.thread_id !== target.thread_id ||
      message.account_id !== acc.id ||
      isDraftFolder(message.folder_id, message.account_id)
    )
      continue
    if (!sentByUs(message, accounts)) continue
    const email = byEmail.get((message.from_addr || '').trim().toLowerCase())
    if (!email) continue
    return email.toLowerCase() === acc.email.toLowerCase() ? '' : email
  }
  return null
}

/** The address the active thread's quick reply sends from: the identity the user
 * picked in the From indicator, the identity used by the newest outgoing
 * message, or the one detected from the inbound reply target. Like
 * {@link detectReplyFrom} this returns "" for the account primary, which every
 * send/draft path reads as "use the default". Peeks rather than gets: the send
 * and autosave paths are not reactive. */
export function resolveQuickReplyFrom(target: Message, acc: Account | null | undefined): string {
  const override = compose$.quickReplyFrom.peek()
  if (!acc) return ''
  if (override) return override.toLowerCase() === acc.email.toLowerCase() ? '' : override
  const recent = detectRecentThreadFrom(target, acc)
  if (recent !== null) return recent
  return detectReplyFrom(target, acc)
}

/** A From the quick reply offers, with where it goes out when not through the
 * account's own server: another account's name, or the alias's SMTP host. */
export type QuickReplyIdentity = Alias & { via?: string }

/** Backs the quick reply's From indicator: the identities the active thread's
 * account can send as, plus the one currently resolved. `identities` is empty
 * when there is nothing to choose between (no thread, an unsendable account, or
 * a single identity) — the indicator hides itself in that case rather than
 * stating the obvious. Reactive: safe to read from a component. */
export function quickReplyFromState(): { identities: QuickReplyIdentity[]; selected: QuickReplyIdentity | null } {
  const none = { identities: [] as QuickReplyIdentity[], selected: null }
  const thread = getActiveThread()
  if (!thread) return none
  const accounts = accounts$.get()
  const accountId = thread.account_id || ui$.selectedAccount.get()
  const acc = accounts.find((a) => a.id === accountId) ?? accounts[0] ?? null
  if (!isSendableAccount(acc) || !acc) return none
  const identities: QuickReplyIdentity[] = accountIdentities(acc).map((identity) => {
    const via = sendsThrough(acc, identity.email, accounts)
    return via ? { ...identity, via } : identity
  })
  if (identities.length < 2) return none
  const override = compose$.quickReplyFrom.get()
  const target = pickReplyTarget(thread)
  const recent = detectRecentThreadFrom(target, acc)
  const email = override || (recent === null ? detectReplyFrom(target, acc) : recent) || acc.email
  const selected = identities.find((id) => id.email.toLowerCase() === email.toLowerCase()) ?? identities[0]
  return { identities, selected }
}

/** Backs the quick reply's recipient line: the To/Cc/Bcc the box would send to
 * as it stands, as raw address-list strings. Empty for a thread that cannot be
 * replied to, which hides the line. Reactive: safe to read from a component. */
export function quickReplyRecipients(): { to: string; cc: string; bcc: string } {
  const none = { to: '', cc: '', bcc: '' }
  const thread = getActiveThread()
  if (!thread) return none
  const accounts = accounts$.get()
  const acc = accounts.find((a) => a.id === (thread.account_id || ui$.selectedAccount.get())) ?? accounts[0] ?? null
  if (!isSendableAccount(acc)) return none
  const { to, cc, bcc } = addressQuickReply(pickReplyTarget(thread), compose$.quickReplyAdded.get())
  return { to, cc, bcc }
}

/** The people Reply all would add to a reply to `target`, as address-list
 * entries with their display names: everyone in its reply-all form whom the
 * plain reply doesn't reach. */
export function replyAllExtras(target: Message): string[] {
  if (!replyAllAddsRecipients(target)) return []
  const plain = buildReplyRecipients(target)
  const reached = new Set(splitAddressList(`${plain.to}, ${plain.cc}`).map(bareAddr))
  const all = buildReplyRecipients(target, true)
  return splitAddressList(`${all.to}, ${all.cc}`).filter((entry) => !reached.has(bareAddr(entry)))
}

/** Whether a reply goes to everyone when the user picked neither Reply nor
 * Reply all (the default-reply setting). Reactive. */
export function repliesToAllByDefault(): boolean {
  return settings$.defaultReply.get() === 'all'
}

/** Those of Reply all's extra people a quick reply to `target` copies: the ones
 * whose (bare, lowercased) addresses are in `added`, or, where the user picked
 * nobody yet (null), whom the default-reply setting says. */
function copiedExtras(target: Message, added: string[] | null): string[] {
  if (added === null) return repliesToAllByDefault() ? replyAllExtras(target) : []
  return added.length === 0 ? [] : replyAllExtras(target).filter((entry) => added.includes(bareAddr(entry)))
}

/** The plain reply to `target`, with its {@link copiedExtras}. */
function plainQuickReply(target: Message, added: string[] | null): { to: string; cc: string } {
  const plain = buildReplyRecipients(target)
  const extra = copiedExtras(target, added)
  if (extra.length === 0) return plain
  return { to: plain.to, cc: [plain.cc, ...extra].filter((part) => part.trim()).join(', ') }
}

export type QuickReplyAddressing = { to: string; cc: string; bcc: string; replyTo: string }

/** What a quick reply to `target` goes out with: the plain reply, those in
 * `added` (see above), and its account's default Reply-To, Cc and Bcc. */
export function addressQuickReply(target: Message, added: string[] | null): QuickReplyAddressing {
  const { to, cc } = plainQuickReply(target, added)
  const accounts = accounts$.get()
  const accountId = target.account_id || ui$.selectedAccount.get()
  const account = accounts.find((acc) => acc.id === accountId) ?? accounts[0]
  const addressed = withComposeDefaults(account, { to, cc, bcc: '', replyTo: '' })
  return { to, cc: addressed.cc, bcc: addressed.bcc, replyTo: addressed.replyTo }
}

/** The addresses the quick reply sends to and saves under: the plain reply plus
 * whoever was added from the recipient line and the account's defaults. Not
 * reactive. */
export function quickReplyAddressing(target: Message): QuickReplyAddressing {
  return addressQuickReply(target, compose$.quickReplyAdded.peek())
}

/** The same without the account's defaults, for the full editor, which adds
 * them itself. Not reactive. */
export function quickReplyPlainAddressing(target: Message): { to: string; cc: string } {
  return plainQuickReply(target, compose$.quickReplyAdded.peek())
}

/** The people the recipient line offers to add to the quick reply: Reply all's
 * extras not added yet. Reactive. */
export function quickReplyAddable(): string[] {
  const thread = getActiveThread()
  if (!thread) return []
  const accounts = accounts$.get()
  const acc = accounts.find((a) => a.id === (thread.account_id || ui$.selectedAccount.get())) ?? accounts[0] ?? null
  if (!isSendableAccount(acc)) return []
  const target = pickReplyTarget(thread)
  const { cc, bcc } = addressQuickReply(target, compose$.quickReplyAdded.get())
  const reached = new Set(splitAddressList(`${cc}, ${bcc}`).map(bareAddr))
  return replyAllExtras(target).filter((entry) => !reached.has(bareAddr(entry)))
}

/** Those of Reply all's extras the quick reply copies as it stands. Reactive. */
export function quickReplyCopied(): string[] {
  const target = quickReplyTarget()
  return target ? copiedExtras(target, compose$.quickReplyAdded.get()) : []
}

/** The To/Cc a reply to this message gets, as the core decided them (see
 * meron-core/src/reply.rs): the sender is addressed, and nobody is copied unless
 * it follows up mail of ours that went to others only by Cc. `replyAll` picks
 * the form that also copies the other original recipients, To and Cc alike.
 *
 * A target with no `reply` field carries no recipient headers to decide from — a
 * thread card standing in for a thread whose messages have not loaded, or an RSS
 * item. Addressing its sender is all that can be said. */
export function buildReplyRecipients(target: Message, replyAll = false): { to: string; cc: string } {
  const reply = target.reply
  if (!reply) {
    const from = target.from_name ? `${target.from_name} <${target.from_addr}>` : target.from_addr || ''
    return { to: from, cc: '' }
  }
  return replyAll ? { to: reply.all_to, cc: reply.all_cc } : { to: reply.to, cc: reply.cc }
}

/** Whether replying to all would reach anyone a plain reply does not — the
 * message carries other recipients besides us and the sender. False makes the
 * two actions identical, and the menus hide the reply-all item rather than
 * offering a second way to do the same thing. */
export function replyAllAddsRecipients(target: Message): boolean {
  return target.reply?.all_adds_recipients === true
}

/** The active conversation's reply target has other recipients to reply to.
 * Reactive: safe to read from a component. */
export function canReplyAllToThread(): boolean {
  const thread = getActiveThread()
  if (!thread) return false
  return replyAllAddsRecipients(pickReplyTarget(thread))
}

/** One message has other recipients to reply to. Not reactive; the message
 * menus read it once, for the message they were opened on. */
export function messageCanReplyAll(message: Message): boolean {
  return replyAllAddsRecipients(message)
}

/** Build the `In-Reply-To` (parent Message-ID) and `References` chain (parent's
 * References + parent's Message-ID) for a reply. Both are bare ids — the
 * backend wraps them in angle brackets when emitting headers. */
export function buildReplyThreading(target: Message): {
  in_reply_to: string
  references: string
} {
  const parentId = (target.message_id || '').trim()
  if (!parentId) return { in_reply_to: '', references: '' }
  const parentRefs = (target.references || '')
    .split(/\s+/)
    .map((s) => s.trim())
    .filter(Boolean)
  // Append the parent's own Message-ID to its References chain so the reply
  // links to the entire ancestry, not just the immediate parent.
  const refs = parentRefs.includes(parentId) ? parentRefs : [...parentRefs, parentId]
  return { in_reply_to: parentId, references: refs.join(' ') }
}

/** The message the quick reply answers, or null (no thread, or an account
 * that can't send). Reactive. */
export function quickReplyTarget(): Message | null {
  const thread = getActiveThread()
  if (!thread) return null
  const accounts = accounts$.get()
  const acc = accounts.find((a) => a.id === (thread.account_id || ui$.selectedAccount.get())) ?? accounts[0] ?? null
  if (!isSendableAccount(acc)) return null
  return pickReplyTarget(thread)
}

/** Whether the quick reply in `threadId` holds a draft that was saved
 * encrypted (see `quickReplyEncrypt.draft`). Reactive. */
export function quickReplyHoldsEncryptedDraft(threadId: string | undefined): boolean {
  const choice = compose$.quickReplyEncrypt.get()
  return !!threadId && !!choice?.draft && choice.threadId === threadId
}

/** Whether encryption is off in the quick reply answering `target` by a
 * choice for this thread, made by the user or by the lock itself (an account
 * without encryption): either way the reply is plain, not the default. */
export function quickReplyEncryptOff(target: Message): boolean {
  const choice = compose$.quickReplyEncrypt.peek()
  return !!choice && choice.threadId === target.thread_id && !choice.on
}

/** Whether the user switched encryption off in the quick reply answering
 * `target` (rather than it being off by default). */
export function quickReplyOffByUser(target: Message): boolean {
  const choice = compose$.quickReplyEncrypt.peek()
  return !!choice && choice.threadId === target.thread_id && !choice.on && !!choice.byUser
}

/** The quick reply's sign switch as the user set it for this thread, or
 * undefined for the account's default (decided by the core). Reactive. */
export function quickReplySigns(target = quickReplyTarget()): boolean | undefined {
  const choice = compose$.quickReplySign.get()
  return target && choice?.threadId === target.thread_id ? choice.on : undefined
}

/** Whether the quick reply is encrypted: the user's choice for this thread,
 * or by default on when the message answered was itself encrypted (sticky:
 * an encrypted conversation stays encrypted unless the user says otherwise). */
export function quickReplyEncrypts(target = quickReplyTarget()): boolean {
  if (!target) return false
  const choice = compose$.quickReplyEncrypt.get()
  if (choice && choice.threadId === target.thread_id) return choice.on
  return !!target.crypto?.encrypted
}
