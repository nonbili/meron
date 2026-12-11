package jp.nonbili.meron.shared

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
    responseJson
        .findJsonArrayProperty("folder_counts")
        ?.jsonArrayElements()
        ?.mapNotNull { item ->
            val accountId = item.findJsonStringProperty("account_id").orEmpty()
            val folderId = item.findJsonStringProperty("folder_id").orEmpty()
            val unread = item.findJsonLongProperty("unread")?.toInt() ?: return@mapNotNull null
            if (accountId.isBlank() || folderId.isBlank()) null else FolderUnreadChange(accountId, folderId, unread)
        }.orEmpty()

fun parseAccountListResponse(responseJson: String): List<AccountSummary> {
    val accountsJson = responseJson.findJsonArrayProperty("accounts") ?: return emptyList()
    return accountsJson.jsonArrayElements().mapNotNull { accountJson ->
        // Only the account's own properties: nested aliases and proxy carry
        // `email` and `username` too (#214). Indexed once so a large signature
        // is not rescanned for every field.
        val item = accountJson.topLevelJsonProperties()
        val id = item.jsonString("id").orEmpty()
        if (id.isBlank()) return@mapNotNull null
        val wallpaperJson = item["chat_wallpaper"].orEmpty()
        AccountSummary(
            id = id,
            email = item.jsonString("email").orEmpty(),
            displayName = item.jsonString("display_name").orEmpty(),
            senderName = item.jsonString("sender_name").orEmpty(),
            avatarUrl = item.jsonString("avatar_url").orEmpty(),
            needsReconnect = item.jsonBoolean("needs_reconnect") ?: false,
            fromSync = item.jsonBoolean("from_sync") ?: false,
            engine = item.jsonString("engine").orEmpty(),
            provider = item.jsonString("provider").orEmpty(),
            authType = item.jsonString("auth_type").orEmpty(),
            username = item.jsonString("username").orEmpty(),
            imapHost = item.jsonString("imap_host").orEmpty(),
            imapPort = item.jsonLong("imap_port")?.toInt() ?: 0,
            smtpHost = item.jsonString("smtp_host").orEmpty(),
            smtpPort = item.jsonLong("smtp_port")?.toInt() ?: 0,
            tls = item.jsonBoolean("tls") ?: true,
            starttls = item.jsonBoolean("starttls") ?: false,
            smtpTls = item.jsonBoolean("smtp_tls") ?: true,
            smtpStarttls = item.jsonBoolean("smtp_starttls") ?: false,
            loadRemoteImages = item.jsonBoolean("load_remote_images") ?: false,
            includedInUnified = item.jsonBoolean("included_in_unified") ?: true,
            muted = item.jsonBoolean("muted") ?: false,
            paused = item.jsonBoolean("paused") ?: false,
            conversationHtml = item.jsonBoolean("conversation_html") ?: true,
            saveSentCopy = item.jsonBoolean("save_sent_copy"),
            inviteCalendar = item.jsonString("invite_calendar"),
            rssSyncIntervalMinutes = item.jsonLong("rss_sync_interval_minutes")?.toInt() ?: 60,
            rssRetentionLimit = item.jsonLong("rss_retention_limit") ?: 0,
            aliases =
                item["aliases"]
                    ?.takeIf { it.startsWith('[') }
                    ?.jsonArrayElements()
                    ?.mapNotNull { aliasJson ->
                        val email = aliasJson.findJsonStringProperty("email").orEmpty()
                        if (email.isBlank()) {
                            null
                        } else {
                            AccountAlias(
                                email = email,
                                name = aliasJson.findJsonStringProperty("name").orEmpty(),
                                sendVia = aliasJson.findJsonStringProperty("send_via").orEmpty(),
                            )
                        }
                    }.orEmpty(),
            proxy = parseProxySpec(item["proxy"], ProxySpec.followApp),
            signature = parseSignatureSpec(item["signature"]),
            chatWallpaperKind = wallpaperJson.findJsonStringProperty("kind").orEmpty(),
            chatWallpaperPresetId = wallpaperJson.findJsonStringProperty("presetId").orEmpty(),
            chatWallpaperUrl = wallpaperJson.findJsonStringProperty("url").orEmpty(),
            color = item.jsonString("color").orEmpty(),
        )
    }
}

/**
 * Read an account's signature override. Absent (or a mode this build does not
 * know) means the account follows the app-wide signature. An account with
 * several signatures carries them in a nested list, each with its own `html`;
 * the top-level `html` is its default one, which is all this build edits.
 */
