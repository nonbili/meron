package jp.nonbili.meron.shared

import jp.nonbili.meron.shared.protocol.Account
import jp.nonbili.meron.shared.protocol.AccountProxy
import jp.nonbili.meron.shared.protocol.BackupExport
import jp.nonbili.meron.shared.protocol.BackupImport
import jp.nonbili.meron.shared.protocol.BuiltSearch
import jp.nonbili.meron.shared.protocol.CertificateProbe
import jp.nonbili.meron.shared.protocol.ChatWallpaper
import jp.nonbili.meron.shared.protocol.Contact
import jp.nonbili.meron.shared.protocol.DiscoveredMailSettings
import jp.nonbili.meron.shared.protocol.EventDetails
import jp.nonbili.meron.shared.protocol.FolderCount
import jp.nonbili.meron.shared.protocol.FolderItem
import jp.nonbili.meron.shared.protocol.GuestSender
import jp.nonbili.meron.shared.protocol.MessageReply
import jp.nonbili.meron.shared.protocol.RuleCount
import jp.nonbili.meron.shared.protocol.RuleList
import jp.nonbili.meron.shared.protocol.RuleSource
import jp.nonbili.meron.shared.protocol.ScheduledItem
import jp.nonbili.meron.shared.protocol.StarredItem
import jp.nonbili.meron.shared.protocol.TaskItem
import jp.nonbili.meron.shared.protocol.TaskListItem
import jp.nonbili.meron.shared.protocol.ThreadCard
import jp.nonbili.meron.shared.protocol.ThreadMessage
import jp.nonbili.meron.shared.protocol.booleanField
import jp.nonbili.meron.shared.protocol.decodeItems
import jp.nonbili.meron.shared.protocol.decodeProtocol
import jp.nonbili.meron.shared.protocol.decodeProtocolList
import jp.nonbili.meron.shared.protocol.longField
import jp.nonbili.meron.shared.protocol.protocolResponse
import jp.nonbili.meron.shared.protocol.stringField
import jp.nonbili.meron.shared.protocol.wireName
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import jp.nonbili.meron.shared.protocol.BodyLink as ProtocolBodyLink
import jp.nonbili.meron.shared.protocol.CalendarItem as ProtocolCalendarItem
import jp.nonbili.meron.shared.protocol.MessageCrypto as ProtocolCrypto
import jp.nonbili.meron.shared.protocol.MessageInvite as ProtocolInvite
import jp.nonbili.meron.shared.protocol.Rule as ProtocolRule
import jp.nonbili.meron.shared.protocol.RuleStatus as ProtocolRuleStatus
import jp.nonbili.meron.shared.protocol.ScheduledContent as ProtocolScheduledContent

// The core reports failures as a {"error":{"message":...}} JSON payload rather
// than throwing, so a raw invoke "succeeds" even when the action failed.

/** The error message from a core `{"error":{"message":...}}` payload, or null. */
fun coreErrorMessage(responseJson: String): String? =
    runCatching {
        val error = responseJson.jsonObjectEntries().firstOrNull { it.first == "error" }?.second
        error
            ?.jsonObjectEntries()
            ?.firstOrNull { it.first == "message" }
            ?.second
            ?.takeIf { it.startsWith('"') }
            ?.readJsonString(0)
            ?.value
    }.getOrNull()

/**
 * Throws when [responseJson] is a core error payload, so a caller's
 * runCatching/onFailure path runs instead of silently committing an optimistic
 * change the server rejected. Returns the response unchanged on success.
 */
fun requireCoreOk(responseJson: String): String {
    coreErrorMessage(responseJson)?.let { throw RuntimeException(it) }
    return responseJson
}

/**
 * [requireCoreOk] for a command that fans out across accounts, such as a unified
 * mark-all-read: it answers `"ok":false` with per-account `failures` instead of
 * an error payload when only some accounts failed, which must not read as done.
 */
fun requireCoreAllOk(responseJson: String): String {
    requireCoreOk(responseJson)
    if (responseJson.findJsonBooleanProperty("ok") == false) {
        val message =
            responseJson
                .findJsonArrayProperty("failures")
                ?.jsonArrayElements()
                ?.firstNotNullOfOrNull { it.findJsonStringProperty("message") }
        throw RuntimeException(message ?: "Some accounts could not be updated")
    }
    return responseJson
}

/**
 * True when a core failure message says the mail server rejected our OAuth
 * credentials — the shapes meron-core produces for an expired/revoked access
 * token: "oauth login failed: ... [AUTHENTICATIONFAILED] Invalid credentials"
 * from IMAP XOAUTH2, and "smtp auth: ..." from an SMTP AUTH rejection. Used to
 * decide whether re-minting a host-managed Google token and retrying once is
 * worthwhile.
 */
fun isOAuthLoginFailure(message: String?): Boolean {
    val normalized = message?.lowercase() ?: return false
    return "oauth login failed" in normalized ||
        "authenticationfailed" in normalized ||
        "invalid credentials" in normalized ||
        "smtp auth" in normalized
}

/** Whether [message] is the core refusing a Gmail sign-in to another Google
 *  account than the mailbox being reconnected, or to one Google did not name
 *  (`mobile_oauth_account_email` in meron-core). */
fun isWrongGoogleAccountFailure(message: String?): Boolean {
    val text = message ?: return false
    return text.startsWith("Signed in to Google as ") || text.startsWith("Google did not say which account signed in")
}

data class ThreadActionLocation(
    val threadId: String = "",
    val folder: String = "",
    val permanent: Boolean = false,
    /** An archive that had nothing to move: the thread was already archived. */
    val alreadyArchived: Boolean = false,
    /** The folder the messages left (an archive in place: the Inbox). */
    val sourceFolder: String = "",
)

fun parseThreadActionLocationResponse(responseJson: String): ThreadActionLocation =
    ThreadActionLocation(
        threadId = responseJson.findJsonStringProperty("thread_id", topLevelOnly = true).orEmpty(),
        folder = responseJson.findJsonStringProperty("folder", topLevelOnly = true) ?: responseJson.findJsonStringProperty("trash", topLevelOnly = true).orEmpty(),
        permanent = responseJson.findJsonBooleanProperty("permanent", topLevelOnly = true) ?: false,
        alreadyArchived = responseJson.findJsonBooleanProperty("already_archived", topLevelOnly = true) ?: false,
        sourceFolder = responseJson.findJsonStringProperty("source_folder", topLevelOnly = true).orEmpty(),
    )

fun parseAllocatedMessageId(responseJson: String): String = responseJson.findJsonStringProperty("message_id").orEmpty()

data class FolderUnreadChange(
    val accountId: String,
    val folderId: String,
    val unread: Int,
)

fun parseFolderUnreadChanges(responseJson: String): List<FolderUnreadChange> =
    decodeProtocolList<FolderCount>(responseJson, "folder_counts")
        .filter { it.accountId.isNotBlank() && it.folderId.isNotBlank() }
        .map { FolderUnreadChange(it.accountId, it.folderId, it.unread.coerceIn(0L, Int.MAX_VALUE.toLong()).toInt()) }

/** The id of the account a core reply about one account (`{"account":…}`)
 *  names, such as an OAuth sign-in's, or null when it names none. */
fun parseAccountResponseId(responseJson: String): String? =
    (protocolResponse(responseJson)?.get("account") as? JsonObject)
        ?.decodeProtocol<Account>()
        ?.id
        ?.takeIf { it.isNotBlank() }

