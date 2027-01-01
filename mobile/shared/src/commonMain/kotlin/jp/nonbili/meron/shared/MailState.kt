package jp.nonbili.meron.shared

import jp.nonbili.meron.shared.protocol.ComposeDefaults
import jp.nonbili.meron.shared.protocol.DraftForwards
import jp.nonbili.meron.shared.protocol.MessageReaction
import jp.nonbili.meron.shared.protocol.MessageReply
import jp.nonbili.meron.shared.protocol.UnreadMail
import kotlin.random.Random

data class AccountSummary(
    val id: String,
    val email: String,
    val displayName: String = "",
    val senderName: String = "",
    val avatarUrl: String = "",
    val needsReconnect: Boolean = false,
    val engine: String = "",
    val provider: String = "",
    val authType: String = "",
    /** The IMAP/SMTP login, which is not always the address. */
    val username: String = "",
    val imapHost: String = "",
    val imapPort: Int = 0,
    val smtpHost: String = "",
    val smtpPort: Int = 0,
    val tls: Boolean = true,
    val starttls: Boolean = false,
    val smtpTls: Boolean = true,
    val smtpStarttls: Boolean = false,
    val loadRemoteImages: Boolean = false,
    val includedInUnified: Boolean = true,
    val muted: Boolean = false,
    val paused: Boolean = false,
    val conversationHtml: Boolean = true,
    val saveSentCopy: Boolean? = null,
    /** The synced calendar this account's accepted invitations go in; "" for
     *  this device, null to follow the app-wide choice. */
    val inviteCalendar: String? = null,
    /** The Reply-To, Cc and Bcc its new mail starts with; null adds none. */
    val composeDefaults: ComposeDefaults? = null,
    val rssSyncIntervalMinutes: Int = 60,
    /** How many articles each feed keeps unless it sets its own; 0 keeps all. */
    val rssRetentionLimit: Long = 0,
    val aliases: List<AccountAlias> = emptyList(),
    val chatWallpaperKind: String = "",
    val chatWallpaperPresetId: String = "",
    val chatWallpaperUrl: String = "",
    /** Account colour as `#rrggbb`, marking its rows in mixed-account lists; blank for none. */
    val color: String = "",
    val proxy: ProxySpec = ProxySpec.followApp,
    val signature: SignatureSpec = SignatureSpec.followApp,
    val fromSync: Boolean = false,
)

/**
 * An account's signature choice. [mode] is "global" (follow the app-wide
 * signature, the default), "none" (send no signature) or "custom" (use [html]).
 * The html is kept across mode changes so switching away and back does not lose
 * what the user wrote.
 */
data class SignatureSpec(
    val mode: String = "global",
    val html: String = "",
) {
    companion object {
        val followApp = SignatureSpec()
    }
}

/**
 * A proxy endpoint, used for both the app-wide setting and a per-account
 * override. [mode] is "off"/"http"/"socks5" app-wide, and adds "global" (follow
 * the app proxy, the default) and "direct" (never proxy) per account. An empty
 * [username] means the proxy needs no authentication.
 */
data class ProxySpec(
    val mode: String = "off",
    val host: String = "",
    val port: Int = 0,
    val username: String = "",
    val password: String = "",
) {
    /** Whether this is filled in well enough for the core to actually use it. */
    val usable: Boolean
        get() = (mode == "http" || mode == "socks5") && host.isNotBlank() && port > 0

    companion object {
        val off = ProxySpec()
        val followApp = ProxySpec(mode = "global")
    }
}

data class AccountAlias(
    val email: String,
    val name: String = "",
    /** Another account whose server sends mail from this alias; set on desktop. */
    val sendVia: String = "",
)

data class ContactSuggestion(
    val name: String,
    val addr: String,
)

data class SendIdentity(
    val accountId: String,
    val email: String,
    val name: String = "",
)

data class FolderSummary(
    val accountId: String,
    /** Wire name: what SELECT, sync and cached rows address the mailbox by. */
    val name: String,
    val unread: Int = 0,
    val role: String = "folder",
    /** `name` decoded from modified UTF-7; equal to `name` for ASCII folders. */
    val displayName: String = name,
    /** Hierarchy separator the server reported for this mailbox, if any. */
    val delimiter: String = "",
    /** The user opted this folder in to background sync and new-mail notifications. */
    val notify: Boolean = false,
    /** Opted in and holding one of the account's IMAP IDLE slots. Core polls
     *  the opted-in folders past those, so only these need a live watch. */
    val notifyLive: Boolean = false,
    /** The server's IMAP special-use attribute, when advertised. */
    val specialUse: String? = null,
)

data class ThreadSummary(
    val id: String,
    val accountId: String,
    val folder: String,
    val folderRole: String = "folder",
    val subject: String,
    /** Display label: the sender's name, or the address when there is none. */
    val sender: String,
    /** The sender's bare address, for looking up a sender image; the label
     *  above is usually a display name and carries no address. */
    val senderAddr: String = "",
    val preview: String = "",
    val unread: Boolean = false,
    val unreadCount: Int = 0,
    /** Total messages in the thread, read or not; 0 when the core did not group. */
    val messageCount: Int = 0,
    /** Distinct senders oldest first when the thread has more than one; a blank
     *  entry is the account itself, for the row to say "me". */
    val senders: List<String> = emptyList(),
    /** Senders between the first entry and the rest were left out of a long list. */
    val sendersTruncated: Boolean = false,
    val starred: Boolean = false,
    /** Tags on the thread's messages, sorted. */
    val tags: List<String> = emptyList(),
    /** New mail in it raises no notification. */
    val muted: Boolean = false,
    val hasStarredItems: Boolean = false,
    val hasDraft: Boolean = false,
    val hasAttachments: Boolean = false,
    /** The thread's attachments in thread order, for the chips under the row;
     *  only messages whose body is cached are known. Name and type only. */
    val files: List<MessageAttachment> = emptyList(),
    val dateEpochSeconds: Long = 0,
    val feedUrl: String = "",
    val threadId: String = "",
    /** An RSS account's "All" card: every feed's items as one thread. */
    val allFeeds: Boolean = false,
)