private fun parseSignatureSpec(signatureJson: String?): SignatureSpec {
    val json = signatureJson?.takeIf { it.isNotBlank() && it != "null" } ?: return SignatureSpec.followApp
    val mode = json.findJsonStringProperty("mode", topLevelOnly = true).orEmpty()
    if (mode != "global" && mode != "none" && mode != "custom") return SignatureSpec.followApp
    return SignatureSpec(mode = mode, html = json.findJsonStringProperty("html", topLevelOnly = true).orEmpty())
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

internal fun parseScheduledMessages(response: String): List<ScheduledMessage> =
    response.findJsonArrayProperty("items")?.jsonArrayElements().orEmpty().mapNotNull { item ->
        ScheduledMessage(
            id = item.findJsonStringProperty("id") ?: return@mapNotNull null,
            accountId = item.findJsonStringProperty("account").orEmpty(),
            subject = item.findJsonStringProperty("subject").orEmpty(),
            to = item.findJsonStringProperty("to").orEmpty(),
            sendAt = item.findJsonLongProperty("send_at") ?: return@mapNotNull null,
            retryAt = item.findJsonLongProperty("retry_at") ?: 0,
            status = item.findJsonStringProperty("status").orEmpty(),
            detail = item.findJsonStringProperty("detail").orEmpty(),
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

fun parseScheduledContent(response: String): ScheduledContent =
    ScheduledContent(
        from = response.findJsonStringProperty("from").orEmpty(),
        to = response.findJsonStringProperty("to").orEmpty(),
        cc = response.findJsonStringProperty("cc").orEmpty(),
        bcc = response.findJsonStringProperty("bcc").orEmpty(),
        subject = response.findJsonStringProperty("subject").orEmpty(),
        body = response.findJsonStringProperty("body").orEmpty(),
        html = response.findJsonStringProperty("html").orEmpty(),
        attachments =
            response.findJsonArrayProperty("attachments")?.jsonArrayElements().orEmpty().map { item ->
                ScheduledAttachment(
                    filename = item.findJsonStringProperty("filename").orEmpty(),
                    size = item.findJsonLongProperty("size") ?: 0,
                )
            },
    )

fun parseFolderListResponse(responseJson: String): List<FolderSummary> {
    val foldersJson = responseJson.findJsonArrayProperty("folders") ?: return emptyList()
    return foldersJson.jsonArrayElements().mapNotNull { item ->
        val name = item.findJsonStringProperty("name") ?: item.findJsonStringProperty("id").orEmpty()
        if (name.isBlank()) return@mapNotNull null
        FolderSummary(
            accountId = item.findJsonStringProperty("account_id").orEmpty(),
            name = name,
            unread = item.findJsonLongProperty("unread")?.toInt() ?: 0,
            role = item.findJsonStringProperty("role") ?: "folder",
            // Absent from older cores; the wire name is then the best label
            // available. A feed account's Inbox is "inbox" by name, and is
            // shown by the name the user gave it.
            displayName = item.findJsonStringProperty("display_name")?.takeIf { it.isNotBlank() } ?: name,
            delimiter = item.findJsonStringProperty("delimiter").orEmpty(),
            notify = item.findJsonBooleanProperty("notify") ?: false,
            notifyLive = item.findJsonBooleanProperty("notify_live") ?: false,
            specialUse = item.findJsonStringProperty("special_use"),
        )
    }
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

fun parseContactSuggestResponse(responseJson: String): List<ContactSuggestion> {
    val contactsJson = responseJson.findJsonArrayProperty("contacts") ?: return emptyList()
    return contactsJson.jsonArrayElements().mapNotNull { item ->
        val addr = item.findJsonStringProperty("addr").orEmpty()
        if (addr.isBlank()) return@mapNotNull null
        ContactSuggestion(
            name = item.findJsonStringProperty("name").orEmpty(),
            addr = addr,
        )
    }
}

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
    val hintJson = responseJson.findJsonPropertyValue("app_password_hint").orEmpty()
    return DiscoveredAccountSettings(
        imapHost = responseJson.findJsonStringProperty("imap_host").orEmpty(),
        imapPort = responseJson.findJsonLongProperty("imap_port")?.toInt() ?: 993,
        smtpHost = responseJson.findJsonStringProperty("smtp_host").orEmpty(),
        smtpPort = responseJson.findJsonLongProperty("smtp_port")?.toInt() ?: 465,
        username = responseJson.findJsonStringProperty("username").orEmpty(),
        providerName = responseJson.findJsonStringProperty("provider_name").orEmpty(),
        source = responseJson.findJsonStringProperty("source").orEmpty(),
        appPasswordProvider = hintJson.findJsonStringProperty("provider").orEmpty(),
        appPasswordUrl = hintJson.findJsonStringProperty("url").orEmpty(),
        signIn = responseJson.findJsonStringProperty("sign_in").orEmpty(),
        imapSecurity = responseJson.findJsonStringProperty("imap_security").orEmpty(),
        smtpSecurity = responseJson.findJsonStringProperty("smtp_security").orEmpty(),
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
    val certJson = responseJson.findJsonObjectProperty("certificate") ?: return null
    val fingerprint = certJson.findJsonStringProperty("fingerprint").orEmpty()
    if (fingerprint.isBlank()) return null
    return ServerCertificate(
        fingerprint = fingerprint,
        subject = certJson.findJsonStringProperty("subject").orEmpty(),
        issuer = certJson.findJsonStringProperty("issuer").orEmpty(),
        notBefore = certJson.findJsonStringProperty("not_before").orEmpty(),
        notAfter = certJson.findJsonStringProperty("not_after").orEmpty(),
        selfSigned = certJson.findJsonBooleanProperty("self_signed") ?: false,
    )
}

data class ThreadListPage(
    val threads: List<ThreadSummary>,
    val nextCursor: String,
    val folderUnread: Int? = null,
    val folderSynced: Boolean? = null,
    // The live server search failed, so these are only locally cached matches.
    val searchIncomplete: Boolean = false,
    val unsyncedFolders: Map<String, String> = emptyMap(),
)

fun parseThreadListPage(responseJson: String): ThreadListPage {
    val threadsJson =
        responseJson.findJsonArrayProperty("threads")
            ?: return ThreadListPage(
                threads = emptyList(),
                nextCursor = "",
                folderUnread = responseJson.findJsonLongProperty("folder_unread")?.toInt(),
                folderSynced = responseJson.findJsonBooleanProperty("folder_synced"),
                searchIncomplete = responseJson.findJsonBooleanProperty("search_incomplete") == true,
            )
    val threads =
        threadsJson.jsonArrayElements().mapNotNull { item ->
            val id = item.findJsonStringProperty("id").orEmpty()
            if (id.isBlank()) return@mapNotNull null
            ThreadSummary(
                id = id,
                accountId = item.findJsonStringProperty("account_id").orEmpty(),
                folder = item.findJsonStringProperty("folder_id") ?: item.findJsonStringProperty("folder").orEmpty(),
                folderRole = item.findJsonStringProperty("folder_role") ?: "folder",
                subject = item.findJsonStringProperty("subject").orEmpty(),
                // The envelope carries an empty from_name when the sender has
                // no display name, so fall through blanks to the address rather
                // than leaving the label empty for the row to fill in.
                sender =
                    item
                        .findJsonStringProperty("from_name")
                        .orEmpty()
                        .ifBlank { item.findJsonStringProperty("from_addr").orEmpty() }
                        .ifBlank { item.findJsonStringProperty("from").orEmpty() },
                senderAddr = item.findJsonStringProperty("from_addr").orEmpty(),
                preview = item.findJsonStringProperty("preview").orEmpty(),
                unread = item.findJsonBooleanProperty("unread") ?: false,
                unreadCount =
                    item.findJsonLongProperty("unread_count")?.toInt()
                        ?: if (item.findJsonBooleanProperty("unread") == true) 1 else 0,
                messageCount = item.findJsonLongProperty("message_count")?.toInt() ?: 0,
                // Top-level key: the subject is sender-written text and precedes it.
                senders =
                    item
                        .jsonObjectEntries()
                        .firstOrNull { it.first == "senders" }
                        ?.second
                        ?.takeIf { it.startsWith("[") }
                        ?.jsonArrayElements()
                        ?.map { sender ->
                            if (sender.findJsonBooleanProperty("me") == true) "" else sender.findJsonStringProperty("name").orEmpty()
                        }.orEmpty(),
                sendersTruncated =
                    item.jsonObjectEntries().firstOrNull { it.first == "senders_truncated" }?.second == "true",
                starred = item.findJsonBooleanProperty("starred") ?: false,
                // Top-level key, like senders: subjects are sender-written text.
                tags = item.topLevelStringArray("tags"),
                hasStarredItems = item.findJsonBooleanProperty("has_starred_items") ?: false,
                hasDraft = item.findJsonBooleanProperty("has_draft") ?: false,
                hasAttachments = item.jsonObjectEntries().firstOrNull { it.first == "has_attachments" }?.second == "true",
                // Top-level key, like senders: filenames are sender-written text.
                files =
                    item
                        .jsonObjectEntries()
                        .firstOrNull { it.first == "files" }
                        ?.second
                        ?.takeIf { it.startsWith("[") }
                        ?.jsonArrayElements()
                        ?.mapNotNull { file ->
                            val filename = file.findJsonStringProperty("filename").orEmpty()
                            if (filename.isBlank()) return@mapNotNull null
                            MessageAttachment(filename = filename, mimeType = file.findJsonStringProperty("mime").orEmpty())
                        }.orEmpty(),
                dateEpochSeconds = item.findJsonLongProperty("date") ?: item.findJsonLongProperty("date_epoch_seconds") ?: 0,
                feedUrl = item.findJsonStringProperty("feed_url").orEmpty(),
                allFeeds = item.findJsonBooleanProperty("all_feeds") == true,
            )
        }
    return ThreadListPage(
        // Thread ids key the LazyColumn items; a duplicate id in one core
        // response (e.g. unified or search listings) would crash composition.
        threads = threads.distinctBy { it.id },
        nextCursor = responseJson.findJsonStringProperty("next_cursor").orEmpty(),
        folderUnread = responseJson.findJsonLongProperty("folder_unread")?.toInt(),
        folderSynced = responseJson.findJsonBooleanProperty("folder_synced"),
        searchIncomplete = responseJson.findJsonBooleanProperty("search_incomplete") == true,
        unsyncedFolders =
            responseJson
                .findJsonArrayProperty("unsynced_folders")
                ?.jsonArrayElements()
                ?.mapNotNull { item ->
                    val account = item.findJsonStringProperty("account_id") ?: return@mapNotNull null
                    val folder = item.findJsonStringProperty("folder_id") ?: return@mapNotNull null
                    account to folder
                }?.toMap()
                .orEmpty(),
    )
}

fun parseThreadListResponse(responseJson: String): List<ThreadSummary> = parseThreadListPage(responseJson).threads

/** Contact history uses the mailbox card shape and an opaque paging cursor. */
fun parseContactThreadsPage(responseJson: String): ThreadListPage = parseThreadListPage(responseJson)

data class ThreadReadPage(
    val messages: List<MessageBody>,
    val nextCursor: String,
)

data class StarredItemsPage(
    val items: List<StarredItemSummary>,
    val nextCursor: String,
)

fun parseStarredItemsPage(responseJson: String): StarredItemsPage =
    StarredItemsPage(
        items = parseStarredItemsResponse(responseJson),
        nextCursor = responseJson.findJsonStringProperty("next_cursor").orEmpty(),
    )

fun parseStarredItemsResponse(responseJson: String): List<StarredItemSummary> {
    val itemsJson = responseJson.findJsonArrayProperty("items") ?: return emptyList()
    return itemsJson
        .jsonArrayElements()
        .mapNotNull { item ->
            val id = item.findJsonStringProperty("id").orEmpty()
            val threadId = item.findJsonStringProperty("thread_id").orEmpty()
            if (id.isBlank() || threadId.isBlank()) return@mapNotNull null
            StarredItemSummary(
                id = id,
                threadId = threadId,
                accountId = item.findJsonStringProperty("account_id").orEmpty(),
                folder = item.findJsonStringProperty("folder_id") ?: item.findJsonStringProperty("folder").orEmpty(),
                folderRole = item.findJsonStringProperty("folder_role") ?: "folder",
                subject = item.findJsonStringProperty("subject").orEmpty(),
                // The envelope carries an empty from_name when the sender has
                // no display name, so fall through blanks to the address rather
                // than leaving the label empty for the row to fill in.
                sender =
                    item
                        .findJsonStringProperty("from_name")
                        .orEmpty()
                        .ifBlank { item.findJsonStringProperty("from_addr").orEmpty() }
                        .ifBlank { item.findJsonStringProperty("from").orEmpty() },
                senderAddr = item.findJsonStringProperty("from_addr").orEmpty(),
                preview = item.findJsonStringProperty("preview").orEmpty(),
                unread = item.findJsonBooleanProperty("unread") ?: false,
                dateEpochSeconds = item.findJsonLongProperty("date") ?: item.findJsonLongProperty("date_epoch_seconds") ?: 0,
            )
        }.distinctBy { it.id }
}

fun parseThreadReadPage(responseJson: String): ThreadReadPage {
    val messagesJson =
        responseJson.findJsonArrayProperty("messages")
            ?: return ThreadReadPage(messages = emptyList(), nextCursor = "")
    val messages =
        messagesJson.jsonArrayElements().mapNotNull { item ->
            val id = item.findJsonStringProperty("id").orEmpty()
            if (id.isBlank()) return@mapNotNull null
            val fromName = item.findJsonStringProperty("from_name").orEmpty()
            val fromAddr = item.findJsonStringProperty("from_addr").orEmpty()
            // Read the reply recipients out of the message's *top-level* keys.
            // The scanning helpers below match the first occurrence anywhere in
            // the object, and the body — attacker-written text — is serialized
            // ahead of this key, so a mail whose body contains its own
            // "reply": {...} would otherwise choose who the user replies to.
            val entries = item.jsonObjectEntries()
            val replyObject = entries.firstOrNull { it.first == "reply" }?.second
            // Top-level for the same reason: a forged offset in the body would
            // fold away text of the sender's choosing.
            val bodyQuoteStart = entries.firstOrNull { it.first == "body_quote_start" }?.second?.toIntOrNull()
            val body = item.findJsonStringProperty("body").orEmpty()
            val bodyLinks =
                entries
                    .firstOrNull { it.first == "body_links" }
                    ?.second
                    ?.takeIf { it.startsWith('[') }
                    ?.let { parseBodyLinks(it, body) }

            // The core's keys arrive sorted, so "reply" (whose own "to"/"cc"
            // address the sender) precedes the top-level recipients; a scan
            // would show the sender as the message's To.
            fun recipients(name: String): String =
                entries
                    .firstOrNull { it.first == name }
                    ?.second
                    ?.takeIf { it.startsWith('"') }
                    ?.readJsonString(0)
                    ?.value
                    .orEmpty()
            MessageBody(
                id = id,
                folderId = item.findJsonStringProperty("folder_id") ?: item.findJsonStringProperty("folder").orEmpty(),
                folderRole = item.findJsonStringProperty("folder_role").orEmpty(),
                from = fromName.ifBlank { fromAddr },
                to = recipients("to"),
                cc = recipients("cc"),
                bcc = recipients("bcc"),
                subject = item.findJsonStringProperty("subject").orEmpty(),
                body = body,
                bodyHtml = item.findJsonStringProperty("body_html").orEmpty(),
                draftSign = item.findJsonBooleanProperty("draft_sign"),
                crypto =
                    entries.firstOrNull { it.first == "crypto" }?.second?.takeIf { it.startsWith("{") }?.let { crypto ->
                        MessageCrypto(
                            encrypted = crypto.findJsonBooleanProperty("encrypted") ?: false,
                            signed = crypto.findJsonBooleanProperty("signed") ?: false,
                            trust = crypto.findJsonStringProperty("trust") ?: "unconfirmed",
                            signer = crypto.findJsonStringProperty("signer").orEmpty(),
                            problem = crypto.findJsonStringProperty("problem").orEmpty(),
                            partial = crypto.findJsonBooleanProperty("partial") ?: false,
                            weakHash = crypto.findJsonBooleanProperty("weak_hash") ?: false,
                            keyChanged = crypto.findJsonBooleanProperty("key_changed") ?: false,
                            verifiedConflict = crypto.findJsonBooleanProperty("verified_conflict") ?: false,
                        )
                    },
                mediaMissing = item.findJsonLongProperty("media_missing")?.toInt()?.coerceAtLeast(0) ?: 0,
                bodyQuoteStart = bodyQuoteStart,
                bodyLinks = bodyLinks,
                dateEpochSeconds = item.findJsonLongProperty("date") ?: item.findJsonLongProperty("date_epoch_seconds") ?: 0,
                fromAddr = fromAddr,
                replyTo = item.findJsonStringProperty("reply_to").orEmpty(),
                messageId = item.findJsonStringProperty("message_id").orEmpty(),
                inReplyTo = item.findJsonStringProperty("in_reply_to").orEmpty(),
                references = item.findJsonStringProperty("references").orEmpty(),
                unread = item.findJsonBooleanProperty("unread") ?: false,
                outgoing = item.findJsonBooleanProperty("outgoing") ?: false,
                starred = item.findJsonBooleanProperty("starred") ?: false,
                hasAttachments = item.findJsonBooleanProperty("has_attachments") ?: false,
                verificationCode = item.findJsonStringProperty("verification_code").orEmpty(),
                bodyMissing = item.findJsonBooleanProperty("body_missing") ?: false,
                bodyLoading = item.findJsonBooleanProperty("body_loading") ?: false,
                link = recipients("link"),
                reply =
                    replyObject?.takeIf { it.startsWith("{") }?.let { reply ->
                        MessageReply(
                            to = reply.findJsonStringProperty("to").orEmpty(),
                            cc = reply.findJsonStringProperty("cc").orEmpty(),
                            allTo = reply.findJsonStringProperty("all_to").orEmpty(),
                            allCc = reply.findJsonStringProperty("all_cc").orEmpty(),
                            allAddsRecipients = reply.findJsonBooleanProperty("all_adds_recipients") ?: false,
                            acceptsReplies = reply.findJsonBooleanProperty("accepts_replies") ?: true,
                        )
                    },
                invite = entries.firstOrNull { it.first == "invite" }?.second?.let(::parseMessageInvite),
                attachments =
                    item
                        .findJsonArrayProperty("attachments")
                        ?.jsonArrayElements()
                        ?.mapNotNull { attachmentJson ->
                            val filename = attachmentJson.findJsonStringProperty("filename").orEmpty()
                            if (filename.isBlank()) return@mapNotNull null
                            MessageAttachment(
                                filename = filename,
                                mimeType = attachmentJson.findJsonStringProperty("mime").orEmpty(),
                                sizeBytes = attachmentJson.findJsonLongProperty("size") ?: 0,
                                key = attachmentJson.findJsonStringProperty("key").orEmpty(),
                                url = attachmentJson.findJsonStringProperty("url").orEmpty(),
                            )
                        }.orEmpty(),
            )
        }
    return ThreadReadPage(
        // Message ids key the conversation LazyColumn items; duplicates crash.
        messages = messages.distinctBy { it.id },
        nextCursor = responseJson.findJsonStringProperty("next_cursor").orEmpty(),
    )
}

/**
 * A thread message's `invite` object. Read by its own top-level keys: the
 * summary, location and attendee names are the sender's text, so a scan could
 * be steered by them.
 */
private fun parseMessageInvite(json: String): MessageInvite? {
    if (!json.startsWith("{")) return null
    val entries = json.jsonObjectEntries().toMap()

    fun string(value: String?): String =
        value
            ?.takeIf { it.startsWith('"') }
            ?.readJsonString(0)
            ?.value
            .orEmpty()

    fun person(value: String?): Map<String, String> =
        value
            ?.takeIf { it.startsWith("{") }
            ?.jsonObjectEntries()
            ?.toMap()
            .orEmpty()
    val organizer = person(entries["organizer"])
    return MessageInvite(
        method = string(entries["method"]),
        uid = string(entries["uid"]),
        summary = string(entries["summary"]),
        location = string(entries["location"]),
        start = entries["start"]?.toLongOrNull() ?: 0,
        end = entries["end"]?.toLongOrNull() ?: 0,
        allDay = entries["all_day"] == "true",
        recurring = entries["recurring"] == "true",
        cancelled = entries["cancelled"] == "true",
        organizerName = string(organizer["name"]),
        organizerAddr = string(organizer["addr"]),
        attendees =
            entries["attendees"]
                ?.takeIf { it.startsWith("[") }
                ?.jsonArrayElements()
                ?.map { element ->
                    val attendee = person(element)
                    InviteAttendee(
                        name = string(attendee["name"]),
                        addr = string(attendee["addr"]),
                        partstat = string(attendee["partstat"]),
                    )
                }.orEmpty(),
        canRespond = entries["can_respond"] == "true",
        response = string(entries["response"]),
        eventId = string(entries["event_id"]),
        recurrenceId = entries["recurrence_id"]?.toLongOrNull() ?: 0,
    )
}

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

/** The serialized backup document from `backup.export`. */
fun parseBackupExportResponse(responseJson: String): String = responseJson.findJsonStringProperty("backup").orEmpty()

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
)

fun parseBackupImportResponse(responseJson: String): BackupImportResult {
    if (responseJson.findJsonBooleanProperty("needs_passphrase") == true) {
        return BackupImportResult(needsPassphrase = true)
    }
    return BackupImportResult(
        accounts = responseJson.findJsonLongProperty("accounts")?.toInt() ?: 0,
        skipped = responseJson.findJsonLongProperty("skipped")?.toInt() ?: 0,
        feeds = responseJson.findJsonLongProperty("feeds")?.toInt() ?: 0,
        settings = responseJson.findJsonLongProperty("settings")?.toInt() ?: 0,
        secrets = responseJson.findJsonLongProperty("secrets")?.toInt() ?: 0,
        contacts = responseJson.findJsonLongProperty("contacts")?.toInt() ?: 0,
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

fun parseSearchFieldsResponse(responseJson: String): SearchFields =
    SearchFields(
        from = responseJson.findJsonStringProperty("from").orEmpty(),
        to = responseJson.findJsonStringProperty("to").orEmpty(),
        subject = responseJson.findJsonStringProperty("subject").orEmpty(),
        tags = responseJson.findJsonStringProperty("tags").orEmpty(),
        words = responseJson.findJsonStringProperty("words").orEmpty(),
        after = responseJson.findJsonStringProperty("after").orEmpty(),
        before = responseJson.findJsonStringProperty("before").orEmpty(),
        unread = responseJson.findJsonBooleanProperty("unread") == true,
        starred = responseJson.findJsonBooleanProperty("starred") == true,
        hasAttachment = responseJson.findJsonBooleanProperty("has_attachment") == true,
    )

fun parseSearchBuildResponse(responseJson: String): String = responseJson.findJsonStringProperty("query").orEmpty()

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

fun parseStorageUsageResponse(responseJson: String): StorageUsage =
    StorageUsage(
        cacheBytes = responseJson.findJsonLongProperty("cacheBytes") ?: 0,
        dbBytes = responseJson.findJsonLongProperty("dbBytes") ?: 0,
    )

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

fun rulesSaveConflicted(responseJson: String): Boolean = responseJson.ruleResponseBody().jsonObjectEntries().any { (key, value) -> key == "conflict" && value == "true" }

/** The rules a `mail.rules`, `mail.setRules` or `mail.parseRule` answer lists. */
fun parseRulesResponse(responseJson: String): List<Rule> =
    responseJson
        .ruleResponseBody()
        .jsonObjectEntries()
        .firstOrNull { it.first == "rules" }
        ?.second
        ?.takeIf { it.startsWith("[") }
        ?.jsonArrayElements()
        ?.map { rule ->
            Rule(
                id = rule.findJsonStringProperty("id").orEmpty(),
                conditions =
                    rule
                        .jsonObjectEntries()
                        .firstOrNull { it.first == "conditions" }
                        ?.second
                        ?.takeIf { it.startsWith("[") }
                        ?.jsonArrayElements()
                        ?.map { condition ->
                            RuleCondition(
                                field = condition.findJsonStringProperty("field").orEmpty(),
                                value = condition.findJsonStringProperty("value").orEmpty(),
                                negate = condition.findJsonBooleanProperty("negate") ?: false,
                                regex = condition.findJsonBooleanProperty("regex") ?: false,
                                ignoreAccents = condition.findJsonBooleanProperty("ignore_accents") ?: false,
                                skipQuoted = condition.findJsonBooleanProperty("skip_quoted") ?: false,
                            )
                        }.orEmpty(),
                matchAny = rule.findJsonBooleanProperty("match_any") ?: false,
                tags = rule.topLevelStringArray("tags"),
                trigger = rule.findJsonStringProperty("trigger") ?: "arrival",
                delaySeconds = rule.findJsonLongProperty("delay_seconds") ?: 0,
                markRead = rule.findJsonBooleanProperty("mark_read") ?: false,
                star = rule.findJsonBooleanProperty("star") ?: false,
                moveTo = rule.findJsonStringProperty("move_to").orEmpty(),
                folder = rule.findJsonStringProperty("folder").orEmpty(),
                folderAccount = rule.findJsonStringProperty("folder_account").orEmpty(),
                accounts = rule.topLevelStringArray("accounts"),
                copyFolder = rule.findJsonStringProperty("copy_folder").orEmpty(),
                copyAccount = rule.findJsonStringProperty("copy_account").orEmpty(),
                forwardTo = rule.findJsonStringProperty("forward_to").orEmpty(),
                disabled = rule.findJsonBooleanProperty("disabled") ?: false,
                sent = rule.findJsonBooleanProperty("sent") ?: false,
            )
        }.orEmpty()

fun parseRuleStatusResponse(responseJson: String): RuleStatus {
    val entries = responseJson.ruleResponseBody().jsonObjectEntries()

    fun property(name: String) = entries.firstOrNull { it.first == name }?.second
    return RuleStatus(
        log =
            property("log")
                ?.takeIf { it.startsWith("[") }
                ?.jsonArrayElements()
                ?.map { entry ->
                    RuleLogEntry(
                        at = entry.findJsonLongProperty("at") ?: 0,
                        ruleId = entry.findJsonStringProperty("rule_id").orEmpty(),
                        subject = entry.findJsonStringProperty("subject").orEmpty(),
                        count = entry.findJsonLongProperty("count")?.toInt() ?: 1,
                        failed = entry.findJsonBooleanProperty("failed") ?: false,
                        detail = entry.findJsonStringProperty("detail").orEmpty(),
                    )
                }.orEmpty(),
        running =
            property("running")
                ?.takeIf { it.startsWith("{") }
                ?.jsonObjectEntries()
                ?.associate { (id, left) -> id to (left.toIntOrNull() ?: 0) }
                .orEmpty(),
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
fun parseRuleSourceResponse(responseJson: String): String? = responseJson.findJsonStringProperty("source")

/** What a run of a saved rule on existing mail would take, and skip for want of a downloaded body. */
data class RuleMatches(
    val count: Int = 0,
    val withoutBody: Int = 0,
)

/** The answer to `mail.ruleMatches`. */
fun parseRuleMatchesResponse(responseJson: String): RuleMatches =
    RuleMatches(
        count = responseJson.findJsonLongProperty("count")?.toInt() ?: 0,
        withoutBody = responseJson.findJsonLongProperty("without_body")?.toInt() ?: 0,
    )

/** The `count` answering `mail.ruleMatches` and `mail.runRule`. */
fun parseRuleCountResponse(responseJson: String): Int = responseJson.findJsonLongProperty("count")?.toInt() ?: 0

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

/** The core's `body_links`, each read from its own top-level keys so a label
 *  can't pass for an href. The core leaves out an href that is the linked
 *  text itself. */
private fun parseBodyLinks(
    json: String,
    body: String,
): List<BodyLink> =
    json.jsonArrayElements().mapNotNull { element ->
        if (!element.startsWith('{')) return@mapNotNull null
        val entries = element.jsonObjectEntries().toMap()

        fun string(name: String): String? = entries[name]?.takeIf { it.startsWith('"') }?.readJsonString(0)?.value
        val start = entries["start"]?.toIntOrNull() ?: return@mapNotNull null
        val end = entries["end"]?.toIntOrNull() ?: return@mapNotNull null
        if (start < 0 || start >= end || end > body.length) return@mapNotNull null
        val href = string("href") ?: body.substring(start, end)
        BodyLink(start = start, end = end, href = href, label = string("label"))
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
)

fun parseCalendarEventsResponse(responseJson: String): List<CalendarItem> =
    responseJson
        .findJsonArrayProperty("events")
        ?.jsonArrayElements()
        ?.mapNotNull { element ->
            // Own keys only: titles and notes are the user's (or a sender's) text.
            val entries = element.jsonObjectEntries().toMap()

            fun string(name: String): String =
                entries[name]
                    ?.takeIf { it.startsWith('"') }
                    ?.readJsonString(0)
                    ?.value
                    .orEmpty()
            val id = string("id")
            if (id.isBlank()) return@mapNotNull null
            CalendarItem(
                id = id,
                key = string("key").ifBlank { id },
                source = string("source"),
                title = string("title"),
                notes = string("notes"),
                location = string("location"),
                start = entries["start"]?.toLongOrNull() ?: 0,
                end = entries["end"]?.toLongOrNull() ?: 0,
                allDay = entries["all_day"] == "true",
                recurring = entries["recurring"] == "true",
                repeat = string("repeat"),
                account = string("account"),
                threadId = string("thread_id"),
                response = string("response"),
                listId = string("list_id"),
                alerts =
                    entries["alerts"]
                        ?.takeIf { it.startsWith('[') }
                        ?.jsonArrayElements()
                        ?.mapNotNull { it.trim().toIntOrNull() },
                alertsAllDay = entries["alerts_all_day"]?.let { it == "true" },
                calendar = string("calendar"),
                inviteOccurrence = entries["invite_occurrence"] == "true",
                seriesDate = string("series_date"),
                seriesZone = string("series_zone"),
            )
        }.orEmpty()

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
        responseJson
            .findJsonArrayProperty("lists")
            ?.jsonArrayElements()
            ?.mapNotNull { item ->
                val id = item.findJsonStringProperty("id").orEmpty()
                if (id.isBlank()) {
                    null
                } else {
                    TaskListSummary(
                        id = id,
                        title = item.findJsonStringProperty("title").orEmpty(),
                        provider = item.findJsonStringProperty("provider").orEmpty(),
                        account = item.findJsonStringProperty("account").orEmpty(),
                        accountId = item.findJsonStringProperty("account_id").orEmpty(),
                        server = item.findJsonStringProperty("server").orEmpty(),
                        readOnly = item.findJsonBooleanProperty("read_only") ?: false,
                    )
                }
            }.orEmpty()
    return TaskListsResponse(lists, responseJson.findJsonStringProperty("default_list_id").orEmpty())
}

fun parseTasksResponse(responseJson: String): List<TaskSummary> =
    responseJson
        .findJsonArrayProperty("tasks")
        ?.jsonArrayElements()
        ?.mapNotNull(::parseTaskObject)
        .orEmpty()

fun parseClearedTaskCount(responseJson: String): Int = responseJson.findJsonLongProperty("removed")?.toInt() ?: 0

/**
 * The raw `restore` object a delete returned, or null when there is nothing to
 * put back. Deliberately not parsed into fields: the caller's only job is to
 * hand it back, and re-encoding it would be a chance to lose something.
 */
fun parseTaskRestorePayload(responseJson: String): String? = responseJson.findJsonPropertyValue("restore")?.takeIf { it.startsWith('{') }

private fun parseTaskObject(item: String): TaskSummary? {
    val id = item.findJsonStringProperty("id").orEmpty()
    if (id.isBlank()) return null
    return TaskSummary(
        id = id,
        listId = item.findJsonStringProperty("list_id").orEmpty(),
        title = item.findJsonStringProperty("title").orEmpty(),
        notes = item.findJsonStringProperty("notes").orEmpty(),
        dueAt = item.findJsonLongProperty("due_at") ?: 0,
        dueHasTime = item.findJsonBooleanProperty("due_has_time") ?: false,
        completedAt = item.findJsonLongProperty("completed_at") ?: 0,
        done = item.findJsonBooleanProperty("done") ?: false,
        account = item.findJsonStringProperty("account").orEmpty(),
        threadId = item.findJsonStringProperty("thread_id").orEmpty(),
        messageId = item.findJsonStringProperty("message_id").orEmpty(),
    )
}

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
