import { threadWindowSession } from '../lib/windowSession'
import { t } from '../lib/i18n'
import type { Attachment, ComposeDraft, ComposerAttachment, Message } from '../types'
import { invoke } from '../lib/bridge'
import { ui$ } from './ui'
import { accounts$ } from './accounts'
import { getActiveThread, normalizeMessageId } from './mail'
import { mail$ } from './mailState'
import { outgoingAttachment } from './pendingSends'
import { attachmentSrc } from '../lib/composerMedia'
import { ownSentCrypto } from '../lib/crypto'
import { htmlToText, resolveInlineCids } from '../lib/html'
import { deliveryOf } from './undelivered'
import { thread$ } from './thread'
import { threadData$ } from './threadData'
import { allocateMessageIdentity, compose$ } from './composeState'
import { patchTabMessage } from './messageTabs'

function forwardsParams(forwards: ComposeDraft['forwards']) {
  if (!forwards) return {}
  return { forwards: forwards.messageId, forwards_account: forwards.accountId ?? '' }
}

/** Shows the forwarded mark on the message at once, wherever it is open; the
 * core has saved it, and later reads carry it. With no account named, only the
 * core knows which copy it marked, so that is left to the next read. */
function showForwarded(forwards: NonNullable<ComposeDraft['forwards']>) {
  const id = normalizeMessageId(forwards.messageId)
  const isIt = (message: Message) =>
    normalizeMessageId(message.message_id) === id && message.account_id === forwards.accountId && !message.forwarded
  // The conversation in front, then those in other tabs, with pages of their own.
  const pages = [mail$.messages, ...Object.keys(threadData$.peek()).map((id) => threadData$[id].messages)]
  for (const page of pages) {
    const messages = page.peek()
    if (messages?.some(isIt))
      page.set(messages.map((message) => (isIt(message) ? { ...message, forwarded: true } : message)))
  }
  for (const tab of compose$.tabs.peek())
    if (tab.message && isIt(tab.message)) patchTabMessage(tab.id, { forwarded: true })
}

// Send a composed message via the same mail.send path used by replies. When
// `rich`, the HTML is sent with a derived plaintext fallback. Throws on failure
// so the caller can surface the error inline. Returns the addresses it didn't
// reach, or may have reached unconfirmed (see `deliveryOf`).
export async function sendComposed(args: {
  accountId: string
  from?: string
  to: string
  cc?: string
  bcc?: string
  replyTo?: string
  subject: string
  rich: boolean
  content: string // HTML when rich, plaintext otherwise
  inReplyTo?: string
  references?: string
  forwards?: ComposeDraft['forwards']
  attachments: ComposerAttachment[]
  /** End-to-end encrypt (PGP/MIME); the core refuses rather than downgrade. */
  encrypt?: boolean
  /** The body holds decrypted text (an unfolded quote): always encrypted. */
  decryptedInBody?: boolean
  /** The composer's sign switch (unencrypted mail only). Unset: the account's
   * default, decided by the core. */
  sign?: boolean
  /** The id its preview in the conversation will have, which keeps showing
   * the message's files until the server's copy replaces it. */
  sentPreview?: string
  schedule?: { id: string; sendAt: number; sourceDraftId?: string }
}) {
  const html = args.rich ? args.content : ''
  const body = args.rich ? htmlToText(args.content) : args.content
  const encrypt = args.decryptedInBody ? true : args.encrypt
  const result = await invoke(args.schedule ? 'scheduled.create' : 'mail.send', {
    ...(args.schedule
      ? { id: args.schedule.id, send_at: args.schedule.sendAt, draft_id: args.schedule.sourceDraftId }
      : {}),
    ...(args.sentPreview ? { sent_preview: args.sentPreview } : {}),
    ...(args.sign === undefined || encrypt ? {} : { sign: args.sign }),
    encrypt: !!encrypt,
    // Plain only when encryption was switched off (`false`), never because the
    // flag is missing: the core encrypts a reply to encrypted mail that says
    // neither. A body holding decrypted text is never sent plain.
    plain: encrypt === false,
    account_id: args.accountId,
    from: args.from ?? '',
    to: args.to,
    cc: args.cc ?? '',
    bcc: args.bcc ?? '',
    reply_to: args.replyTo ?? '',
    subject: args.subject,
    body,
    html,
    in_reply_to: args.inReplyTo ?? '',
    references: args.references ?? '',
    ...forwardsParams(args.forwards),
    attachments: args.attachments.map(outgoingAttachment),
  })
  if (args.forwards && !args.schedule) showForwarded(args.forwards)
  return deliveryOf(result)
}