fun parseAccountListResponse(responseJson: String): List<AccountSummary> =
    decodeProtocolList<Account>(responseJson, "accounts")
        .filter { it.id.isNotBlank() }
        .map(Account::toSummary)

/** An account as the core lists it, in the shape the mobile screens use. */
private fun Account.toSummary(): AccountSummary =
    AccountSummary(
        id = id,
        email = email,
        displayName = displayName,
        senderName = senderName,
        avatarUrl = avatarUrl,
        needsReconnect = needsReconnect ?: false,
        fromSync = fromSync,
        engine = engine.orEmpty(),
        provider = provider,
        authType = authType,
        username = username.orEmpty(),
        imapHost = imapHost,
        imapPort = imapPort,
        smtpHost = smtpHost,
        smtpPort = smtpPort,
        tls = tls,
        starttls = starttls ?: false,
        smtpTls = smtpTls ?: true,
        smtpStarttls = smtpStarttls ?: false,
        loadRemoteImages = loadRemoteImages,
        includedInUnified = includedInUnified,
        muted = muted,
        paused = paused,
        conversationHtml = conversationHtml,
        saveSentCopy = saveSentCopy,
        inviteCalendar = inviteCalendar,
        composeDefaults = composeDefaults,
        rssSyncIntervalMinutes = rssSyncIntervalMinutes?.toInt() ?: 60,
        rssRetentionLimit = rssRetentionLimit ?: 0,
        aliases =
            aliases
                .filter { it.email.isNotBlank() }
                .map { AccountAlias(email = it.email, name = it.name, sendVia = it.sendVia.orEmpty()) },
        proxy = proxy?.toSpec() ?: ProxySpec.followApp,
        // An account with several signatures carries them in a list, each with
        // its own html; the top-level html is its default one, which is all this
        // build edits.
        signature = signature?.let { SignatureSpec(mode = it.mode.name.lowercase(), html = it.html) } ?: SignatureSpec.followApp,
        chatWallpaperKind =
            when (chatWallpaper) {
                is ChatWallpaper.Preset -> "preset"
                is ChatWallpaper.Custom -> "custom"
                null -> ""
            },
        chatWallpaperPresetId = (chatWallpaper as? ChatWallpaper.Preset)?.presetId.orEmpty(),
        chatWallpaperUrl = (chatWallpaper as? ChatWallpaper.Custom)?.url.orEmpty(),
        color = color.orEmpty(),
    )

private fun AccountProxy.toSpec(): ProxySpec =
    when (this) {
        AccountProxy.Global -> ProxySpec.followApp
        AccountProxy.Direct -> ProxySpec(mode = "direct")
        is AccountProxy.Http -> ProxySpec("http", host, port, username, password)
        is AccountProxy.Socks5 -> ProxySpec("socks5", host, port, username, password)
    }

/** The app-wide proxy from an `app.proxyGet` response; missing means none. */
fun parseProxyResponse(responseJson: String): ProxySpec = parseProxySpec(responseJson.findJsonPropertyValue("proxy"), ProxySpec.off)

/**
 * Read a proxy object, falling back to [fallback] when it is absent or carries
 * a mode this build does not know. Accounts stored before proxy support have no
 * such object at all, which is why the fallback is the caller's business.
 */
private fun parseProxySpec(
    proxyJson: String?,
    fallback: ProxySpec,
): ProxySpec {
    val json = proxyJson?.takeIf { it.isNotBlank() && it != "null" } ?: return fallback
    val mode = json.findJsonStringProperty("mode").orEmpty()
    if (mode.isBlank()) return fallback
    return ProxySpec(
        mode = mode,
        host = json.findJsonStringProperty("host").orEmpty(),
        port = json.findJsonLongProperty("port")?.toInt() ?: 0,
        username = json.findJsonStringProperty("username").orEmpty(),
        password = json.findJsonStringProperty("password").orEmpty(),
    )
}

/** The `new_messages` detail a `mail.sync` or `rss.sync` response carries when
 *  the sync found arrivals worth notifying about, shaped like a
 *  `mail.newMessages` event's detail; null when it found none. */
fun parseSyncNewMessages(responseJson: String): String? = responseJson.findJsonObjectProperty("new_messages")

data class ScheduledMessage(
    val id: String,
    val accountId: String,
    val subject: String,
    val to: String,
    val sendAt: Long,
    val retryAt: Long,
    val status: String,
    val detail: String,
)

/** When the outbox is due next (null for never), as `scheduled.next` answers. */
@Serializable
data class ScheduledNext(
    @SerialName("next_at") val nextAt: Long? = null,
    @SerialName("due_accounts") val dueAccounts: List<String> = emptyList(),
)

internal fun parseScheduledNext(response: String): ScheduledNext = protocolResponse(requireCoreOk(response))?.decodeProtocol<ScheduledNext>() ?: ScheduledNext()

internal fun parseScheduledMessages(response: String): List<ScheduledMessage> =
    decodeProtocolList<ScheduledItem>(response, "items")
        .filter { it.id.isNotBlank() }
        .map {
            ScheduledMessage(
                id = it.id,
                accountId = it.account,
                subject = it.subject,
                to = it.to,
                sendAt = it.sendAt,
                retryAt = it.retryAt,
                status = it.status,
                detail = it.detail,
            )
        }

/** A scheduled message as the reader shows it: see `scheduled::readable` in the core. */
data class ScheduledContent(
    val from: String,
    val to: String,
    val cc: String,
    val bcc: String,
    val subject: String,
    val body: String,
    /** Ready for the HTML body view, or blank for a plain-text message. */
    val html: String,
    val attachments: List<ScheduledAttachment>,
)

data class ScheduledAttachment(
    val filename: String,
    val size: Long,
)

fun parseScheduledContent(response: String): ScheduledContent {
    val content = decodeProtocol<ProtocolScheduledContent>(protocolResponse(response)?.toString() ?: response)
    return ScheduledContent(
        from = content?.from.orEmpty(),
        to = content?.to.orEmpty(),
        cc = content?.cc.orEmpty(),
        bcc = content?.bcc.orEmpty(),
        subject = content?.subject.orEmpty(),
        body = content?.body.orEmpty(),
        html = content?.html.orEmpty(),
        attachments = content?.attachments.orEmpty().map { ScheduledAttachment(filename = it.filename, size = it.size) },
    )
}

fun parseFolderListResponse(responseJson: String): List<FolderSummary> =
    decodeProtocolList<FolderItem>(responseJson, "folders").mapNotNull { item ->
        val name = item.name.ifBlank { item.id }
        if (name.isBlank()) return@mapNotNull null
        FolderSummary(
            accountId = item.accountId,
            name = name,
            unread = item.unread.coerceIn(0L, Int.MAX_VALUE.toLong()).toInt(),
            role = item.role.ifBlank { "folder" },
            // A feed account's Inbox is "inbox" by name, and is shown by the
            // name the user gave it.
            displayName = item.displayName.ifBlank { name },
            delimiter = item.delimiter,
            notify = item.notify,
            notifyLive = item.notifyLive ?: false,
            specialUse = item.specialUse,
        )
    }

data class FolderDeleteResult(
    val removed: Set<String>,
    val warning: String?,
)

