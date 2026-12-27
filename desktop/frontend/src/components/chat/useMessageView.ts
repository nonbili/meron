import { useConversationView } from './conversationView'
import { useValue } from '@legendapp/state/react'
import { accountIdentities, accounts$ } from '../../states/accounts'
import { getActiveThread } from '../../states/mail'
import { isDraftFolder } from '../../states/mailFolders'
import { settings$ } from '../../states/settings'
import { resolveConversationMode, thread$ } from '../../states/thread'
import type { ConversationMode } from '../../states/thread'
import type { Account, Message } from '../../types'
import {
  extractAddr,
  formatRecipientSummary,
  getVisibleMedia,
  htmlHasRemoteMedia,
  remoteContentAllowed,
  standaloneAttachmentImages,
} from './messageHelpers'

export type MessageView = ReturnType<typeof useMessageView>

/** The render mode the open thread's account is on: the session override when
 *  the user flipped it in the header, otherwise the account setting. Callers
 *  that know the account pass it: a thread open in a tab can be absent from
 *  every loaded list, where getActiveThread has nothing to resolve it from. */
export function useConversationMode(accountId?: string): ConversationMode {
  const accounts = useValue(accounts$)
  const activeThread = useValue(getActiveThread)
  const modeOverrides = useValue(thread$.conversationModeOverrides)
  return resolveConversationMode(accounts, modeOverrides, accountId || activeThread?.account_id)
}

/** Whether the message is ours: on its way out, sent by the account, or from one
 *  of the account's own addresses. */
export function isOutgoingMessage(message: Message, account: Account | undefined): boolean {
  const fromEmail = message.from_addr.trim().toLowerCase()
  return (
    !!message.send_status ||
    message.outgoing === true ||
    (!!account && accountIdentities(account).some((identity) => identity.email.trim().toLowerCase() === fromEmail))
  )
}

/**
 * Everything both conversation layouts derive from a message: who sent it, which
 * body renderer applies, and the media split. MessageBubble (chat) and
 * MessageRow (traditional) each call this and hand the result to MessageContent,
 * so the two layouts differ only in chrome.
 */
export function useMessageView(message: Message) {
  const { state: thread$ } = useConversationView()
  const accounts = useValue(accounts$)
  const search = useValue(thread$.search)
  const activeSearchId = useValue(thread$.activeSearchId)
  const activeSearchOffset = useValue(thread$.activeSearchOffset)
  const activeThread = useValue(getActiveThread)
  const revealedMap = useValue(thread$.revealedRemote)
  const conversationMode = useConversationMode(message.account_id)
  const allowedSenders = useValue(settings$.remoteImageSenders)

  const account: Account | undefined = accounts.find((acc) => acc.id === message.account_id)
  const fromEmail = message.from_addr.trim().toLowerCase()
  const outgoing = isOutgoingMessage(message, account)
  const isDraft = isDraftFolder(message.folder_id, message.account_id)
  const activeAccount = account ?? (activeThread ? accounts.find((acc) => acc.id === activeThread.account_id) : null)
  const isRSS = activeAccount?.provider === 'rss' || activeAccount?.auth_type === 'rss'

  const revealed = !!revealedMap[message.id]
  const { attachmentImages, videos, hiddenRemoteCount, files } = getVisibleMedia(
    message,
    account,
    revealed,
    allowedSenders,
  )
  const encrypted = !!message.crypto?.encrypted
  const remoteVisible = remoteContentAllowed(message, account, allowedSenders) || (revealed && !encrypted)
  const normalizedSearchQuery = search.trim()
  // A search must not change how a message reads: HTML bodies stay HTML and
  // highlight their matches inside the frame (BubbleHtmlFrame), rather than
  // falling back to the plain-text renderer for the duration of the search.
  const useHtmlBody = conversationMode === 'html' && !!message.body_html
  // A newsletter's remote images live in the HTML body, not in the attachment
  // list, so the reveal affordance has to look at the body too — otherwise the
  // most common blocked message offers no way to show its content.
  // Even if detection misses a reference, the reader can try a one-time reveal.
  const canRevealRemote = !encrypted && !remoteVisible && (hiddenRemoteCount > 0 || useHtmlBody)
  const blockedRemote = canRevealRemote && (hiddenRemoteCount > 0 || htmlHasRemoteMedia(message.body_html))
  const bubbleAttachmentImages = standaloneAttachmentImages(attachmentImages, useHtmlBody, message.body_html)

  const replyToRaw = message.reply_to?.trim()
  const ccRaw = message.cc?.trim()
  const toRaw = message.to?.trim()
  const bccRaw = message.bcc?.trim()
  const replyToDiffers =
    !outgoing && !!replyToRaw && extractAddr(replyToRaw).toLowerCase() !== message.from_addr.toLowerCase()
  const fromRaw = message.from_name ? `${message.from_name} <${message.from_addr}>` : message.from_addr

  return {
    account,
    outgoing,
    isDraft,
    isRSS,
    /** RSS items show their published date rather than a relative stamp. */
    showOriginalDate: isRSS,
    revealed,
    /** Whether this message's remote content is currently allowed to load. */
    remoteVisible,
    /** Whether remote content is being held back and can be revealed. */
    blockedRemote,
    canRevealRemote,
    /** Bare From address, the key the sender allowlist is stored under. */
    senderAddress: isRSS || isDraft || encrypted ? '' : fromEmail,
    attachmentImages,
    bubbleAttachmentImages,
    videos,
    hiddenRemoteCount,
    files,
    useHtmlBody,
    normalizedSearchQuery,
    activeSearchMatch: activeSearchId === message.id,
    /** Which occurrence inside this message the search is parked on, -1 when
     *  it's parked on another message (or on a subject-only match). */
    activeSearchOffset: activeSearchId === message.id ? activeSearchOffset : -1,
    // Outgoing messages have no sender name worth showing, and without
    // recipients a reply and a forward of the same text are indistinguishable —
    // so recipients take the sender slot, the way Gmail's "to …" line does.
    recipientSummary: outgoing ? formatRecipientSummary(toRaw, ccRaw) : '',
    /** The same summary regardless of direction, for layouts that always show a
     *  "to …" line. */
    allRecipientSummary: formatRecipientSummary(toRaw, ccRaw),
    // An incoming message that went to other people too: the compact bubble
    // header names only the sender, so a reader answers with a plain reply
    // without ever noticing the others. Kept to that case — a message addressed
    // to us alone would only spend the line repeating our own name.
    incomingRecipientSummary:
      !outgoing && message.reply?.all_adds_recipients === true ? formatRecipientSummary(toRaw, ccRaw) : '',
    // An outgoing message is us: show the account's own avatar — the image the
    // side navigation shows — instead of resolving the From address. Without a
    // picture that is the account's initials, never a Gravatar for its address.
    avatarSrc: outgoing ? account?.avatar_url : undefined,
    avatarName: (outgoing ? account?.display_name : '') || message.from_name || message.from_addr,
    avatarEmail: outgoing ? undefined : message.from_addr,
    fromRaw,
    toRaw,
    ccRaw,
    bccRaw,
    replyToRaw,
    replyToDiffers,
  }
}