// Surface a just-sent compose-tab message in the open conversation so the user
// sees their reply immediately, without waiting for the next IMAP sync to pull
// it back from the Sent folder. No-op unless the message belongs to the
// currently open thread. The optimistic bubble (id prefixed with
// LOCAL_SEND_PREFIX) is replaced by the real DB row on the next thread reload.
// Tells whether it showed the message.
export function appendSentMessage(args: {
  /** Its id, as given to sendComposed (`sentPreview`). */
  id: string
  threadId: string
  accountId: string
  from: string
  to: string
  cc?: string
  bcc?: string
  subject: string
  rich: boolean
  content: string // HTML when rich, plaintext otherwise
  references?: string
  attachments: ComposerAttachment[]
  /** Sent encrypted: the bubble shows the lock its Sent copy will have. */
  encrypt?: boolean
}): boolean {
  if (!args.threadId || ui$.selectedThread.get() !== args.threadId) return false
  const activeT = getActiveThread()
  if (!activeT || activeT.thread_id !== args.threadId) return false

  const account = accounts$.get().find((acc) => acc.id === args.accountId)
  // The content still carries `cid:` refs (what actually went out on the wire);
  // resolve them against the attachment bytes so this local copy renders.
  const html = args.rich ? resolveInlineCids(args.content, args.attachments) : ''
  const body = args.rich ? htmlToText(args.content) : args.content
  const sent: Message = {
    id: args.id,
    account_id: args.accountId,
    folder_id: activeT.folder_id,
    thread_id: args.threadId,
    from_name: 'You',
    from_addr: args.from || account?.email || '',
    to: args.to,
    cc: args.cc ?? '',
    bcc: args.bcc ?? '',
    references: args.references ?? '',
    subject: args.subject,
    preview: body || (args.attachments.length > 0 ? `[Attachment: ${args.attachments[0].filename}]` : ''),
    body,
    body_html: html || undefined,
    date: Math.floor(Date.now() / 1000),
    unread: false,
    starred: false,
    has_attachments: args.attachments.length > 0,
    send_status: 'sent',
    crypto: args.encrypt ? ownSentCrypto() : undefined,
    attachments: args.attachments.map((a) => ({
      filename: a.filename,
      mime: a.mime,
      size: a.size,
      key: null,
      staged_key: a.key,
      url: a.mime.startsWith('image/') || a.mime.startsWith('video/') ? attachmentSrc(a) : undefined,
    })),
  }
  mail$.messages.push(sent)
  thread$.pendingOwnSendId.set(sent.id)
  return true
}

// Save a composed draft message to the drafts folder on the server.
export async function saveComposedDraft(args: {
  accountId: string
  from?: string
  to: string
  cc?: string
  bcc?: string
  replyTo?: string
  subject: string
  rich: boolean
  content: string // HTML when rich, plaintext otherwise
  inReplyTo?: string
  references?: string
  forwards?: ComposeDraft['forwards']
  draftMessageId: string
  attachments: ComposerAttachment[]
  /** Encrypt the saved draft to the user's own key (an encrypted message's
   * draft must not sit on the server in the clear). */
  encrypt?: boolean
  /** The body holds decrypted text (an unfolded quote): always encrypted. */
  decryptedInBody?: boolean
  /** The composer's sign switch, recorded with the draft (the draft itself
   * isn't signed) so reopening it keeps the choice. */
  sign?: boolean
}): Promise<string> {
  const html = args.rich ? args.content : ''
  const body = args.rich ? htmlToText(args.content) : args.content
  const draftMessageId =
    !args.draftMessageId || args.draftMessageId.startsWith('local-draft-')
      ? await allocateMessageIdentity(args.accountId, true)
      : args.draftMessageId
  if (threadWindowSession)
    await invoke('threadWindow.reserveDraft', {
      session: threadWindowSession,
      previous_id: args.draftMessageId,
      draft_id: draftMessageId,
    })
  const encrypt = args.decryptedInBody ? true : args.encrypt
  const request = invoke('mail.saveDraft', {
    ...(args.sign === undefined ? {} : { sign: args.sign }),
    encrypt: !!encrypt,
    // Plain only when encryption was switched off (`false`), never because the
    // flag is missing: the core encrypts a reply to encrypted mail that says
    // neither. A body holding decrypted text is never saved plain.
    plain: encrypt === false,
    account_id: args.accountId,
    from: args.from ?? '',
    to: args.to,
    cc: args.cc ?? '',
    bcc: args.bcc ?? '',
    reply_to: args.replyTo ?? '',
    subject: args.subject,
    body,
    html,
    in_reply_to: args.inReplyTo ?? '',
    references: args.references ?? '',
    ...forwardsParams(args.forwards),
    draft_id: draftMessageId,
    // The provisional id the composer's files were held under until now.
    ...(draftMessageId === args.draftMessageId ? {} : { previous_draft_id: args.draftMessageId }),
    attachments: args.attachments.map(outgoingAttachment),
  })
  try {
    await request
  } catch (error) {
    // A failed save may still have written the draft (the host can give up
    // waiting while the core carries on), so the id it was written under has to
    // survive the failure: the next save then replaces that copy, and a send
    // discards it, instead of it sitting in Drafts with nothing pointing at it.
    throw Object.assign(error instanceof Error ? error : new Error(String(error)), {
      draftMessageId,
    })
  }
  return draftMessageId
}

/** The server draft id a failed [saveComposedDraft] was writing, if it had one. */
export function draftIdOfFailedSave(error: unknown): string | undefined {
  const id = (error as { draftMessageId?: unknown } | null)?.draftMessageId
  return typeof id === 'string' && id ? id : undefined
}