data class StarredItemSummary(
    val id: String,
    val threadId: String,
    val accountId: String,
    val folder: String,
    val folderRole: String = "folder",
    val subject: String,
    val sender: String,
    val senderAddr: String = "",
    val preview: String = "",
    val unread: Boolean = false,
    val dateEpochSeconds: Long = 0,
)

data class MessageAttachment(
    val filename: String,
    val mimeType: String = "application/octet-stream",
    val sizeBytes: Long = 0,
    val key: String = "",
    val url: String = "",
)

data class ThreadGalleryImage(
    val attachment: MessageAttachment,
    val ref: String,
    val filename: String,
    val messageId: String,
)

data class ThreadMediaItem(
    val attachment: MessageAttachment,
    val ref: String,
    val filename: String,
    val type: String,
    val galleryIndex: Int? = null,
)

typealias StorageUsage = jp.nonbili.meron.shared.protocol.StorageUsage

// One release in the in-app changelog (the GitHub releases atom feed, filtered
// by the core to the mobile `android/v*` tags).
data class ChangelogRelease(
    val version: String,
    val tag: String,
    val date: String,
    val notes: List<String>,
)

// Send lifecycle for an optimistically inserted message. None covers both a
// freshly synced message and a successfully sent one (which is replaced by its
// canonical copy on re-fetch). Mirrors desktop's 'sending' | 'sent' | 'failed'.
enum class SendStatus {
    None,
    Sending,
    Failed,
}

/** A link in a plain body: [start]..[end] (UTF-16) in the body, drawn as
 *  [label] when it has one (a Markdown link), else as the URL. */
data class BodyLink(
    val start: Int,
    val end: Int,
    val href: String,
    val label: String? = null,
)

data class MessageBody(
    val id: String,
    val folderId: String = "",
    /** The core's role for [folderId]; blank when the reply carried none. */
    val folderRole: String = "",
    val from: String,
    val to: String,
    val cc: String = "",
    val bcc: String = "",
    val subject: String,
    val body: String,
    val bodyHtml: String = "",
    // UTF-16 offset where the plain body's quoted tail starts, so it can be
    // folded; null when there is none. HTML bodies mark theirs inline.
    val bodyQuoteStart: Int? = null,
    // The plain body's links (bare URLs and Markdown `[label](url)`), found by
    // the core, at UTF-16 offsets; null on a local copy the core never saw.
    val bodyLinks: List<BodyLink>? = null,
    val dateEpochSeconds: Long = 0,
    val fromAddr: String = "",
    val replyTo: String = "",
    val messageId: String = "",
    val inReplyTo: String = "",
    val references: String = "",
    val unread: Boolean = false,
    // Sent by this account, classified by the core (own address or Sent-folder
    // provenance) — true even for aliases not configured in meron.
    val outgoing: Boolean = false,
    val starred: Boolean = false,
    // The user forwarded it, here or in another mail client.
    val forwarded: Boolean = false,
    val hasAttachments: Boolean = false,
    // The one-time code of a verification mail, found by the core; empty for
    // every other message.
    val verificationCode: String = "",
    // True when the core has no cached body for this message (the on-demand
    // fetch failed), as opposed to a message whose body is genuinely empty.
    val bodyMissing: Boolean = false,
    // With bodyMissing: the core is downloading the body in the background, so
    // it is not a failure yet and a re-read will deliver it.
    val bodyLoading: Boolean = false,
    // An RSS item's original page; empty for mail and for items without one.
    val link: String = "",
    val attachments: List<MessageAttachment> = emptyList(),
    val sendStatus: SendStatus = SendStatus.None,
    // Who a reply to this message addresses and copies, decided by the core so
    // mobile, desktop and the MCP tools agree. Null for a message shaped
    // locally (an optimistic send bubble) or by a version before the core sent
    // it.
    val reply: MessageReply? = null,
    // Files the core is restoring in the background; a decrease retries failed images.
    val mediaMissing: Int = 0,
    // The calendar event when the message is an invitation (or an update,
    // cancellation or reply to one).
    val invite: MessageInvite? = null,
    // Emoji reactions to this message; the mails that brought them are not in
    // the conversation themselves.
    val reactions: List<MessageReaction> = emptyList(),
    // Whether the user may react to this message, decided by the core.
    val canReact: Boolean = false,
    // The unread mails behind an unread message with unread reactions, itself
    // included when it is one; empty, it is the message alone.
    val unreadMails: List<UnreadMail> = emptyList(),
    val crypto: MessageCrypto? = null,
    /** On a draft: the composer's sign switch as it was saved. */
    val draftSign: Boolean? = null,
    /** On a draft that forwards a message: that message. */
    val draftForwards: DraftForwards? = null,
)

data class MessageCrypto(
    val encrypted: Boolean = false,
    val signed: Boolean = false,
    val trust: String = "unconfirmed",
    val signer: String = "",
    val problem: String = "",
    val partial: Boolean = false,
    val weakHash: Boolean = false,
    val keyChanged: Boolean = false,
    val verifiedConflict: Boolean = false,
)

/** Whether decryption failed, so there is no body to show. */
fun MessageCrypto?.decryptFailed(): Boolean = this?.problem in setOf("no_key", "integrity", "too_large", "unreadable")

fun MessageBody.mayQuoteOriginal(): Boolean =
    crypto?.let {
        !it.encrypted || (it.signed && it.trust in setOf("known", "verified") && it.problem.isBlank() && !it.partial && !it.weakHash && !it.verifiedConflict)
    } ?: true

data class DraftAttachment(
    val id: String,
    val displayName: String,
    val mimeType: String = "application/octet-stream",
    val sizeBytes: Long = 0,
    val dataBase64: String = "",
    // Set for images the draft's HTML references as `cid:<inlineId>`; the core
    // builds them as inline MIME parts rather than plain attachments.
    val inlineId: String = "",
)

