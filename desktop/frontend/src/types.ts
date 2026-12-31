// Shared data-model types, mirroring the sidecar's bridge shapes. Imported by
// both the state modules and the UI; no runtime code lives here.

import type { MessageCrypto, Trust } from './lib/crypto'
import type { AddedDefaults } from './lib/composeDefaults'
import type { SignatureMark } from './lib/signature'
import type {
  Attachment as GeneratedAttachment,
  BodyLink as GeneratedBodyLink,
  DraftForwards,
  MessageInvite,
  MessageReaction,
  MessageReply,
  ThreadCard,
  ThreadList,
  ThreadMessage,
  UnreadMail,
} from './generated/protocol'

// The account, attachments, invite and the shapes they carry are generated
// from meron-core.
export type {
  Account,
  AccountProxy,
  AccountSignature,
  Alias,
  AliasSmtp,
  MessageInvite as Invite,
  ChatWallpaper,
  ComposeDefaults,
  NamedSignature,
  SignatureMode,
} from './generated/protocol'

export type Attachment = GeneratedAttachment & {
  /** The composer's file (lib/composerMedia.ts) a message just sent shows until
   *  its own copy arrives. Set by the app only: a feed writes its own `url`s. */
  staged_key?: string
}

export type AuthType = 'password' | 'gmail_oauth' | 'outlook_oauth' | 'rss' | 'local'

/** A folder: `id` is its wire name, `name` the name to show. */
import type { Folder } from './generated/protocol'
export type { Folder }

/** A correspondent surfaced for recipient autocomplete. */
export type { Contact } from './generated/protocol'

export type InviteResponse = 'accepted' | 'tentative' | 'declined'

export type ComposerAttachment = {
  id: string
  filename: string
  mime: string
  size: number
  /** The file in the media folder (lib/composerMedia.ts). */
  key?: string
  /** Tells whether two attachments hold the same content. */
  digest?: string
  /** The content, base64 encoded, for an attachment without a key. */
  data?: string
  /** An image's pixel size, when known. */
  width?: number
  height?: number
  /** How long a voice message recorded here is; other files have none. */
  voiceMs?: number
  /** Content-ID for images embedded in the rich-text body. */
  inlineId?: string
}

/** A link in a plain body: `start..end` (UTF-16) in the body, drawn as `label`
 *  when it has one (a Markdown link), else as the URL. */
export type BodyLink = {
  start: number
  end: number
  href: string
  label?: string
}

/** A [BodyLink] as the core sends it: no `href` when it is the linked text. */
export type CoreBodyLink = GeneratedBodyLink

export type { MessageReaction }

