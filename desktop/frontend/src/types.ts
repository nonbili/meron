// Shared data-model types, mirroring the sidecar's bridge shapes. Imported by
// both the state modules and the UI; no runtime code lives here.

import type { MessageCrypto, Trust } from './lib/crypto'
import type { SignatureMark } from './lib/signature'

export type AuthType = 'password' | 'gmail_oauth' | 'outlook_oauth' | 'rss' | 'local'

/** A send-as identity for an account: an owned address and an optional From
 * display name (blank falls back to the account's `sender_name`). */
export type Alias = {
  email: string
  name?: string
  /** Another account whose SMTP server sends mail from this alias (its id);
   * drafts, threading and the Sent copy stay with the alias's own account. */
  send_via?: string
  /** The alias's own submission server, which takes precedence over
   * `send_via`. Its password is in the secret store; only `setAliasSmtp`
   * changes it. */
  smtp?: AliasSmtp | null
}

export type AliasSmtp = {
  host: string
  port: number
  security: 'tls' | 'starttls' | 'none'
  user?: string
}

export type Account = {
  id: string
  email: string
  display_name: string
  avatar_url?: string
  provider: string
  auth_type: AuthType
  /** The IMAP/SMTP login, which is not always the address. */
  username?: string
  imap_host: string
  imap_port: number
  smtp_host: string
  smtp_port: number
  tls: boolean
  starttls?: boolean
  smtp_tls?: boolean
  smtp_starttls?: boolean
  /** Server certificates this account accepted, when they cannot be validated normally. */
  cert_pin?: string
  smtp_cert_pin?: string
  /** Whether remote (URL-based) inline images render for this account. */
  load_remote_images?: boolean
  /** Whether message views prefer original HTML when available (default true). */
  conversation_html?: boolean
  /** Whether Meron uploads a Sent copy after SMTP send. null/absent uses provider default. */
  save_sent_copy?: boolean | null
  /** The synced calendar this account's accepted invitations go in; '' for
   * this device, null/absent to follow the app-wide choice. */
  invite_calendar?: string | null
  /** Per-account conversation background; absent uses Meron's default pattern. */
  chat_wallpaper?: ChatWallpaper | null
  /** Account colour (`#rrggbb`), marking its rows in lists that mix accounts. */
  color?: string | null
  /** Whether this account's inbox folds into the unified inbox (default true). */
  included_in_unified?: boolean
  /** Whether new-mail desktop notifications are suppressed (default false). */
  muted?: boolean
  /** Whether automatic checking for new messages is paused (default false). */
  paused?: boolean
  /** True when account metadata was restored but the OS keychain secret is missing. */
  needs_reconnect?: boolean
  /** True when this account was received from another device via device sync. */
  from_sync?: boolean
  /** RSS automatic sync interval in minutes (default 60). */
  rss_sync_interval_minutes?: number
  /** How many articles each feed keeps unless it sets its own; 0 keeps all. */
  rss_retention_limit?: number
  feed_url?: string
  sender_name?: string
  /** Additional send-as addresses (besides the primary `email`). */
  aliases?: Alias[]
  /** Signature override; absent means "follow the app-wide signature". */
  signature?: AccountSignature | null
  /** How this account proxies its connections; absent means "follow the app proxy". */
  proxy?: AccountProxy
}

/**
 * Per-account signature choice: follow the app-wide signature, send none, or
 * use one of this account's own `signatures`, `defaultId`. New messages and
 * replies start with that choice; the composer offers the rest.
 *
 * `html` mirrors the default signature (the core keeps it so), for builds that
 * know a single signature per account. An account saved by one of those has
 * no `signatures` yet, just the `html`, kept across mode changes so flipping
 * to 'global'/'none' and back doesn't lose the text (see `accountSignatures`).
 */
export type AccountSignature = {
  mode: 'global' | 'none' | 'custom'
  html: string
  signatures?: NamedSignature[]
  defaultId?: string
}

/** One of an account's signatures. A blank name is shown numbered. */
export type NamedSignature = {
  id: string
  name: string
  html: string
}