fun parseFolderDeleteResponse(responseJson: String): FolderDeleteResult {
    val removed =
        responseJson
            .findJsonArrayProperty("removed")
            ?.jsonArrayElements()
            ?.mapNotNull { item ->
                item
                    .takeIf { it.startsWith('"') }
                    ?.readJsonString(0)
                    ?.value
                    ?.takeIf { it.isNotBlank() }
            }?.toSet()
            .orEmpty()
    return FolderDeleteResult(
        removed = removed,
        warning = responseJson.findJsonStringProperty("warning")?.takeIf { it.isNotBlank() },
    )
}

/** Every folder a rename moved, old name to new, the folder's subtree included. */
fun parseFolderRenameResponse(responseJson: String): Map<String, String> =
    responseJson
        .findJsonArrayProperty("renamed")
        ?.jsonArrayElements()
        ?.mapNotNull { pair ->
            val names =
                pair.jsonArrayElements().mapNotNull { item ->
                    item.takeIf { it.startsWith('"') }?.readJsonString(0)?.value
                }
            val from = names.getOrNull(0)?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
            val to = names.getOrNull(1)?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
            from to to
        }?.toMap()
        .orEmpty()

fun parseContactSuggestResponse(responseJson: String): List<ContactSuggestion> =
    decodeProtocolList<Contact>(responseJson, "contacts")
        .filter { it.addr.isNotBlank() }
        .map { ContactSuggestion(name = it.name, addr = it.addr) }

data class DiscoveredAccountSettings(
    val imapHost: String,
    val imapPort: Int,
    val smtpHost: String,
    val smtpPort: Int,
    val username: String,
    val providerName: String,
    val source: String,
    val appPasswordProvider: String,
    val appPasswordUrl: String,
    /** The provider's sign-in ("gmail", "outlook") to use instead of a password. */
    val signIn: String = "",
    /** How each server is spoken to ("tls", "starttls"), when the core knows it. */
    val imapSecurity: String = "",
    val smtpSecurity: String = "",
)

fun parseAutodiscoverResponse(responseJson: String): DiscoveredAccountSettings {
    val settings = protocolResponse(responseJson)?.decodeProtocol<DiscoveredMailSettings>() ?: DiscoveredMailSettings()
    return DiscoveredAccountSettings(
        imapHost = settings.imapHost,
        imapPort = settings.imapPort.takeIf { it > 0 } ?: 993,
        smtpHost = settings.smtpHost,
        smtpPort = settings.smtpPort.takeIf { it > 0 } ?: 465,
        username = settings.username,
        providerName = settings.providerName.orEmpty(),
        source = settings.source,
        appPasswordProvider = settings.appPasswordHint?.provider.orEmpty(),
        appPasswordUrl = settings.appPasswordHint?.url.orEmpty(),
        signIn = settings.signIn?.let { wireName(it) }.orEmpty(),
        imapSecurity = settings.imapSecurity?.let { wireName(it) }.orEmpty(),
        smtpSecurity = settings.smtpSecurity?.let { wireName(it) }.orEmpty(),
    )
}

/**
 * A server certificate the user is asked to trust. [fingerprint] is the hex
 * SHA-256 of the certificate, and the value pinned when they accept.
 */
data class ServerCertificate(
    val fingerprint: String,
    val subject: String,
    val issuer: String,
    val notBefore: String,
    val notAfter: String,
    val selfSigned: Boolean,
)

fun parseProbeCertResponse(responseJson: String): ServerCertificate? {
    val cert = protocolResponse(responseJson)?.decodeProtocol<CertificateProbe>()?.certificate ?: return null
    if (cert.fingerprint.isBlank()) return null
    return ServerCertificate(
        fingerprint = cert.fingerprint,
        subject = cert.subject,
        issuer = cert.issuer,
        notBefore = cert.notBefore,
        notAfter = cert.notAfter,
        selfSigned = cert.selfSigned,
    )
}

data class ThreadListPage(
    val threads: List<ThreadSummary>,
    val nextCursor: String,
    val folderUnread: Int? = null,
    val folderSynced: Boolean? = null,
    // The live server search failed, so these are only locally cached matches.
    val searchIncomplete: Boolean = false,
    // (account, folder) pairs: a custom view can name several of one account.
    val unsyncedFolders: List<Pair<String, String>> = emptyList(),
)

fun parseThreadListPage(responseJson: String): ThreadListPage {
    val response = protocolResponse(responseJson) ?: JsonObject(emptyMap())
    val threads =
        response
            .decodeItems<ThreadCard>("threads")
            .filter { it.id.isNotBlank() }
            .map(ThreadCard::toSummary)
    return ThreadListPage(
        // Thread ids key the LazyColumn items; a duplicate id in one core
        // response (e.g. unified or search listings) would crash composition.
        threads = threads.distinctBy { it.id },
        nextCursor = response.stringField("next_cursor").orEmpty(),
        folderUnread = response.longField("folder_unread")?.toInt(),
        folderSynced = response.booleanField("folder_synced"),
        searchIncomplete = response.booleanField("search_incomplete") == true,
        unsyncedFolders =
            (response["unsynced_folders"] as? JsonArray)
                .orEmpty()
                .mapNotNull { item ->
                    val folder = item as? JsonObject ?: return@mapNotNull null
                    val account = folder.stringField("account_id") ?: return@mapNotNull null
                    account to (folder.stringField("folder_id") ?: return@mapNotNull null)
                },
    )
}

private fun ThreadCard.toSummary(): ThreadSummary =
    ThreadSummary(
        id = id,
        accountId = accountId,
        folder = folderId,
        folderRole = folderRole ?: "folder",
        subject = subject,
        // The envelope carries an empty from_name when the sender has no
        // display name, so fall through to the address rather than leaving the
        // label empty for the row to fill in.
        sender = fromName.ifBlank { fromAddr },
        senderAddr = fromAddr,
        preview = preview,
        unread = unread,
        unreadCount = unreadCount.coerceIn(0L, Int.MAX_VALUE.toLong()).toInt(),
        messageCount = (messageCount ?: 0L).coerceIn(0L, Int.MAX_VALUE.toLong()).toInt(),
        senders = senders.map { if (it.me) "" else it.name },
        sendersTruncated = sendersTruncated,
        starred = starred,
        tags = tags,
        muted = muted == true,
        hasStarredItems = hasStarredItems == true,
        hasDraft = hasDraft,
        hasAttachments = hasAttachments,
        files =
            files
                .filter { it.filename.isNotBlank() }
                .map { MessageAttachment(filename = it.filename, mimeType = it.mime) },
        dateEpochSeconds = date,
        feedUrl = feedUrl.orEmpty(),
        allFeeds = allFeeds == true,
    )

fun parseThreadListResponse(responseJson: String): List<ThreadSummary> = parseThreadListPage(responseJson).threads

/** Contact history uses the mailbox card shape and an opaque paging cursor. */
fun parseContactThreadsPage(responseJson: String): ThreadListPage = parseThreadListPage(responseJson)

data class ThreadReadPage(
    val messages: List<MessageBody>,
    val nextCursor: String,
    /** New mail in the conversation raises no notification. */
    val muted: Boolean = false,
)

data class StarredItemsPage(
    val items: List<StarredItemSummary>,
    val nextCursor: String,
)