// `html` is the optional rich alternative sent alongside the plain `body`. The
// mobile composer edits plain text only, so it is populated just for forwards,
// where dropping the original's HTML part would strip the message down to its
// (often empty) text alternative.
data class ComposeDraft(
    val to: String = "",
    val cc: String = "",
    val bcc: String = "",
    val subject: String = "",
    val body: String = "",
    val attachments: List<DraftAttachment> = emptyList(),
    val html: String = "",
    val replyTo: String = "",
) {
    constructor(to: String, subject: String, body: String) : this(to, "", "", subject, body, emptyList())

    val canSend: Boolean
        get() = to.isNotBlank() && subject.isNotBlank() && (body.isNotBlank() || attachments.isNotEmpty())
}

data class ReplyRecipients(
    val to: String,
    val cc: String,
    /** Only ever the account's own default. */
    val bcc: String = "",
)

/** One attendee of a calendar invitation; [partstat] is the lowercase
 * PARTSTAT (`needs-action`, `accepted`, `tentative`, `declined`, …). */
data class InviteAttendee(
    val name: String = "",
    val addr: String = "",
    val partstat: String = "",
)

/** The calendar event a message carries, as meron-core/src/calendar.rs
 * describes it. [start]/[end] are epoch seconds; for an all-day event they are
 * UTC midnights with [end] exclusive, so they are formatted in UTC. */
data class MessageInvite(
    val method: String = "",
    val uid: String = "",
    val summary: String = "",
    val location: String = "",
    val start: Long = 0,
    val end: Long = 0,
    val allDay: Boolean = false,
    val recurring: Boolean = false,
    val cancelled: Boolean = false,
    val organizerName: String = "",
    val organizerAddr: String = "",
    val attendees: List<InviteAttendee> = emptyList(),
    /** Whether Accept / Maybe / Decline apply: an open request from someone else. */
    val canRespond: Boolean = false,
    /** The user's answer (`accepted`, `tentative`, `declined`), empty when none. */
    val response: String = "",
    /** The calendar event this invitation is filed as; empty when it is not
     *  in the calendar. */
    val eventId: String = "",
    /** Which occurrence of a repeating event this is about (epoch seconds);
     *  0 for the whole event. */
    val recurrenceId: Long = 0,
)

fun newDraftMessageId(accountId: String = ""): String {
    val suffix = Random.nextLong(0, Long.MAX_VALUE).toString(36)
    return "local-draft-$suffix"
}

fun folderIsDrafts(folder: String): Boolean {
    val normalized = folder.trim().lowercase()
    return normalized == "drafts" ||
        normalized == "draft" ||
        normalized.endsWith("/drafts") ||
        normalized.endsWith("/draft") ||
        normalized.endsWith(".drafts") ||
        normalized.endsWith(".draft") ||
        normalized.endsWith("]drafts") ||
        normalized.endsWith("]draft")
}

// Whether a message lives in the account's inbox — i.e. it was delivered to us.
// IMAP names the inbox "INBOX" regardless of locale, so a name check is enough.
fun folderIsInbox(folder: String): Boolean = folder.trim().equals("INBOX", ignoreCase = true)

fun folderIsTrash(folder: String): Boolean {
    val normalized = folder.trim().lowercase()
    return normalized == "trash" ||
        normalized == "bin" ||
        normalized == "deleted" ||
        normalized == "deleted items" ||
        normalized.endsWith("/trash") ||
        normalized.endsWith("/bin") ||
        normalized.endsWith("/deleted items") ||
        normalized.endsWith(".trash") ||
        normalized.endsWith(".bin") ||
        normalized.endsWith(".deleted items") ||
        normalized.endsWith("]trash") ||
        normalized.endsWith("]bin") ||
        normalized.endsWith("]deleted items")
}

data class MailUiState(
    val accounts: List<AccountSummary> = emptyList(),
    val folders: List<FolderSummary> = emptyList(),
    val threads: List<ThreadSummary> = emptyList(),
    val selectedAccountId: String? = null,
    val selectedFolder: String? = null,
    val selectedThreadId: String? = null,
    val selectedThread: List<MessageBody> = emptyList(),
    val draft: ComposeDraft = ComposeDraft(),
    val syncing: Boolean = false,
    val error: String? = null,
)

fun accountSummaryIsRss(account: AccountSummary): Boolean = account.engine == "rss" || account.provider == "rss" || account.authType == "rss"

fun threadIdIsRss(threadId: String): Boolean = threadId.contains("#rss#")

private val allFeedsThreadId = Regex("#rss#all(\\.[A-Za-z0-9_-]+)?$")

/** An RSS account's "All" card (`<account>#rss#all`), or one of its folders'
 *  (`<account>#rss#all.<folder, base64url>`): every feed's items as one
 *  timeline. It is no feed, so feed actions (rename, move, remove) stay off it. */
fun threadIdIsAllFeeds(threadId: String): Boolean = allFeedsThreadId.containsMatchIn(threadId)

/** The core names the "All" card in English; give it the app's [label]. */
fun List<ThreadSummary>.withAllFeedsLabel(label: String): List<ThreadSummary> = if (none { it.allFeeds }) this else map { if (it.allFeeds) it.copy(subject = label, sender = label) else it }

/** Whether an account id names an RSS account. Core mints them as "rss-<uuid>"
 *  and the desktop bridge routes on the same prefix. Unlike
 *  [accountSummaryIsRss] this needs no account row, so it works in a background
 *  receiver that has only the ids a notification carried. */
fun accountIdIsRss(accountId: String): Boolean = accountId.startsWith("rss-")

/**
 * The mailbox a mail thread id names, or "" when [threadId] carries none (an
 * RSS thread, or an id the core did not mint). Mail ids are
 * `account#folder#key`, where the key is a UID or base64 and so never contains
 * "#" while a mailbox name can, which makes the folder everything between the
 * first and last separator — the same split the core's `parse_thread_id` does.
 *
 * The card's own folder has to come from here rather than from a `folder`
 * field, which the UI overwrites with a Kanban column id when a thread is
 * opened from a column.
 */