/**
 * Per-account proxy choice: follow the app-wide proxy, always connect directly,
 * or override it with this account's own HTTP/SOCKS5 proxy.
 */
export type AccountProxy = {
  mode: 'global' | 'direct' | 'http' | 'socks5'
  host?: string
  port?: number
  username?: string
  password?: string
}

export type ChatWallpaper = { kind: 'preset'; presetId: string } | { kind: 'custom'; url: string }

export type Folder = {
  id: string
  account_id: string
  name: string
  role: string
  special_use?: string
  delimiter?: string
  unread: number
  /** The user opted this folder in to live sync and new-mail notifications. */
  notify?: boolean
}

/** A correspondent surfaced for recipient autocomplete. */
export type Contact = {
  name: string
  addr: string
}

export type InviteResponse = 'accepted' | 'tentative' | 'declined'

export type Invite = {
  /** Lowercase iTIP method: `request`, `cancel`, `reply`, `publish`, … */
  method: string
  uid: string
  summary: string
  location: string
  description: string
  /** Unix seconds. For an all-day event these are UTC midnights with `end`
   * exclusive, so format them in UTC. */
  start: number
  end: number
  all_day: boolean
  recurring: boolean
  cancelled: boolean
  organizer: { name: string; addr: string }
  attendees: { name: string; addr: string; partstat: string }[]
  /** Whether Accept / Maybe / Decline apply: an open request from someone else. */
  can_respond: boolean
  /** The user's answer as far as this device knows; empty when none. */
  response: InviteResponse | ''
  /** The calendar event this invitation is filed as; empty when it is not in
   * the calendar. */
  event_id: string
  /** Which occurrence of a repeating event this is about (Unix seconds); 0
   * for the whole event. */
  recurrence_id: number
}

export type Attachment = {
  filename: string
  mime: string
  size: number
  /** Relative media key served at `/media/<key>`; null for non-image files. */
  key: string | null
  /** Remote image URL (RSS inline images); null/absent for local attachments. */
  url?: string | null
}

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
  /** Content-ID for images embedded in the rich-text body. */
  inlineId?: string
}

/** Both reply forms of one message, as address-list strings: `to`/`cc` for a
 * plain reply, `all_to`/`all_cc` for reply-all, and whether reply-all reaches
 * anyone the plain reply does not — false hides the reply-all actions.
 * `accepts_replies` is false when the reply would go only to a no-reply or
 * bounce address; quick replies then answer an earlier message. */
export type ReplyRecipients = {
  to: string
  cc: string
  all_to: string
  all_cc: string
  all_adds_recipients: boolean
  accepts_replies?: boolean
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
export type CoreBodyLink = Omit<BodyLink, 'href'> & { href?: string }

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
  /** RSS thread only: at least one item in the feed is starred. This does not
   * mean the feed card itself is starred. */
  has_starred_items?: boolean
  has_draft?: boolean
  has_attachments: boolean
  attachments?: Attachment[]
  /** The calendar event this message carries, when it is an invitation (or an
   * update, cancellation or reply to one). Read by meron-core/src/calendar.rs. */
  invite?: Invite
  /** The recipients a reply to this message gets, decided by the core (see
   * meron-core/src/reply.rs) so desktop, mobile and the MCP tools all address a
   * reply the same way. Absent on thread cards, which carry no recipient
   * headers, and on RSS items. */
  reply?: ReplyRecipients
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
  /** On a thread card: its newest message is encrypted, with the trust of
   * its signature (null when not encrypted). */
  encrypted?: Trust | null
}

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
  /** Parent message's bare Message-ID, used to set In-Reply-To/References on send. */
  inReplyTo: string
  /** Parent's References chain (space-separated bare ids) plus parent's Message-ID. */
  references: string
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
  kind: 'reader' | 'compose' | 'thread'
  messageId: string
  threadId: string
  /** Present on thread tabs so they can render outside the currently selected mailbox. */
  accountId?: string
  /** Present on thread tabs so message loading does not depend on side navigation. */
  folderId?: string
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
}