fun parseStarredItemsPage(responseJson: String): StarredItemsPage {
    val response = protocolResponse(responseJson) ?: JsonObject(emptyMap())
    val items =
        (response["items"] as? JsonArray)
            .orEmpty()
            .filterIsInstance<JsonObject>()
            .mapNotNull { row ->
                val item = row.decodeProtocol<StarredItem>() ?: return@mapNotNull null
                if (item.id.isBlank() || item.threadId.isBlank()) return@mapNotNull null
                // Older responses used folder, from and date_epoch_seconds.
                StarredItemSummary(
                    id = item.id,
                    threadId = item.threadId,
                    accountId = item.accountId,
                    folder = if ("folder_id" in row) item.folderId else row.stringField("folder").orEmpty(),
                    folderRole = item.folderRole ?: "folder",
                    subject = item.subject,
                    sender = item.fromName.ifBlank { item.fromAddr }.ifBlank { row.stringField("from").orEmpty() },
                    senderAddr = item.fromAddr,
                    preview = item.preview,
                    unread = item.unread,
                    dateEpochSeconds = if ("date" in row) item.date else row.longField("date_epoch_seconds") ?: 0,
                )
            }.distinctBy { it.id }
    return StarredItemsPage(items, response.stringField("next_cursor").orEmpty())
}

fun parseStarredItemsResponse(responseJson: String): List<StarredItemSummary> = parseStarredItemsPage(responseJson).items

fun parseThreadReadPage(responseJson: String): ThreadReadPage {
    val response =
        protocolResponse(responseJson)
            ?: return ThreadReadPage(messages = emptyList(), nextCursor = "")
    val read = response.decodeItems<ThreadMessage>("messages").filter { it.id.isNotBlank() }
    val messages = read.map(ThreadMessage::toBody)
    return ThreadReadPage(
        // Message ids key the conversation LazyColumn items; duplicates crash.
        messages = messages.distinctBy { it.id },
        nextCursor = response.stringField("next_cursor").orEmpty(),
        muted = read.any { it.muted == true },
    )
}

fun ThreadMessage.toBody(): MessageBody =
    MessageBody(
        id = id,
        folderId = folderId,
        folderRole = folderRole.orEmpty(),
        from = fromName.ifBlank { fromAddr },
        to = to,
        cc = cc,
        bcc = bcc,
        subject = subject,
        body = body,
        bodyHtml = bodyHtml,
        draftSign = draftSign,
        draftForwards = draftForwards,
        forwarded = forwarded == true,
        crypto = crypto?.toMessageCrypto(),
        mediaMissing = (mediaMissing ?: 0L).coerceIn(0L, Int.MAX_VALUE.toLong()).toInt(),
        bodyQuoteStart = bodyQuoteStart?.takeIf { it in 0..Int.MAX_VALUE }?.toInt(),
        bodyLinks = bodyLinks.mapNotNull { it.toBodyLink(body) },
        dateEpochSeconds = date,
        fromAddr = fromAddr,
        replyTo = replyTo,
        messageId = messageId,
        inReplyTo = inReplyTo,
        references = references,
        unread = unread,
        outgoing = outgoing,
        starred = starred,
        hasAttachments = hasAttachments,
        verificationCode = verificationCode.orEmpty(),
        bodyMissing = bodyMissing,
        bodyLoading = bodyLoading == true,
        link = link.orEmpty(),
        reply = reply,
        invite = invite?.toMessageInvite(),
        reactions = reactions,
        canReact = canReact == true,
        unreadMails = unreadMails,
        attachments =
            attachments.filter { it.filename.isNotBlank() }.map { attachment ->
                MessageAttachment(
                    filename = attachment.filename,
                    mimeType = attachment.mime,
                    sizeBytes = attachment.size,
                    key = attachment.key.orEmpty(),
                    url = attachment.url.orEmpty(),
                )
            },
    )

private fun ProtocolCrypto.toMessageCrypto(): MessageCrypto =
    MessageCrypto(
        encrypted = encrypted,
        signed = signed,
        trust = wireName(trust),
        signer = signer.orEmpty(),
        problem = problem?.let { wireName(it) }.orEmpty(),
        partial = partial,
        weakHash = weakHash,
        keyChanged = keyChanged,
        verifiedConflict = verifiedConflict,
    )

/** A link the core found, or null when its offsets do not fit [body]. */
private fun ProtocolBodyLink.toBodyLink(body: String): BodyLink? {
    if (start < 0 || start >= end || end > body.length) return null
    val start = start.toInt()
    val end = end.toInt()
    return BodyLink(start = start, end = end, href = href ?: body.substring(start, end), label = label)
}

/** A thread message's `invite` object, as the conversation's card reads it. */
private fun ProtocolInvite.toMessageInvite(): MessageInvite =
    MessageInvite(
        method = method,
        uid = uid,
        summary = summary,
        location = location,
        start = start,
        end = end,
        allDay = allDay,
        recurring = recurring,
        cancelled = cancelled,
        organizerName = organizer.name,
        organizerAddr = organizer.addr,
        attendees = attendees.map { InviteAttendee(name = it.name, addr = it.addr, partstat = it.partstat) },
        canRespond = canRespond,
        response = response,
        eventId = eventId,
        recurrenceId = recurrenceId,
    )

fun parseThreadReadResponse(responseJson: String): List<MessageBody> = parseThreadReadPage(responseJson).messages

fun parseOpmlExportResponse(responseJson: String): String = responseJson.findJsonStringProperty("opml").orEmpty()

/** How many articles a new account article limit removed. */
fun parseRetentionRemovedResponse(responseJson: String): Long = responseJson.findJsonLongProperty("removed") ?: 0

fun parseOpmlImportCountResponse(responseJson: String): Int = responseJson.findJsonLongProperty("imported")?.toInt() ?: 0

internal fun parseRssFeedSettingsResponse(response: String): RssFeedSettings =
    RssFeedSettings(
        titleAllowlist = response.findJsonStringProperty("title_allowlist").orEmpty(),
        titleBlocklist = response.findJsonStringProperty("title_blocklist").orEmpty(),
        fetchFullArticle = response.findJsonBooleanProperty("fetch_full_article") == true,
        retentionLimit = response.findJsonLongProperty("retention_limit"),
    )

/** The name a feed is now listed under: the new name, or its own title once restored. */
fun parseFeedRenameResponse(responseJson: String): String = responseJson.findJsonStringProperty("title").orEmpty()

/** The serialized backup document from `backup.export`, and what it lacks. */
fun parseBackupExportResponse(responseJson: String): BackupExport = protocolResponse(responseJson)?.decodeProtocol<BackupExport>() ?: BackupExport()

/**
 * What a restore did, or that the file is encrypted and needs a passphrase.
 * [needsPassphrase] is not an error: the host prompts and calls again.
 */
data class BackupImportResult(
    val needsPassphrase: Boolean = false,
    val accounts: Int = 0,
    /** Accounts already present locally, which a restore never overwrites. */
    val skipped: Int = 0,
    val feeds: Int = 0,
    val settings: Int = 0,
    val secrets: Int = 0,
    /** Contacts added to Local address book. */
    val contacts: Int = 0,
    /** Rules that forward mail, turned off for the user to look at first. */
    val forwardingOff: Int = 0,
)

fun parseBackupImportResponse(responseJson: String): BackupImportResult {
    val result = protocolResponse(responseJson)?.decodeProtocol<BackupImport>() ?: return BackupImportResult()
    if (result.needsPassphrase == true) return BackupImportResult(needsPassphrase = true)
    return BackupImportResult(
        accounts = result.accounts?.toInt() ?: 0,
        skipped = result.skipped?.toInt() ?: 0,
        feeds = result.feeds?.toInt() ?: 0,
        settings = result.settings?.toInt() ?: 0,
        secrets = result.secrets?.toInt() ?: 0,
        contacts = result.contacts?.toInt() ?: 0,
        forwardingOff = result.forwardingOff?.toInt() ?: 0,
    )
}