fun mailThreadIdFolder(threadId: String): String {
    if (threadIdIsRss(threadId)) return ""
    val first = threadId.indexOf('#')
    val last = threadId.lastIndexOf('#')
    if (first <= 0 || last <= first) return ""
    return threadId.substring(first + 1, last)
}

// Display names carrying recipient-list specials must be quoted (RFC 5322
// quoted-string), otherwise a "Doe, Jane <j@x>" entry splits into two bogus
// recipients everywhere the list is comma-parsed.
private const val DISPLAY_NAME_SPECIALS = ",;<>@\"\\"

private fun quoteDisplayName(name: String): String =
    if (name.any { it in DISPLAY_NAME_SPECIALS }) {
        "\"" + name.replace("\\", "\\\\").replace("\"", "\\\"") + "\""
    } else {
        name
    }

fun formatContactSuggestion(contact: ContactSuggestion): String {
    val name = contact.name.trim()
    val addr = contact.addr.trim()
    return if (name.isNotBlank() && !name.equals(addr, ignoreCase = true)) {
        "${quoteDisplayName(name)} <$addr>"
    } else {
        addr
    }
}

// Composer separators, not RFC header parsing. Spaces only separate bare emails;
// quoted display names and angle-bracket addresses remain intact.
private val bareRecipientEmailPattern = Regex("^[^\\s<>@,;\"\\\\]+@[^\\s<>@,;\"\\\\]+$")

internal fun isBareRecipientEmail(value: String): Boolean = bareRecipientEmailPattern.matches(value)

private fun recipientSeparatorIndices(value: String): List<Int> {
    var inQuotes = false
    var depth = 0
    var escaped = false
    var start = 0
    val indices = mutableListOf<Int>()
    value.forEachIndexed { index, ch ->
        // A malformed cell must not swallow the rest of a spreadsheet paste.
        if (ch in "\t\r\n") {
            indices.add(index)
            start = index + 1
            inQuotes = false
            depth = 0
            escaped = false
            return@forEachIndexed
        }
        if (inQuotes && escaped) {
            escaped = false
            return@forEachIndexed
        }
        when {
            ch == '\\' && inQuotes -> {
                escaped = true
            }

            ch == '"' -> {
                inQuotes = !inQuotes
            }

            ch == '<' && !inQuotes -> {
                depth++
            }

            ch == '>' && !inQuotes && depth > 0 -> {
                depth--
            }

            !inQuotes && depth == 0 -> {
                val space =
                    if (ch == ' ' && isBareRecipientEmail(value.substring(start, index).trim())) {
                        val rest = value.substring(index + 1).trimStart()
                        val next = rest.takeWhile { !it.isWhitespace() && it != ',' && it != ';' }
                        rest.isEmpty() || isBareRecipientEmail(next)
                    } else {
                        false
                    }
                if (ch == ',' || ch == ';' || space) {
                    indices.add(index)
                    start = index + 1
                }
            }
        }
    }
    return indices
}

fun lastRecipientSeparatorIndex(value: String): Int = recipientSeparatorIndices(value).lastOrNull() ?: -1

// Preserve untrimmed segments, including the active (possibly empty) tail.
fun splitRecipientEntries(value: String): List<String> {
    val parts = mutableListOf<String>()
    var start = 0
    recipientSeparatorIndices(value).forEach { index ->
        parts.add(value.substring(start, index))
        start = index + 1
    }
    parts.add(value.substring(start))
    return parts
}

fun normalizeRecipientInput(value: String): String {
    val parts = splitRecipientEntries(value)
    if (parts.size == 1) return value
    val completed = parts.dropLast(1).map { it.trim() }.filter { it.isNotEmpty() }
    val tail = parts.last().trimStart()
    return joinRecipientEntries(completed + tail)
}

// Used whenever chips are rebuilt, not just on paste: malformed entries must
// keep a hard boundary through focus changes, deletion and autocomplete.
fun joinRecipientEntries(entries: List<String>): String {
    val separator = if (entries.any { !recipientSeparatorIndices("$it,").contains(it.length) }) "\t" else ", "
    return entries.joinToString(separator)
}

internal val namedRecipientPattern = Regex("^.*<([^\\s<>@,;\"\\\\]+@[^\\s<>@,;\"\\\\]+)>$")

/**
 * A rule's From or To with each `Name <address>` as its address alone, and the
 * parts of a name written `Lee, Ann <ann@x>` gone: a rule matches any one of
 * its comma-separated values, so `Lee` would take everyone with it in their name.
 */
fun ruleAddresses(value: String): String {
    val kept = mutableListOf<String>()
    var changed = false
    val parts = splitRecipientEntries(value)
    parts.forEachIndexed { index, part ->
        val entry = part.trim()
        val address = namedRecipientPattern.find(entry)?.groupValues?.get(1)
        if (address != null) {
            changed = true
            while (kept.isNotEmpty() && '@' !in kept.last()) kept.removeAt(kept.lastIndex)
            kept.add(address)
        } else if (index == parts.lastIndex) {
            // Still being typed: a space after a word stays.
            kept.add(part.trimStart())
        } else if (entry.isNotEmpty()) {
            kept.add(entry)
        }
    }
    return if (changed) joinRecipientEntries(kept) else value
}

fun replaceRecipientTail(
    value: String,
    contact: ContactSuggestion,
): String {
    val completed = splitRecipientEntries(value).dropLast(1).map { it.trim() }.filter { it.isNotEmpty() }
    return joinRecipientEntries(completed + formatContactSuggestion(contact) + "")
}

fun recipientTail(value: String): String {
    val index = lastRecipientSeparatorIndex(value)
    return (if (index < 0) value else value.substring(index + 1)).trim()
}

fun accountSendIdentities(account: AccountSummary): List<SendIdentity> {
    val primary =
        SendIdentity(
            accountId = account.id,
            email = account.email,
            name = account.senderName,
        )
    val aliases =
        account.aliases.map { alias ->
            SendIdentity(
                accountId = account.id,
                email = alias.email,
                name = alias.name.ifBlank { account.senderName },
            )
        }
    return (listOf(primary) + aliases).filter { it.email.isNotBlank() }
}