export type Message = {
  id: string
  account_id: string
  folder_id: string
  folder_role?: Folder['role']
  thread_id: string
  from_name: string
  from_addr: string
  to: string
  /** Comma-separated Reply-To addresses from the original message ("Name <addr>" or "addr"). */
  reply_to?: string
  /** Comma-separated Cc addresses from the original message. */
  cc?: string
  /** Comma-separated Bcc addresses. Present only on outgoing copies (Sent/Drafts);
   * received messages never carry Bcc (the sending server strips it). */
  bcc?: string
  /** Normalized Message-ID ("id@host", no angle brackets). Replies use this for In-Reply-To. */
  message_id?: string
  /** The Message-ID this message answers, normalized like `message_id`. */
  in_reply_to?: string
  /** Normalized References chain (space-separated bare ids). */
  references?: string
  subject: string
  preview: string
  body: string
  /** Iframe-ready original email HTML for "HTML mode"; absent for plain-text messages. */
  body_html?: string
  /** UTF-16 offset where the plain body's quoted tail starts, so it can be
   * folded; null/absent when there is none. HTML bodies mark theirs inline. */
  body_quote_start?: number | null
  /** The plain body's links (bare URLs and Markdown `[label](url)`), found by
   * the core, at UTF-16 offsets; absent on a local copy the core never saw. */
  body_links?: CoreBodyLink[]
  /** The one-time code of a verification mail, found by the core (see
   * meron-core's verification_code); null/absent for every other message. */
  verification_code?: string | null
  /** True when the body isn't cached yet — the on-demand fetch failed or is
   * still filling in the background (a `mail.synced` re-read delivers it). */
  body_missing?: boolean
  /** With `body_missing`: the body is downloading in the background right
   * now, rather than having failed (absent otherwise). */
  body_loading?: boolean
  /** How many attachment files this message refers to are not on disk yet
   * (absent when none): the body is shown first and a `mail.synced` re-read
   * lowers this as they come back. The body and its `/media` URLs do not
   * change when it does. */
  media_missing?: number
  /** Send time as Unix epoch seconds (0 when unknown). Format via lib/date helpers. */
  date: number
  /** Sent by this account, classified by the core (own address or Sent-folder
   * provenance) — true even for aliases not configured in meron. Absent on
   * rows shaped before the flag existed; the UI then falls back to matching
   * the From address against the account's identities. */
  outgoing?: boolean
  unread: boolean
  unread_count?: number
  /** Total messages in the thread, read or not; absent when not grouped. */
  message_count?: number
  starred: boolean
  tags?: string[]
  /** New mail in the conversation raises no notification. */
  muted?: boolean
  /** RSS thread only: at least one item in the feed is starred. This does not
   * mean the feed card itself is starred. */
  has_starred_items?: boolean
  has_draft?: boolean
  has_attachments: boolean
  attachments?: Attachment[]
  /** The calendar event this message carries, when it is an invitation (or an
   * update, cancellation or reply to one). Read by meron-core/src/calendar.rs. */
  invite?: MessageInvite
  /** Emoji reactions to this message, oldest first; the mails that brought them
   * are not on the page themselves (see meron-core/src/reaction.rs). */
  reactions?: MessageReaction[]
  /** Whether the user may react to this message, decided by the core. */
  can_react?: boolean
  /** The unread mails behind an unread message with unread reactions, itself
   * included when it is one; absent, it is the message alone. */
  unread_mails?: UnreadMail[]
  /** The recipients a reply to this message gets, decided by the core (see
   * meron-core/src/reply.rs) so desktop, mobile and the MCP tools all address a
   * reply the same way. Absent on thread cards, which carry no recipient
   * headers, and on RSS items. */
  reply?: MessageReply
  /** The item's original page; present on RSS items only (empty when the
   * feed gave none). */
  link?: string
  /** Source feed URL; present on RSS feed threads only. */
  feed_url?: string
  /** True on an RSS account's "All" card: every feed's items as one thread. */
  all_feeds?: boolean
  /** Cached feed-icon media key (served at `/media/<key>`); present on RSS feed
   * threads only, empty when the feed declared no icon or it isn't cached yet. */
  feed_icon?: string
  original_thread_id?: string
  /** On an outbound thread card, the count of recipients beyond the one shown,
   * rendered as a "+N" hint. Absent/0 for inbound or single-recipient threads. */
  recipient_overflow?: number
  /** On a thread card with more than one sender, each distinct sender oldest
   * first: a short name, or `me` for the account itself. Empty otherwise. */
  senders?: { name: string; me: boolean }[]
  /** Long sender lists keep only the first and the last two; true when senders
   * between the first entry and the rest were left out. */
  senders_truncated?: boolean
  /** On a thread card, the attachments of its cached messages in thread order,
   * for the chips under the row. Messages whose body is not cached yet are not
   * known, so an older thread may list none. */
  files?: { filename: string; mime: string }[]
  /** Local send lifecycle for an optimistically-rendered outgoing message.
   * Absent on messages loaded from the engine (treated as already sent). */
  send_status?: 'sending' | 'sent' | 'failed'
  /** End-to-end encryption status (OpenPGP), decided by the core
   * (meron-core/src/openpgp/mime.rs `view_json`). Absent on ordinary mail. */
  crypto?: MessageCrypto | null
  /** On a draft: the composer's sign switch as it was saved. */
  draft_sign?: boolean | null
  /** The user forwarded it, here or in another mail client. */
  forwarded?: boolean
  /** On a draft that forwards a message: that message. */
  draft_forwards?: DraftForwards
  /** On a thread card: its newest message is encrypted, with the trust of
   * its signature (null when not encrypted). */
  encrypted?: Trust | null
}

// The bridge's Message is both a thread list's card and a thread's message,
// plus local-only fields, so it is neither of the core's types itself; each
// has to fit it, though, which this checks at compile time.
type Fits<T extends true> = T
export type ThreadMessageFitsMessage = Fits<ThreadMessage extends Message ? true : false>
export type ThreadCardFitsMessage = Fits<ThreadCard extends Message ? true : false>

/** A page of a thread list as the core sends it, its cards read as Messages. */
export type ThreadListPage = Omit<ThreadList, 'threads'> & { threads: Message[] }