/**
 * Settings read from the core store (`app.prefsGet`). Values are the JSON
 * primitives the mobile pref cache holds — `String`, `Boolean`, `Long`, or
 * `List<String>`; anything else is skipped rather than guessed at.
 *
 * A key the store has never held is simply absent, which is what lets the host
 * keep its own cached value instead of resetting it to a type default.
 */
fun parseAppPrefsResponse(responseJson: String): Map<String, Any> {
    val objectJson = responseJson.findJsonObjectProperty("prefs") ?: return emptyMap()
    val out = LinkedHashMap<String, Any>()
    for ((key, raw) in objectJson.jsonObjectEntries()) {
        val value: Any =
            when {
                raw.startsWith('"') -> {
                    raw.readJsonString(0).value
                }

                raw == "true" -> {
                    true
                }

                raw == "false" -> {
                    false
                }

                raw.startsWith('[') -> {
                    raw
                        .jsonArrayElements()
                        .filter { it.startsWith('"') }
                        .map { it.readJsonString(0).value }
                }

                raw.toLongOrNull() != null -> {
                    raw.toLong()
                }

                // null, a nested object, or a float: nothing the pref store takes.
                else -> {
                    continue
                }
            }
        out[key] = value
    }
    return out
}

/** The quiet-hour ranges an `app.prefsGet` response carries: empty when the
 *  row is unset, with malformed ranges dropped. */
fun parseQuietHoursPref(responseJson: String): List<QuietRange> {
    val arrayJson = responseJson.findJsonPropertyValue(QUIET_HOURS_SETTING_KEY) ?: return emptyList()
    if (!arrayJson.startsWith('[')) return emptyList()
    return arrayJson.jsonArrayElements().mapNotNull { element ->
        if (!element.startsWith('{')) return@mapNotNull null
        val enabled = element.findJsonBooleanProperty("enabled", topLevelOnly = true) ?: return@mapNotNull null
        val start =
            element.findJsonStringProperty("start", topLevelOnly = true)?.let(::parseQuietHoursTime)
                ?: return@mapNotNull null
        val end =
            element.findJsonStringProperty("end", topLevelOnly = true)?.let(::parseQuietHoursTime)
                ?: return@mapNotNull null
        QuietRange(enabled = enabled, start = start, end = end)
    }
}

/** Encode one setting value for `AppPrefsSetParams`. */
fun encodeAppPrefValue(value: Any): String =
    when (value) {
        is String -> {
            value.jsonString()
        }

        is Boolean -> {
            value.toString()
        }

        is Int, is Long -> {
            value.toString()
        }

        is Collection<*> -> {
            value
                .filterIsInstance<String>()
                .joinToString(separator = ",", prefix = "[", postfix = "]") { it.jsonString() }
        }

        // Keep the payload well-formed rather than emitting a raw toString()
        // the reader would reject.
        else -> {
            value.toString().jsonString()
        }
    }

fun parseMediaFileUrlResponse(responseJson: String): String = responseJson.findJsonStringProperty("url").orEmpty()

/** The authorization URL from `oauth.authorizeUrl`; throws on a core error or none. */
fun parseOAuthAuthorizeUrlResponse(responseJson: String): String =
    requireCoreOk(responseJson).findJsonStringProperty("url")?.takeIf { it.isNotBlank() }
        ?: error("OAuth authorization URL missing")

fun parseAttachmentDataResponse(responseJson: String): String = responseJson.findJsonStringProperty("data").orEmpty()

fun parseSearchFieldsResponse(responseJson: String): SearchFields = protocolResponse(responseJson)?.decodeProtocol<SearchFields>() ?: SearchFields()

fun parseSearchBuildResponse(responseJson: String): String = protocolResponse(responseJson)?.decodeProtocol<BuiltSearch>()?.query.orEmpty()

fun parseChangelogResponse(responseJson: String): List<ChangelogRelease> {
    val releasesJson = responseJson.findJsonArrayProperty("releases") ?: return emptyList()
    return releasesJson.jsonArrayElements().mapNotNull { item ->
        val tag = item.findJsonStringProperty("tag").orEmpty()
        val version = item.findJsonStringProperty("version").orEmpty()
        if (tag.isBlank() && version.isBlank()) return@mapNotNull null
        val notes =
            item
                .findJsonArrayProperty("notes")
                ?.jsonArrayElements()
                ?.map { note -> if (note.startsWith('"')) note.readJsonString(0).value else note }
                ?.filter { it.isNotBlank() }
                .orEmpty()
        ChangelogRelease(
            version = version,
            tag = tag,
            date = item.findJsonStringProperty("date").orEmpty(),
            notes = notes,
        )
    }
}

fun parseStorageUsageResponse(responseJson: String): StorageUsage = protocolResponse(responseJson)?.decodeProtocol<StorageUsage>() ?: StorageUsage()

/** The tags a `mail.setTags` answer says the thread now carries. */
fun parseSetTagsResponse(responseJson: String): List<String> = responseJson.topLevelStringArray("tags")

/** Every tag in use, as `mail.tagList` answers, most used first. */
fun parseTagListResponse(responseJson: String): List<String> = parseTagCountsResponse(responseJson).map { it.tag }

data class TagCount(
    val tag: String,
    val count: Long,
)

/** Every tag in use and how many messages carry it, as `mail.tagList` answers, most used first. */
fun parseTagCountsResponse(responseJson: String): List<TagCount> =
    responseJson
        .jsonObjectEntries()
        .firstOrNull { it.first == "tags" }
        ?.second
        ?.takeIf { it.startsWith("[") }
        ?.jsonArrayElements()
        ?.mapNotNull { entry ->
            entry.findJsonStringProperty("tag")?.let { TagCount(it, entry.findJsonLongProperty("count") ?: 0) }
        }?.sortedByDescending { it.count }
        .orEmpty()

/** The name a `mail.replaceTag` answer kept: null after a delete. */
fun parseReplaceTagResponse(responseJson: String): String? = responseJson.findJsonStringProperty("tag")

/** The saved searches sent with a `mail.replaceTag`, in order, as they now read. */
fun parseReplacedQueries(responseJson: String): List<String> = responseJson.topLevelStringArray("queries")

fun rulesSaveConflicted(responseJson: String): Boolean = protocolResponse(responseJson)?.booleanField("conflict") == true

/** The rules a `mail.rules`, `mail.setRules` or `mail.parseRule` answer lists. */
fun parseRulesResponse(responseJson: String): List<Rule> {
    val response = protocolResponse(responseJson) ?: return emptyList()
    // The editor saves the entire list. Never silently discard one malformed rule.
    val list = requireNotNull(response.decodeProtocol<RuleList>()) { "Invalid rule list" }
    return list.rules.map(ProtocolRule::toEditableRule)
}