fun ownAddressList(accounts: List<AccountSummary>): List<String> =
    accounts
        .flatMap { account -> listOf(account.email) + account.aliases.map { it.email } }
        .map { it.trim().lowercase() }
        .filter { it.isNotBlank() }
        .distinct()

fun formatSendIdentity(identity: SendIdentity): String =
    if (identity.name.isNotBlank()) {
        "${identity.name} <${identity.email}>"
    } else {
        identity.email
    }

/** The address new mail from [account] starts with: the alias set as its default
 * From, while it is still one. "" stands for the primary. */
fun defaultSenderFrom(account: AccountSummary?): String {
    val from =
        account
            ?.composeDefaults
            ?.from
            .orEmpty()
            .trim()
    if (account == null || from.isEmpty() || from.equals(account.email, ignoreCase = true)) return ""
    return account.aliases
        .firstOrNull { it.email.trim().equals(from, ignoreCase = true) }
        ?.email
        .orEmpty()
}

/** Prefer an exact To/Cc identity, then a unique identity sharing a recipient's
 * domain. Ambiguous or missing matches fall back to the account's default From.
 * "" stands for the primary. */
fun detectReplyFromIdentity(
    message: MessageBody,
    account: AccountSummary,
): String {
    val recipients =
        splitAddressList(listOf(message.to, message.cc).filter { it.isNotBlank() }.joinToString(", "))
            .map { bareAddress(it).lowercase() }
            .filter { it.isNotBlank() }
            .toSet()
    val identities = accountSendIdentities(account)
    val exactMatch =
        identities.firstOrNull { identity ->
            recipients.contains(identity.email.trim().lowercase())
        }
    val match =
        exactMatch ?: run {
            fun domain(email: String): String {
                val at = email.lastIndexOf('@')
                return if (at > 0) email.substring(at + 1).trim().lowercase() else ""
            }
            val domains = recipients.map(::domain).filter { it.isNotBlank() }.toSet()
            identities
                .filter { domain(it.email.trim()) in domains }
                .distinctBy { it.email.trim().lowercase() }
                .singleOrNull()
        } ?: return defaultSenderFrom(account)
    return if (match.email.equals(account.email, ignoreCase = true)) "" else match.email
}

/** The send-as address for a copy of a message ("edit as new"): the identity
 * the original was sent from, when it is one of [account]'s; otherwise its
 * default From. Like [detectReplyFromIdentity], "" stands for the primary. */
fun detectSenderFromIdentity(
    message: MessageBody,
    account: AccountSummary,
): String {
    val sender = bareAddress(message.fromAddr).trim().lowercase()
    val match =
        accountSendIdentities(account).firstOrNull { it.email.trim().lowercase() == sender }
            ?: return defaultSenderFrom(account)
    return if (match.email.equals(account.email, ignoreCase = true)) "" else match.email
}

fun forwardedSubject(subject: String): String {
    val trimmed = subject.trim()
    return when {
        trimmed.isBlank() -> "Fwd: (no subject)"
        trimmed.startsWith("Fwd:", ignoreCase = true) || trimmed.startsWith("Fw:", ignoreCase = true) -> trimmed
        else -> "Fwd: $trimmed"
    }
}

// Separates the user's own text from the quoted original in a forward draft.
// Both body variants carry it, and the send path locates the quote by it.
const val FORWARD_QUOTE_MARKER = "---------- Forwarded message ---------"

// Wrapper the HTML quote block opens with. Matches the desktop composer's markup
// so a forward looks the same whichever client wrote it, and lets a reopened
// draft find where its quote begins.
private const val FORWARD_HTML_OPEN = "<p><br></p><div class=\"meron-forwarded-message\">"

// `bodyHtml` is prepared for the reader by the core: it is wrapped in a complete
// document and gets a CSP plus reader-only image styles injected into its head.
// A forward must carry the message content, not those presentation/security
// additions. Preserve original head styles because many HTML mails rely on them,
// then return a fragment that can safely sit inside the forward quote.
private val READER_CHARSET_META = Regex("""(?is)<meta\s+charset="utf-8"\s*/?>""")
private val READER_CSP_META =
    Regex("""(?is)<meta\s+http-equiv="Content-Security-Policy"\s+content="[^"]*"\s*/?>""")
private val READER_IMAGE_STYLE =
    Regex(
        """(?is)<style>\s*img,video\{max-width:100%;height:auto\}\s*img\{cursor:zoom-in\}\s*</style>""",
    )
private val HTML_HEAD = Regex("""(?is)<head\b[^>]*>(.*?)</head\s*>""")
private val HTML_BODY = Regex("""(?is)<body\b[^>]*>(.*?)</body\s*>""")
private val HTML_STYLE = Regex("""(?is)<style\b[^>]*>.*?</style\s*>""")

private fun forwardableHtmlSource(html: String): String {
    val cleaned =
        html
            .replace(READER_CHARSET_META, "")
            .replace(READER_CSP_META, "")
            .replace(READER_IMAGE_STYLE, "")
    val body = HTML_BODY.find(cleaned)?.groupValues?.get(1) ?: return cleaned
    val styles =
        HTML_HEAD
            .find(cleaned)
            ?.groupValues
            ?.get(1)
            ?.let { head -> HTML_STYLE.findAll(head).joinToString("") { it.value } }
            .orEmpty()
    return styles + body
}

fun forwardedPlainBody(
    message: MessageBody,
    dateLabel: String = "",
): String {
    val headers =
        listOf(
            FORWARD_QUOTE_MARKER,
            headerLine("From", message.from.ifBlank { message.fromAddr }),
            headerLine("Date", dateLabel),
            headerLine("Subject", message.subject.ifBlank { "(no subject)" }),
            headerLine("To", message.to),
            headerLine("Cc", message.cc),
        ).filter { it.isNotBlank() }
    return "\n\n${headers.joinToString("\n")}\n\n${message.body}"
}

internal fun escapeHtml(text: String): String =
    text
        .replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace("\"", "&quot;")