// Editable state for a compose/reply draft living inside a compose tab.
export type ComposeDraft = {
  /** Saved with its attachments: a snapshot from before they were kept has
   *  none, and takes the server copy's. */
  attachmentsKept?: boolean
  accountId: string
  /** Chosen send-as address (the account's primary or one of its aliases).
   * Empty means the account's primary address. */
  fromEmail: string
  to: string
  cc: string
  bcc: string
  /** Outgoing `Reply-To` header. Optional — most messages don't set one. */
  replyTo: string
  subject: string
  rich: boolean // true = rich-text (HTML) editor, false = plaintext
  html: string // body when rich
  text: string // body when plaintext
  showCcBcc: boolean
  /** The part of its Reply-To, Cc and Bcc that is its account's defaults (see
   * lib/composeDefaults). Absent for a draft that takes none: a reopened one. */
  addedDefaults?: AddedDefaults
  /** Parent message's bare Message-ID, used to set In-Reply-To/References on send. */
  inReplyTo: string
  /** Parent's References chain (space-separated bare ids) plus parent's Message-ID. */
  references: string
  /** The message this draft forwards, marked as forwarded once it is sent: its
   * Message-ID, and its account unless a reopened draft doesn't say. */
  forwards?: { messageId: string; accountId?: string }
  /** Stable Message-ID reused across draft autosaves so the server-side Drafts
   * copy is replaced in place instead of duplicated. Generated on tab creation. */
  draftMessageId: string
  /**
   * What this draft knows about the signature in its body: the one the app
   * inserted (so a change of From account can swap it), `null` for "the app
   * inserted none", or absent for a body it did not compose. See
   * `SignatureTracking` in lib/signature.ts — the three states differ.
   */
  signature?: SignatureMark | null
  /**
   * The message this reply answers, quoted but folded away (see `replyQuote`):
   * it goes out under the body until the user unfolds it into the body or
   * removes it. Absent for every other draft.
   */
  quote?: { html: string; text: string }
  /** End-to-end encrypt this message (PGP/MIME, signed). */
  encrypt?: boolean
  /** What this draft carries from an encrypted message: a reply's quote, or a
   * forward's body. A reply's quote is dropped when encryption is turned off;
   * a forward can't be sent unencrypted at all. */
  sensitiveSource?: 'reply' | 'forward'
  /** The body itself holds decrypted text: a sensitive reply's quote was
   * unfolded into it. Such a draft is only ever sent or saved encrypted. */
  decryptedInBody?: boolean
  /** A draft that was saved encrypted, reopened: it may hold text from
   * encrypted mail (an unfolded quote answered inline, a forward), so it never
   * switches off by itself and switching it off asks first. */
  encryptedDraft?: boolean
  /** The user switched encryption off (in the quick reply this came from):
   * the toggle doesn't turn it back on by itself. */
  encryptOffByUser?: boolean
  /** The OpenPGP sign switch for a message that isn't encrypted. Unset: the
   * account's "Sign unencrypted mail" default. */
  sign?: boolean
  /** The reply has no quote because its original is decrypted mail its sender
   * isn't shown to have written (`replyQuoteWithheld`): the composer says why. */
  quoteWithheld?: boolean
  /** Server-side draft row this compose tab was restored from, if any. */
  sourceDraft?: {
    threadId: string
    messageId: string
    folderId: string
  }
  attachments: ComposerAttachment[]
}

/** An open reader tab for a single message (alongside the default conversation view).
 * The body is snapshotted at open time so the tab survives switching threads (which
 * reloads `mail$.messages`). */
export type MessageTab = {
  id: string
  kind: 'reader' | 'compose' | 'thread' | 'chat'
  messageId: string
  threadId: string
  /** Present on thread tabs so they can render outside the currently selected mailbox. */
  accountId?: string
  /** Present on chat tabs, whose account is one of chats. */
  chatId?: number
  /** Present on thread tabs so message loading does not depend on side navigation. */
  folderId?: string
  /** Thread tabs opened from a board card: the board column it came from,
   * which next, previous and Esc go by while the tab is on screen. */
  columnKey?: string
  subject: string
  from: string
  /** Sender address and, for feed items, the cached feed icon, snapshotted at
   * open time for the tab strip's avatar. Thread and reader tabs only. */
  fromAddr?: string
  feedIcon?: string
  /** Raw correspondent header strings ("Name <addr>", comma-separated), snapshotted
   * at open time so the reader tab can show the full From/To/Cc/Reply-To list.
   * Present only on reader tabs. */
  fromRaw?: string
  to?: string
  cc?: string
  bcc?: string
  replyTo?: string
  /** Original message date as Unix epoch seconds, shown in the reader tab header. */
  date?: number
  body: string
  bodyHtml?: string
  bodyMissing?: boolean
  attachments?: Attachment[]
  viewMode: 'html' | 'plain'
  /** Whether the user revealed this message's remote content. Kept on the tab
   *  because the conversation's reveal map is cleared when the thread changes,
   *  while the tab stays open. Reader tabs only. */
  revealRemote?: boolean
  /** Whether the message is the user's own (an identity of its account sent it),
   *  snapshotted at open time: trusting your own address is a no-op that still
   *  grows the allowlist. Reader tabs only. */
  outgoing?: boolean
  /** The message a reader tab was opened from, for the actions its bottom bar
   *  offers. Never persisted: a restored tab fetches it again at boot. */
  message?: Message
  /** Present only when kind === "compose". */
  compose?: ComposeDraft
}

export type SystemCheck = {
  platform: string
  tray_monochrome?: boolean
  mail_engine: 'meron_mail'
  meron_mail: {
    configured: boolean
    available: boolean
    server_path: string
  }
  gmail_oauth_configured: boolean
  outlook_oauth_configured: boolean
  database_path: string
  log_path?: string
  /** A shared demo: accounts can't be added, removed or reconnected. */
  accounts_locked?: boolean
  /** On a Meron server: mailboxes are added there, from here. */
  mailboxes_addable?: boolean
  /** On a Meron server: where its mailboxes may be (server/hosts.go). */
  mailbox_hosts?: 'configured' | 'any'
  /** On a Meron server, whether it keeps feed accounts. */
  feeds?: boolean
  /** On a Meron server, whether it fetches feeds as they fall due by itself. */
  feeds_scheduled?: boolean
  /** On a Meron server, whether it sends mail later. */
  send_later?: boolean
  /** On a Meron server, whether AI assistants are given access there. */
  mcp?: boolean
}