private fun ProtocolRule.toEditableRule(): Rule =
    Rule(
        id = id,
        name = name.orEmpty(),
        conditions =
            conditions.map { condition ->
                RuleCondition(
                    field = condition.field,
                    value = condition.value,
                    negate = condition.negate,
                    regex = condition.regex == true,
                    ignoreAccents = condition.ignoreAccents == true,
                    skipQuoted = condition.skipQuoted == true,
                )
            },
        matchAny = matchAny,
        tags = tags,
        trigger = wireName(trigger),
        delaySeconds = delaySeconds,
        markRead = markRead,
        star = star,
        moveTo = moveTo,
        folder = folder,
        folderAccount = folderAccount,
        accounts = accounts,
        copyFolder = copyFolder,
        copyAccount = copyAccount,
        forwardTo = forwardTo,
        disabled = disabled,
        sent = sent,
    )

fun parseRuleStatusResponse(responseJson: String): RuleStatus {
    val status = protocolResponse(responseJson)?.decodeProtocol<ProtocolRuleStatus>() ?: return RuleStatus()
    return RuleStatus(
        log =
            status.log.map { entry ->
                RuleLogEntry(
                    at = entry.at,
                    ruleId = entry.ruleId,
                    subject = entry.subject,
                    count = entry.count.toInt(),
                    failed = entry.failed,
                    detail = entry.detail,
                )
            },
        running = status.running.mapValues { it.value.toInt() },
    )
}

/** A store a newer Meron last used: its schema, and the newest this build knows. */
data class NewerSchema(
    val found: Long,
    val supported: Long,
)

/** `store.checkNewer`: the newer store waiting for the user's choice, or null. */
fun parseNewerSchemaResponse(responseJson: String): NewerSchema? {
    val found = responseJson.findJsonLongProperty("found") ?: return null
    val supported = responseJson.findJsonLongProperty("supported") ?: return null
    return NewerSchema(found, supported)
}

/** One header of a message's "Show original" summary, decoded for reading. */
data class MessageSourceHeader(
    val name: String,
    val value: String,
)

/** An SPF, DKIM or DMARC verdict copied from the message's Authentication-Results. */
data class MessageAuthResult(
    val method: String,
    val result: String,
    val domain: String = "",
)

/** A message's original source as `mail.messageSource` answers: at most the core's display limit of it. */
data class MessageSource(
    /** The whole message's size in bytes. */
    val size: Long,
    val source: String,
    val truncated: Boolean,
    /** How many of the message's bytes [source] holds. */
    val shown: Long,
    /** Some bytes aren't UTF-8 and show as U+FFFD: the text isn't the original. */
    val lossy: Boolean,
    val headers: List<MessageSourceHeader>,
    val auth: List<MessageAuthResult>,
    /** Who wrote [auth], by its own account: normally the receiving server. */
    val authServer: String,
)

/**
 * The summary a `mail.messageSource` answer gives. Read by top-level property
 * only: the source is arbitrary text that may itself spell out JSON keys.
 */
fun parseMessageSourceResponse(responseJson: String): MessageSource {
    val body = responseJson.ruleResponseBody().topLevelJsonProperties()

    fun objects(name: String): List<Map<String, String>> =
        body[name]
            ?.takeIf { it.startsWith("[") }
            ?.jsonArrayElements()
            ?.map { it.topLevelJsonProperties() }
            .orEmpty()
    return MessageSource(
        size = body.jsonLong("size") ?: 0,
        source = body.jsonString("source").orEmpty(),
        truncated = body.jsonBoolean("truncated") == true,
        shown = body.jsonLong("shown") ?: 0,
        lossy = body.jsonBoolean("lossy") == true,
        headers =
            objects("headers").mapNotNull { header ->
                val name = header.jsonString("name") ?: return@mapNotNull null
                MessageSourceHeader(name, header.jsonString("value").orEmpty())
            },
        auth =
            objects("auth").mapNotNull { verdict ->
                val method = verdict.jsonString("method") ?: return@mapNotNull null
                MessageAuthResult(method, verdict.jsonString("result").orEmpty(), verdict.jsonString("domain").orEmpty())
            },
        authServer = body.jsonString("authServer").orEmpty(),
    )
}

/** The whole message, base64, that a `mail.messageSource` answer with `raw` gives. */
fun parseMessageRawResponse(responseJson: String): String =
    responseJson
        .ruleResponseBody()
        .topLevelJsonProperties()
        .jsonString("data")
        .orEmpty()

/** JNI returns a protocol envelope; tests and other callers may pass the result directly. */
private fun String.ruleResponseBody(): String =
    jsonObjectEntries()
        .firstOrNull { it.first == "result" }
        ?.second
        ?.takeIf { it.startsWith("{") }
        ?: this

/** The text a `mail.ruleSource` answer gives to share a rule. */
fun parseRuleSourceResponse(responseJson: String): String? = protocolResponse(responseJson)?.takeIf { "source" in it }?.decodeProtocol<RuleSource>()?.source

/** What a run of a saved rule on existing mail would take, and skip for want of a downloaded body. */
data class RuleMatches(
    val count: Int = 0,
    val withoutBody: Int = 0,
)

/** The answer to `mail.ruleMatches`. */
fun parseRuleMatchesResponse(responseJson: String): RuleMatches {
    val result = protocolResponse(responseJson)?.decodeProtocol<RuleCount>() ?: return RuleMatches()
    return RuleMatches(count = result.count.toInt(), withoutBody = result.withoutBody?.toInt() ?: 0)
}

/** The `count` answering `mail.ruleMatches` and `mail.runRule`. */
fun parseRuleCountResponse(responseJson: String): Int = parseRuleMatchesResponse(responseJson).count

private fun String.topLevelStringArray(name: String): List<String> =
    jsonObjectEntries()
        .firstOrNull { it.first == name }
        ?.second
        ?.takeIf { it.startsWith("[") }
        ?.jsonArrayElements()
        ?.mapNotNull { element -> "{\"value\":$element}".findJsonStringProperty("value") }
        .orEmpty()

private fun String.findJsonArrayProperty(name: String): String? {
    val key = name.jsonString()
    var index = 0
    while (index < length) {
        val found = indexOf(key, startIndex = index)
        if (found < 0) return null
        var cursor = skipWhitespace(found + key.length)
        if (cursor < length && this[cursor] == ':') {
            cursor = skipWhitespace(cursor + 1)
            if (cursor < length && this[cursor] == '[') {
                return readBalancedJson(cursor, '[', ']').value
            }
        }
        index = found + key.length
    }
    return null
}

private fun String.findJsonObjectProperty(name: String): String? {
    val key = name.jsonString()
    var index = 0
    while (index < length) {
        val found = indexOf(key, startIndex = index)
        if (found < 0) return null
        var cursor = skipWhitespace(found + key.length)
        if (cursor < length && this[cursor] == ':') {
            cursor = skipWhitespace(cursor + 1)
            if (cursor < length && this[cursor] == '{') {
                return readBalancedJson(cursor, '{', '}').value
            }
        }
        index = found + key.length
    }
    return null
}

/** Top-level `"key": value` pairs of a JSON object, values left unparsed. */
private fun String.jsonObjectEntries(): List<Pair<String, String>> {
    val body = trim().removePrefix("{").removeSuffix("}")
    val out = mutableListOf<Pair<String, String>>()
    var index = 0
    while (index < body.length) {
        index = body.skipWhitespaceAndCommas(index)
        if (index >= body.length || body[index] != '"') break
        val key = body.readJsonString(index)
        index = body.skipWhitespace(key.nextIndex)
        if (index >= body.length || body[index] != ':') break
        index = body.skipWhitespace(index + 1)
        if (index >= body.length) break
        val value = body.readJsonValue(index)
        out += key.value to value.value
        index = value.nextIndex
    }
    return out
}