// Plain text as HTML paragraphs: blank-line-separated blocks become <p>, single
// newlines become <br>. Mirrors the desktop composer so both clients quote a
// text-only original the same way.
fun plainTextToHtml(text: String): String {
    if (text.isBlank()) return ""
    return text
        .split(Regex("\n{2,}"))
        .joinToString("") { paragraph ->
            "<p>" + paragraph.split("\n").joinToString("<br>") { escapeHtml(it) } + "</p>"
        }
}

// An image the forwarded HTML shows inline. The reader rewrote the original's
// `cid:` refs to `/media/<key>` for local display, so forwarding that HTML as-is
// would point the recipient at this device's media paths: each one has to go
// back out as a `cid:` part with its bytes attached.
data class ForwardInlineImage(
    val attachment: MessageAttachment,
    val inlineId: String,
)

fun forwardInlineImages(message: MessageBody): List<ForwardInlineImage> =
    message.attachments
        .filter { it.key.trim().isNotBlank() && message.bodyHtml.contains("/media/${it.key.trim()}") }
        .mapIndexed { index, attachment ->
            ForwardInlineImage(attachment, "meron-forward-$index@meron")
        }

fun rewriteMediaRefsToCid(
    html: String,
    images: List<ForwardInlineImage>,
): String =
    images.fold(html) { acc, image ->
        acc.replace("/media/${image.attachment.key.trim()}", "cid:${image.inlineId}")
    }

private fun rewriteForwardMediaRefs(
    html: String,
    allImages: List<ForwardInlineImage>,
    availableImages: List<ForwardInlineImage>,
): String =
    allImages.fold(rewriteMediaRefsToCid(html, availableImages)) { acc, image ->
        // Never expose this device's cache paths to the recipient when an
        // inline part could not be read and therefore could not be rebuilt.
        acc.replace("/media/${image.attachment.key.trim()}", "")
    }

fun forwardedHtmlBody(
    message: MessageBody,
    dateLabel: String = "",
    inlineImages: List<ForwardInlineImage> = emptyList(),
): String {
    val quoted = message.bodyHtml.takeIf { it.isNotBlank() }?.let(::forwardableHtmlSource) ?: plainTextToHtml(message.body)
    if (quoted.isBlank()) return ""
    val rows =
        listOf(
            "From" to message.from.ifBlank { message.fromAddr },
            "Date" to dateLabel,
            "Subject" to message.subject.ifBlank { "(no subject)" },
            "To" to message.to,
            "Cc" to message.cc,
        ).filter { it.second.isNotBlank() }
    val header =
        rows.joinToString("") { (label, value) ->
            "<div><strong>${escapeHtml(label)}:</strong> ${escapeHtml(value.trim())}</div>"
        }
    val body = rewriteForwardMediaRefs(quoted, forwardInlineImages(message), inlineImages)
    return "$FORWARD_HTML_OPEN<p>$FORWARD_QUOTE_MARKER</p>$header<br>$body</div>"
}

// Assemble the HTML alternative for a forward or a quoted reply at send time.
// The mobile composer only edits plain text, so the user's own words live above
// the quote marker in `body` (the forward header, or a reply's attribution
// line); they are converted to HTML and prepended to the quote block. Returns ""
// when the marker is gone (the user deleted or rewrote the quote): there is then
// no reliable boundary between their text and the quote, and sending plain-only
// beats sending a body that no longer matches what they typed.
fun forwardHtmlForSend(
    body: String,
    forwardedHtml: String,
    marker: String = FORWARD_QUOTE_MARKER,
): String {
    if (forwardedHtml.isBlank() || marker.isBlank()) return ""
    val at = body.indexOf(marker)
    if (at < 0) return ""
    return plainTextToHtml(body.substring(0, at).trim()) + forwardedHtml
}

// The line over a quoted reply: "On <date>, Jane <jane@example.com> wrote:", as
// the desktop composer writes it. It doubles as the reply's quote marker (see
// [forwardHtmlForSend]).
fun replyQuoteAttribution(
    message: MessageBody,
    dateLabel: String,
): String {
    val name = message.from.trim()
    val addr = message.fromAddr.trim()
    val sender =
        when {
            addr.isBlank() -> name
            name.isBlank() || name.equals(addr, ignoreCase = true) -> addr
            else -> "$name <$addr>"
        }
    return "On $dateLabel, $sender wrote:"
}

// The elements the core marks as a message's quoted tail (see quote.rs).
private const val HTML_QUOTE_MARK = "data-meron-quote"
private val HTML_TAG = Regex("""<(/?)([a-zA-Z][^\s/>]*)((?:[^>"']|"[^"]*"|'[^']*')*)>""")
private val HTML_VOID_TAGS = setOf("area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr")
private val HTML_VISIBLE = Regex("""(?i)<img\b|[^\s\u00a0]""")

/** [html] without the elements the core marked as its quoted tail. The core
 *  serializes what it marks, so every element is closed and every attribute
 *  quoted. */
private fun withoutMarkedQuote(html: String): String {
    val kept = StringBuilder()
    var from = 0
    // The marked element being dropped, and how many of its name are open inside it.
    var dropping = ""
    var depth = 0
    for (tag in HTML_TAG.findAll(html)) {
        val name = tag.groupValues[2].lowercase()
        val closing = tag.groupValues[1].isNotEmpty()
        if (dropping.isNotEmpty()) {
            if (name != dropping) continue
            depth += if (closing) -1 else 1
            if (depth == 0) {
                dropping = ""
                from = tag.range.last + 1
            }
        } else if (!closing && tag.groupValues[3].contains(" $HTML_QUOTE_MARK=")) {
            kept.append(html, from, tag.range.first)
            from = tag.range.last + 1
            if (name !in HTML_VOID_TAGS) {
                dropping = name
                depth = 1
            }
        }
    }
    if (dropping.isEmpty()) kept.append(html, from, html.length)
    return kept.toString()
}

/** The message as it is quoted in a reply to it alone: without the earlier mail
 *  it quotes under its own text, so replies don't carry the thread along. Left
 *  whole where nothing else would remain. */
fun MessageBody.withoutQuotedTail(): MessageBody {
    val ownBody = bodyQuoteStart?.takeIf { it in 1 until body.length }?.let { body.substring(0, it).trimEnd() }.orEmpty()
    val ownHtml = if (bodyHtml.contains(HTML_QUOTE_MARK)) withoutMarkedQuote(bodyHtml) else bodyHtml
    val htmlRemains =
        (HTML_BODY.find(ownHtml)?.groupValues?.get(1) ?: ownHtml)
            .replace("&nbsp;", " ")
            .replace(HTML_TAG) { if (it.groupValues[2].equals("img", ignoreCase = true)) it.value else "" }
            .contains(HTML_VISIBLE)
    return copy(
        body = ownBody.ifBlank { body },
        bodyHtml = if (htmlRemains) ownHtml else bodyHtml,
        bodyQuoteStart = if (ownBody.isBlank()) bodyQuoteStart else null,
    )
}

// Whether a reply to this message has anything to quote.
fun hasReplyQuote(message: MessageBody): Boolean = message.body.isNotBlank() || message.bodyHtml.isNotBlank()

// The original quoted under a reply, for the plain body the composer edits:
// the attribution line, then every line of the original `> `-prefixed. Starts
// with the blank line the user writes above it, like [forwardedPlainBody].
fun replyQuotedPlainBody(
    message: MessageBody,
    dateLabel: String,
): String {
    val quoted =
        message.body
            .trimEnd()
            .split("\n")
            .joinToString("\n") { line -> if (line.isEmpty()) ">" else "> $line" }
    return "\n\n${replyQuoteAttribution(message, dateLabel)}\n$quoted"
}

// The same quote for the HTML alternative, in a `<blockquote type="cite">` — the
// shape the conversation view folds in our own sent replies. Only an HTML
// original gets one: a text-only mail stays a text-only reply.
fun replyQuotedHtmlBody(
    message: MessageBody,
    dateLabel: String,
    inlineImages: List<ForwardInlineImage> = emptyList(),
): String {
    if (message.bodyHtml.isBlank()) return ""
    val quoted = rewriteForwardMediaRefs(forwardableHtmlSource(message.bodyHtml), forwardInlineImages(message), inlineImages)
    return "<p>${escapeHtml(replyQuoteAttribution(message, dateLabel))}</p><blockquote type=\"cite\">$quoted</blockquote>"
}

// Recover the quote block from a saved forward draft's HTML, so reopening one and
// sending it keeps the rich original instead of silently downgrading to plain.
fun forwardedHtmlQuote(bodyHtml: String): String {
    val source = forwardableHtmlSource(bodyHtml)
    val start = source.indexOf(FORWARD_HTML_OPEN)
    return if (start < 0) "" else source.substring(start)
}

fun forwardableAttachments(message: MessageBody): List<MessageAttachment> =
    message.attachments.filter { attachment ->
        val key = attachment.key.trim()
        key.isNotBlank() && attachment.url.isBlank() && !message.bodyHtml.contains("/media/$key")
    }

// Attachments to list (with a Save row) below the message body. Excludes
// attachments already rendered inline in bodyHtml, which would otherwise show
// up twice — once inline, once as a redundant row. Mail inlines images via
// cid: (rewritten to "/media/<key>"); feed items keep their original remote
// image URL in the html instead, so both references are checked.
fun standaloneAttachments(message: MessageBody): List<MessageAttachment> =
    message.attachments.filter { attachment ->
        val key = attachment.key.trim()
        val referencedByKey = key.isNotBlank() && message.bodyHtml.contains("/media/$key")
        val url = attachment.url.trim()
        val referencedByUrl = url.isNotBlank() && message.bodyHtml.contains(url)
        !referencedByKey && !referencedByUrl
    }

fun attachmentMediaRef(attachment: MessageAttachment): String {
    val key = attachment.key.trim()
    if (key.isNotBlank()) return "/media/$key"
    return attachment.url.trim()
}

/**
 * Every image in a thread, in reading order, for the swipeable gallery.
 *
 * [allowRemote] answers the remote-content policy per message (see
 * [RemoteContentPolicy]): an image the reader is holding back has no tile to be
 * opened from, and sliding onto it would fetch exactly what the policy blocks.
 */
fun buildThreadGalleryImages(
    messages: List<MessageBody>,
    allowRemote: (MessageBody) -> Boolean,
): List<ThreadGalleryImage> =
    messages.flatMap { message ->
        val remoteAllowed = allowRemote(message)
        message.attachments
            .filter { it.mimeType.startsWith("image/") && (remoteAllowed || isInlineMedia(it)) }
            .mapNotNull { attachment ->
                val ref = attachmentMediaRef(attachment)
                if (ref.isBlank()) {
                    null
                } else {
                    ThreadGalleryImage(
                        attachment = attachment,
                        ref = ref,
                        filename = attachment.filename.ifBlank { "Image" },
                        messageId = message.id,
                    )
                }
            }
    }

/** Thread-wide media for the shared-media panel, newest first. Gated by
 *  [allowRemote] the same way [buildThreadGalleryImages] is, so the two agree on
 *  what exists — `galleryIndex` points into that list. */
fun buildThreadMediaItems(
    messages: List<MessageBody>,
    allowRemote: (MessageBody) -> Boolean,
): List<ThreadMediaItem> {
    var imageIndex = 0
    val items =
        messages.flatMap { message ->
            val remoteAllowed = allowRemote(message)
            message.attachments.mapNotNull { attachment ->
                if (!remoteAllowed && !isInlineMedia(attachment)) return@mapNotNull null
                val mime = attachment.mimeType
                val type =
                    when {
                        mime.startsWith("image/") -> "image"
                        mime.startsWith("video/") -> "video"
                        else -> return@mapNotNull null
                    }
                val ref = attachmentMediaRef(attachment)
                if (ref.isBlank()) return@mapNotNull null
                val galleryIndex = if (type == "image") imageIndex++ else null
                ThreadMediaItem(
                    attachment = attachment,
                    ref = ref,
                    filename = attachment.filename.ifBlank { if (type == "image") "Image" else "Video" },
                    type = type,
                    galleryIndex = galleryIndex,
                )
            }
        }
    return items.asReversed()
}