// ---- Calendar ---------------------------------------------------------------

/**
 * One occurrence in a calendar range, as meron-core/src/calendar/events.rs
 * shapes it. Times are epoch seconds; an all-day item's are UTC midnights
 * with [end] exclusive. [key] is unique within one answer.
 */
data class CalendarItem(
    val id: String,
    val key: String,
    /** `event`, `invite` or `task`. */
    val source: String,
    val title: String,
    val notes: String = "",
    val location: String = "",
    val start: Long,
    val end: Long,
    val allDay: Boolean = false,
    val recurring: Boolean = false,
    val repeat: String = "",
    val account: String = "",
    val threadId: String = "",
    /** An invitation's answer: `accepted` or `tentative`. */
    val response: String = "",
    /** A task's list. */
    val listId: String = "",
    /** The event's own alerts, minutes before start; null follows the
     *  default and an empty list means none. */
    val alerts: List<Int>? = null,
    /** Whether [alerts] count all-day days rather than minutes: the series'
     *  kind, which one occurrence of an invitation can differ from. */
    val alertsAllDay: Boolean? = null,
    /** The synced calendar it comes from; empty for one on this device. */
    val calendar: String = "",
    /** One date of an invitation's series, filed on its own: it stays on
     *  this device. */
    val inviteOccurrence: Boolean = false,
    /** A repeating event's first date (`YYYY-MM-DD`), in the zone its
     *  repeat's dates are counted in; empty for one that does not repeat. */
    val seriesDate: String = "",
    /** The zone [seriesDate] is in: an IANA name, `UTC`, or empty for this
     *  device's own (a floating series) or for whole days. */
    val seriesZone: String = "",
    /** A repeating event's occurrence: when its rule puts it. */
    val occurrence: Long? = null,
)

/** Who would invite an event's guests, as `calendar.guestSender` answers. */
fun parseGuestSenderResponse(responseJson: String): GuestSender? = protocolResponse(responseJson)?.decodeProtocol<GuestSender>()?.takeIf { it.from.isNotEmpty() }

/** An event's details as `calendar.get` answers them; null for one that is gone. */
fun parseEventDetailsResponse(responseJson: String): EventDetails? = protocolResponse(responseJson)?.decodeProtocol<EventDetails>()?.takeIf { it.event != null }

fun parseCalendarEventsResponse(responseJson: String): List<CalendarItem> =
    decodeProtocolList<ProtocolCalendarItem>(responseJson, "events")
        .filter { it.id.isNotBlank() }
        .map(ProtocolCalendarItem::toCalendarItem)

/** A calendar item as the core sends it, in the shape the calendar screens use. */
private fun ProtocolCalendarItem.toCalendarItem(): CalendarItem =
    CalendarItem(
        id = id,
        key = key.ifBlank { id },
        source = wireName(source),
        title = title,
        notes = notes,
        location = location,
        start = start,
        end = end,
        allDay = allDay,
        recurring = recurring,
        repeat = repeat,
        account = account,
        threadId = threadId,
        response = response,
        listId = listId.orEmpty(),
        alerts = alerts?.map { it.coerceIn(Int.MIN_VALUE.toLong(), Int.MAX_VALUE.toLong()).toInt() },
        alertsAllDay = alertsAllDay,
        calendar = calendar.orEmpty(),
        inviteOccurrence = inviteOccurrence ?: false,
        seriesDate = seriesDate.orEmpty(),
        seriesZone = seriesZone.orEmpty(),
        occurrence = occurrence,
    )

/** The calendar event id an `invite.addToCalendar` filed, or empty. */
fun parseCalendarEventIdResponse(responseJson: String): String = responseJson.findJsonStringProperty("event_id").orEmpty()

/** The raw `restore` object a `calendar.delete` returned, or null. Not parsed:
 *  it goes back to the core untouched. */
fun parseCalendarRestorePayload(responseJson: String): String? = responseJson.findJsonPropertyValue("restore")?.takeIf { it.startsWith('{') }

// ---- Tasks ------------------------------------------------------------------

/** One task list, as `tasks.lists` reports it. */
data class TaskListSummary(
    val id: String,
    val title: String,
    /** `caldav` or `google` for a synced list; empty for one on this device. */
    val provider: String = "",
    /** The address of the account a synced list belongs to. */
    val account: String = "",
    /** CalDAV only: the account, as one username may sign in to two servers. */
    val accountId: String = "",
    val server: String = "",
    /** A synced list the server will not let this device change. */
    val readOnly: Boolean = false,
)

/**
 * One task. `dueAt` and `completedAt` are epoch seconds with 0 for "unset",
 * matching the core's columns, so no nullable arithmetic is needed to sort or
 * compare them.
 */
data class TaskSummary(
    val id: String,
    val listId: String,
    val title: String,
    val notes: String = "",
    val dueAt: Long = 0,
    val completedAt: Long = 0,
    val done: Boolean = false,
    val account: String = "",
    val threadId: String = "",
    val messageId: String = "",
    val dueHasTime: Boolean = false,
)

/** Lists plus the id to open when the caller has no preference of its own. */
data class TaskListsResponse(
    val lists: List<TaskListSummary>,
    val defaultListId: String,
)

fun parseTaskListsResponse(responseJson: String): TaskListsResponse {
    val lists =
        decodeProtocolList<TaskListItem>(responseJson, "lists")
            .filter { it.id.isNotBlank() }
            .map {
                TaskListSummary(
                    id = it.id,
                    title = it.title,
                    provider = it.provider?.let(::wireName).orEmpty(),
                    account = it.account.orEmpty(),
                    accountId = it.accountId.orEmpty(),
                    server = it.server.orEmpty(),
                    readOnly = it.readOnly ?: false,
                )
            }
    val defaultListId = protocolResponse(responseJson)?.stringField("default_list_id").orEmpty()
    return TaskListsResponse(lists, defaultListId)
}

fun parseTasksResponse(responseJson: String): List<TaskSummary> =
    decodeProtocolList<TaskItem>(responseJson, "tasks")
        .filter { it.id.isNotBlank() }
        .map(TaskItem::toSummary)

fun parseClearedTaskCount(responseJson: String): Int = responseJson.findJsonLongProperty("removed")?.toInt() ?: 0

/**
 * The raw `restore` object a delete returned, or null when there is nothing to
 * put back. Deliberately not parsed into fields: the caller's only job is to
 * hand it back, and re-encoding it would be a chance to lose something.
 */
fun parseTaskRestorePayload(responseJson: String): String? = responseJson.findJsonPropertyValue("restore")?.takeIf { it.startsWith('{') }

/** A task as the core sends it, in the shape the task screens use. */
private fun TaskItem.toSummary(): TaskSummary =
    TaskSummary(
        id = id,
        listId = listId,
        title = title,
        notes = notes,
        dueAt = dueAt,
        dueHasTime = dueHasTime,
        completedAt = completedAt,
        done = done,
        account = account,
        threadId = threadId,
        messageId = messageId,
    )

/** The address of the provider's page a server's OAuth sign-in
 *  (`oauth.gmailBegin`, `oauth.outlookBegin`) answers with, and the sign-in's
 *  state, which its redirect brings back. */
fun parseServerOAuthBegin(responseJson: String): Pair<String, String> {
    val result = requireCoreOk(responseJson)
    val url = result.findJsonStringProperty("url").orEmpty()
    val state = result.findJsonStringProperty("state").orEmpty()
    if (url.isBlank() || state.isBlank()) throw RuntimeException("The server gave no sign-in page")
    return url to state
}