fun attachmentToDraftAttachment(
    attachment: MessageAttachment,
    dataBase64: String,
): DraftAttachment =
    DraftAttachment(
        id = attachment.key.ifBlank { attachment.filename },
        displayName = attachment.filename,
        mimeType = attachment.mimeType.ifBlank { "application/octet-stream" },
        sizeBytes = attachment.sizeBytes,
        dataBase64 = dataBase64,
    )

fun inlineImageToDraftAttachment(
    image: ForwardInlineImage,
    dataBase64: String,
): DraftAttachment = attachmentToDraftAttachment(image.attachment, dataBase64).copy(inlineId = image.inlineId)

fun messageForwardDraft(
    message: MessageBody,
    attachments: List<DraftAttachment> = emptyList(),
    dateLabel: String = "",
    inlineImages: List<ForwardInlineImage> = emptyList(),
): ComposeDraft =
    ComposeDraft(
        to = "",
        cc = "",
        bcc = "",
        subject = forwardedSubject(message.subject),
        body = forwardedPlainBody(message, dateLabel),
        attachments = attachments,
        // Only quote HTML when the original had an HTML part; a text-only mail
        // stays a text-only forward rather than gaining a synthesized one.
        html = if (message.bodyHtml.isBlank()) "" else forwardedHtmlBody(message, dateLabel, inlineImages),
    )

fun messageEditAsNewDraft(
    message: MessageBody,
    attachments: List<DraftAttachment> = emptyList(),
): ComposeDraft =
    ComposeDraft(
        to = message.to,
        cc = message.cc,
        bcc = message.bcc,
        subject = message.subject,
        body = message.body,
        attachments = attachments,
    )

private fun headerLine(
    label: String,
    value: String,
): String {
    val trimmed = value.trim()
    return if (trimmed.isBlank()) "" else "$label: $trimmed"
}

/** The To/Cc a reply to this message gets, as the core decided them (see
 * meron-core/src/reply.rs): the sender is addressed, and nobody is copied unless
 * it follows up mail of ours that went to others only by Cc. `replyAll` picks
 * the form that also copies the other original recipients, To and Cc alike.
 *
 * A message with no `reply` of its own carries nothing to decide from — a local
 * send bubble, or a row shaped before the core sent the field. Addressing its
 * sender is all that can be said. */
fun buildReplyRecipients(
    message: MessageBody,
    replyAll: Boolean = false,
): ReplyRecipients {
    val reply = message.reply ?: return ReplyRecipients(to = message.fromAddr.ifBlank { message.from }, cc = "")
    return if (replyAll) {
        ReplyRecipients(to = reply.allTo, cc = reply.allCc)
    } else {
        ReplyRecipients(to = reply.to, cc = reply.cc)
    }
}

/** Whether replying to all would reach anyone a plain reply does not — the
 * message carries other recipients besides us and the sender. False makes the
 * two actions identical, and the menus hide the reply-all item rather than
 * offering a second way to do the same thing. */
fun replyAllAddsRecipients(message: MessageBody): Boolean = message.reply?.allAddsRecipients == true

/** Only the double quote opens a quoted string (RFC 5322): an apostrophe is an
 * ordinary character in a name like O'Connor, and treating it as a delimiter
 * swallows every recipient after it. */
fun splitAddressList(
    value: String,
    allowSemicolon: Boolean = false,
): List<String> {
    val entries = mutableListOf<String>()
    var quoted = false
    var escaped = false
    var angleDepth = 0
    var start = 0
    value.forEachIndexed { index, ch ->
        when {
            quoted -> {
                when {
                    escaped -> escaped = false
                    ch == '\\' -> escaped = true
                    ch == '"' -> quoted = false
                }
            }

            ch == '"' -> {
                quoted = true
            }

            ch == '<' -> {
                angleDepth += 1
            }

            ch == '>' && angleDepth > 0 -> {
                angleDepth -= 1
            }

            (ch == ',' || (allowSemicolon && ch == ';')) && angleDepth == 0 -> {
                value
                    .substring(start, index)
                    .trim()
                    .takeIf { it.isNotBlank() }
                    ?.let { entries += it }
                start = index + 1
            }
        }
    }
    value
        .substring(start)
        .trim()
        .takeIf { it.isNotBlank() }
        ?.let { entries += it }
    return entries
}

// A display name as the core stores it (`"Jane \"JJ\" Smith"`) back to its
// text: the quotes come off and quoted-pair escapes are undone.
fun unquoteDisplayName(raw: String): String {
    val name = raw.trim()
    if (name.length < 2 || !name.startsWith('"') || !name.endsWith('"')) return name.trim('"')
    return name.substring(1, name.length - 1).replace(Regex("""\\(.)"""), "$1").trim()
}

// Recipient summary for an outgoing bubble header ("to nonbili/meron, Comment").
// Display name when the address carries one, otherwise the local part. To and Cc
// are merged and de-duplicated: an outgoing reply and an outgoing forward can
// carry the same subject and the same text, so who received it is what tells
// them apart. Mirrors the desktop bubble header.
fun formatRecipientSummary(vararg lists: String): String {
    val seen = mutableSetOf<String>()
    val names = mutableListOf<String>()
    for (list in lists) {
        for (entry in splitAddressList(list)) {
            val address = bareAddress(entry)
            val key = address.lowercase()
            if (key.isBlank() || !seen.add(key)) continue
            val displayName =
                unquoteDisplayName(entry.substringBefore('<', missingDelimiterValue = ""))
                    .trim('\'')
                    .trim()
            names += displayName.ifBlank { address.substringBefore('@') }
        }
    }
    return names.joinToString(", ")
}

fun bareAddress(value: String): String {
    val trimmed = value.trim()
    val insideAngles =
        trimmed
            .substringAfter('<', missingDelimiterValue = "")
            .substringBefore('>')
            .trim()
    return insideAngles.ifBlank { trimmed }.trim().trim('"', '\'')
}