/** The address of the mailbox a server's `oauth.completeRedirect` added or
 *  reconnected. */
fun parseServerOAuthComplete(responseJson: String): String = requireCoreOk(responseJson).findJsonStringProperty("email").orEmpty()

private fun String.findJsonStringProperty(
    name: String,
    topLevelOnly: Boolean = false,
): String? {
    val value = (if (topLevelOnly) findTopLevelJsonPropertyValue(name) else findJsonPropertyValue(name)) ?: return null
    if (!value.startsWith('"')) return null
    return value.readJsonString(0).value
}

private fun String.findJsonBooleanProperty(
    name: String,
    topLevelOnly: Boolean = false,
): Boolean? =
    when (if (topLevelOnly) findTopLevelJsonPropertyValue(name) else findJsonPropertyValue(name)) {
        "true" -> true
        "false" -> false
        else -> null
    }

private fun String.findJsonLongProperty(name: String): Long? = findJsonPropertyValue(name)?.toLongOrNull()

/** The raw values of this JSON object's own properties, by name; nested objects are not searched. */
private fun String.topLevelJsonProperties(): Map<String, String> {
    val properties = mutableMapOf<String, String>()
    var cursor = skipWhitespace(0)
    if (getOrNull(cursor) != '{') return properties
    cursor = skipWhitespace(cursor + 1)
    while (cursor < length && this[cursor] != '}') {
        val key = readJsonString(cursor)
        cursor = skipWhitespace(key.nextIndex)
        require(getOrNull(cursor) == ':') { "Expected JSON property value" }
        val value = readJsonValue(skipWhitespace(cursor + 1))
        properties.getOrPut(key.value) { value.value }
        cursor = skipWhitespace(value.nextIndex)
        if (getOrNull(cursor) != ',') break
        cursor = skipWhitespace(cursor + 1)
    }
    return properties
}

private fun Map<String, String>.jsonString(name: String): String? = this[name]?.takeIf { it.startsWith('"') }?.readJsonString(0)?.value

private fun Map<String, String>.jsonBoolean(name: String): Boolean? =
    when (this[name]) {
        "true" -> true
        "false" -> false
        else -> null
    }

private fun Map<String, String>.jsonLong(name: String): Long? = this[name]?.toLongOrNull()

// Mutation responses also contain change.thread_id, which identifies the
// source. The action's location fields belong to the outer object only.
private fun String.findTopLevelJsonPropertyValue(name: String): String? {
    var cursor = skipWhitespace(0)
    if (getOrNull(cursor) != '{') return null
    cursor = skipWhitespace(cursor + 1)
    while (cursor < length && this[cursor] != '}') {
        val key = readJsonString(cursor)
        cursor = skipWhitespace(key.nextIndex)
        require(getOrNull(cursor) == ':') { "Expected JSON property value" }
        val value = readJsonValue(skipWhitespace(cursor + 1))
        if (key.value == name) return value.value
        cursor = skipWhitespace(value.nextIndex)
        if (getOrNull(cursor) != ',') return null
        cursor = skipWhitespace(cursor + 1)
    }
    return null
}

private fun String.findJsonPropertyValue(name: String): String? {
    val key = name.jsonString()
    var index = 0
    while (index < length) {
        val found = indexOf(key, startIndex = index)
        if (found < 0) return null
        var cursor = skipWhitespace(found + key.length)
        if (cursor < length && this[cursor] == ':') {
            cursor = skipWhitespace(cursor + 1)
            return readJsonValue(cursor).value
        }
        index = found + key.length
    }
    return null
}

private data class ResponseJsonSlice(
    val value: String,
    val nextIndex: Int,
)

private fun String.jsonArrayElements(): List<String> {
    val body = trim().removePrefix("[").removeSuffix("]")
    val out = mutableListOf<String>()
    var index = 0
    while (index < body.length) {
        index = body.skipWhitespaceAndCommas(index)
        if (index >= body.length) break
        val value = body.readJsonValue(index)
        out += value.value
        index = value.nextIndex
    }
    return out
}

private fun String.skipWhitespaceAndCommas(start: Int): Int {
    var index = start
    while (index < length && (this[index].isWhitespace() || this[index] == ',')) index += 1
    return index
}

private fun String.skipWhitespace(start: Int): Int {
    var index = start
    while (index < length && this[index].isWhitespace()) index += 1
    return index
}

private fun String.readJsonString(start: Int): ResponseJsonSlice {
    require(start < length && this[start] == '"') { "Expected JSON string" }
    val out = StringBuilder()
    var index = start + 1
    while (index < length) {
        when (val ch = this[index]) {
            '"' -> {
                return ResponseJsonSlice(out.toString(), index + 1)
            }

            '\\' -> {
                require(index + 1 < length) { "Dangling JSON escape" }
                when (val escaped = this[index + 1]) {
                    '"', '\\', '/' -> {
                        out.append(escaped)
                    }

                    'b' -> {
                        out.append('\b')
                    }

                    'f' -> {
                        out.append('\u000c')
                    }

                    'n' -> {
                        out.append('\n')
                    }

                    'r' -> {
                        out.append('\r')
                    }

                    't' -> {
                        out.append('\t')
                    }

                    'u' -> {
                        require(index + 5 < length) { "Short unicode escape" }
                        out.append(substring(index + 2, index + 6).toInt(16).toChar())
                        index += 4
                    }

                    else -> {
                        error("Bad JSON escape: \\$escaped")
                    }
                }
                index += 2
            }

            else -> {
                out.append(ch)
                index += 1
            }
        }
    }
    error("Unterminated JSON string")
}

private fun String.readJsonValue(start: Int): ResponseJsonSlice {
    require(start < length) { "Expected JSON value" }
    return when (this[start]) {
        '"' -> {
            val string = readJsonString(start)
            ResponseJsonSlice(substring(start, string.nextIndex), string.nextIndex)
        }

        '{' -> {
            readBalancedJson(start, '{', '}')
        }

        '[' -> {
            readBalancedJson(start, '[', ']')
        }

        else -> {
            var index = start
            while (index < length && this[index] != ',' && this[index] != '}' && this[index] != ']') index += 1
            ResponseJsonSlice(substring(start, index).trim(), index)
        }
    }
}

private fun String.readBalancedJson(
    start: Int,
    open: Char,
    close: Char,
): ResponseJsonSlice {
    var depth = 0
    var index = start
    var inString = false
    while (index < length) {
        val ch = this[index]
        if (inString) {
            when (ch) {
                '"' -> inString = false
                '\\' -> index += 1
            }
        } else {
            when (ch) {
                '"' -> {
                    inString = true
                }

                open -> {
                    depth += 1
                }

                close -> {
                    depth -= 1
                    if (depth == 0) return ResponseJsonSlice(substring(start, index + 1), index + 1)
                }
            }
        }
        index += 1
    }
    error("Unbalanced JSON value")
}

fun parseSenderImageResponse(responseJson: String): String = responseJson.findJsonStringProperty("src").orEmpty()

/** What a sender image is: "gravatar" (a photo to fill the circle) or
 *  "favicon" (a small domain icon to inset, as desktop does). */
fun parseSenderImageKind(responseJson: String): String = responseJson.findJsonStringProperty("kind").orEmpty()
