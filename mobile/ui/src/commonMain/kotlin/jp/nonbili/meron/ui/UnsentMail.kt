package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MessageCrypto
import jp.nonbili.meron.shared.buildReplyRecipients
import jp.nonbili.meron.shared.protocol.DraftForwards
import jp.nonbili.meron.shared.protocol.MessageReply
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put

private const val UNSENT_MAIL_KEY = "mobile_unsent_mail"

/** The files kept with one unsent mail, as base64; past this only its text is. */
private const val MAX_UNSENT_FILES = 8 * 1024 * 1024

/**
 * Mail written here that no server holds yet. Drafts live in the account's
 * Drafts folder, so without this one written offline, or a reply that failed
 * to send, would be gone once Android closes the app.
 */
internal data class UnsentMail(
    /** Which mail this is: later copies of it replace earlier ones. */
    val key: String,
    /** The conversation a quick reply belongs to; blank for the composer. */
    val threadId: String = "",
    val accountId: String = "",
    val from: String = "",
    val to: String = "",
    val cc: String = "",
    val bcc: String = "",
    val replyTo: String = "",
    val subject: String = "",
    val body: String = "",
    val inReplyTo: String = "",
    val references: String = "",
    val encrypt: Boolean? = null,
    val sign: Boolean? = null,
    /** The body holds decrypted text, so encryption may not be switched off. */
    val cryptoLocked: Boolean = false,
    /** It answers encrypted mail. */
    val replyEncrypted: Boolean = false,
    /** The saved draft these are later edits of; blank when there is none. */
    val draftId: String = "",
    /** What a quick reply answers: who it goes to must not change with the mail
     *  that comes in meanwhile. */
    val target: UnsentReplyTarget? = null,
    /** What of [body] is a quoted or forwarded message, and its own form. */
    val quote: ReplyQuote? = null,
    val forwards: DraftForwards? = null,
    val attachments: List<DraftAttachment> = emptyList(),
    /** Files of it are not in [attachments]: the draft on the server has them. */
    val filesLeftOut: Boolean = false,
) {
    fun toJson(): JsonObject =
        buildJsonObject {
            put("key", key)
            put("thread_id", threadId)
            put("account_id", accountId)
            put("from", from)
            put("to", to)
            put("cc", cc)
            put("bcc", bcc)
            put("reply_to", replyTo)
            put("subject", subject)
            put("body", body)
            put("in_reply_to", inReplyTo)
            put("references", references)
            encrypt?.let { put("encrypt", it) }
            sign?.let { put("sign", it) }
            put("crypto_locked", cryptoLocked)
            put("reply_encrypted", replyEncrypted)
            put("draft_id", draftId)
            target?.let { put("target", it.toJson()) }
            forwards?.let { put("forwards", Json.encodeToJsonElement(DraftForwards.serializer(), it)) }
            val tooLarge = (attachments + quote?.inlineAttachments.orEmpty()).sumOf { it.dataBase64.length.toLong() } > MAX_UNSENT_FILES
            put("files_left_out", filesLeftOut || tooLarge)
            if (!tooLarge) {
                put("attachments", filesToJson(attachments))
                quote?.let {
                    put("quote_text", it.text)
                    put("quote_html", it.html)
                    put("quote_marker", it.marker)
                    put("quote_files", filesToJson(it.inlineAttachments))
                }
            }
        }

    companion object {
        fun fromJson(value: JsonObject): UnsentMail =
            UnsentMail(
                key = value.text("key"),
                threadId = value.text("thread_id"),
                accountId = value.text("account_id"),
                from = value.text("from"),
                to = value.text("to"),
                cc = value.text("cc"),
                bcc = value.text("bcc"),
                replyTo = value.text("reply_to"),
                subject = value.text("subject"),
                body = value.text("body"),
                inReplyTo = value.text("in_reply_to"),
                references = value.text("references"),
                encrypt = value.boolOrNull("encrypt"),
                sign = value.boolOrNull("sign"),
                cryptoLocked = value.boolOrNull("crypto_locked") == true,
                replyEncrypted = value.boolOrNull("reply_encrypted") == true,
                draftId = value.text("draft_id"),
                target = (value["target"] as? JsonObject)?.let(UnsentReplyTarget::fromJson),
                filesLeftOut = value.boolOrNull("files_left_out") == true,
                attachments = filesFromJson(value["attachments"]),
                quote =
                    value.text("quote_html").takeIf { it.isNotBlank() }?.let {
                        ReplyQuote(
                            text = value.text("quote_text"),
                            html = it,
                            marker = value.text("quote_marker"),
                            inlineAttachments = filesFromJson(value["quote_files"]),
                        )
                    },
                forwards = value["forwards"]?.let { Json.decodeFromJsonElement(DraftForwards.serializer(), it) },
            )
    }
}

private fun filesToJson(files: List<DraftAttachment>): JsonArray =
    buildJsonArray {
        files.forEach { file ->
            add(
                buildJsonObject {
                    put("id", file.id)
                    put("name", file.displayName)
                    put("mime", file.mimeType)
                    put("data", file.dataBase64)
                    put("size", file.sizeBytes)
                    put("inline_id", file.inlineId)
                },
            )
        }
    }

private fun filesFromJson(value: JsonElement?): List<DraftAttachment> =
    (value as? JsonArray).orEmpty().map {
        val file = it.jsonObject
        DraftAttachment(
            id = file.text("id"),
            displayName = file.text("name"),
            mimeType = file.text("mime"),
            sizeBytes = file.text("size").toLongOrNull() ?: 0,
            dataBase64 = file.text("data"),
            inlineId = file.text("inline_id"),
        )
    }

/** Enough of the message a kept reply answers to address it when that message
 *  isn't among those loaded. */
internal data class UnsentReplyTarget(
    val id: String,
    val messageId: String = "",
    val from: String = "",
    val fromAddr: String = "",
    val to: String = "",
    val cc: String = "",
    val subject: String = "",
    val references: String = "",
    val encrypted: Boolean = false,
) {
    fun toJson(): JsonObject =
        buildJsonObject {
            put("id", id)
            put("message_id", messageId)
            put("from", from)
            put("from_addr", fromAddr)
            put("to", to)
            put("cc", cc)
            put("subject", subject)
            put("references", references)
            put("encrypted", encrypted)
        }

    /** The message among [messages], or what stands in for it. */
    fun message(messages: List<MessageBody>): MessageBody =
        messages.firstOrNull { it.id == id }
            ?: messageId.takeIf { it.isNotBlank() }?.let { wanted -> messages.firstOrNull { it.messageId == wanted } }
            ?: MessageBody(
                id = id,
                from = from,
                fromAddr = fromAddr,
                to = "",
                subject = subject,
                body = "",
                messageId = messageId,
                references = references,
                reply = MessageReply(to = to, cc = cc, allTo = to, allCc = cc),
                crypto = if (encrypted) MessageCrypto(encrypted = true) else null,
            )

    companion object {
        fun of(message: MessageBody): UnsentReplyTarget {
            val recipients = buildReplyRecipients(message)
            return UnsentReplyTarget(
                id = message.id,
                messageId = message.messageId,
                from = message.from,
                fromAddr = message.fromAddr,
                to = recipients.to,
                cc = recipients.cc,
                subject = message.subject,
                references = message.references,
                encrypted = message.crypto?.encrypted == true,
            )
        }

        fun fromJson(value: JsonObject): UnsentReplyTarget =
            UnsentReplyTarget(
                id = value.text("id"),
                messageId = value.text("message_id"),
                from = value.text("from"),
                fromAddr = value.text("from_addr"),
                to = value.text("to"),
                cc = value.text("cc"),
                subject = value.text("subject"),
                references = value.text("references"),
                encrypted = value.boolOrNull("encrypted") == true,
            )
    }
}

/** What is kept, oldest first, and the order its writes go in. */
internal class UnsentMailStore {
    private val lock = Mutex()
    private var mails: List<UnsentMail>? = null

    /** The last write failed: what is stored is older than [mails]. */
    private var behind = false

    /** Mails being saved or sent now: not to be offered as left over. */
    val busy = mutableSetOf<String>()

    suspend fun all(read: suspend () -> List<UnsentMail>): List<UnsentMail> = lock.withLock { mails ?: read().also { mails = it } }

    /** What is kept under [key], once anything was read. */
    fun keptNow(key: String): UnsentMail? = mails?.firstOrNull { it.key == key }

    suspend fun change(
        read: suspend () -> List<UnsentMail>,
        write: suspend (List<UnsentMail>) -> Unit,
        change: (List<UnsentMail>) -> List<UnsentMail>,
    ) = lock.withLock {
        val before = mails ?: read()
        val after = change(before)
        mails = after
        if (after != before || behind) {
            behind = true
            write(after)
            behind = false
        }
    }
}

/** Where it is kept: on this device also when the mail is a server's, which may
 *  be out of reach just when this is needed. */
private val MeronMobileState.unsentCore: MeronCore get() = mobileHost.deviceCore ?: core

private val MeronMobileState.unsentPref: String
    get() = if (mobileHost.deviceCore == null) UNSENT_MAIL_KEY else unsentMailPref(mobileHost.profileId)

/** The setting that keeps a server profile's unsent mail in the device's own store. */
fun unsentMailPref(profileId: String): String = "$UNSENT_MAIL_KEY:$profileId"

private suspend fun MeronMobileState.readUnsent(): List<UnsentMail> {
    val key = unsentPref
    val prefs = coreCall("app.prefsGet", buildJsonObject { put("keys", buildJsonArray { add(JsonPrimitive(key)) }) }, unsentCore)["prefs"]
    return ((prefs as? JsonObject)?.get(key) as? JsonArray).orEmpty().mapNotNull {
        runCatching { UnsentMail.fromJson(it.jsonObject) }.getOrNull()
    }
}

/** Whether the change is stored. */
private suspend fun MeronMobileState.changeUnsent(change: (List<UnsentMail>) -> List<UnsentMail>): Boolean =
    runCatching {
        unsentMail.change(
            read = { readUnsent() },
            write = { mails ->
                coreCall(
                    "app.prefsSet",
                    buildJsonObject {
                        put("key", unsentPref)
                        put("value", if (mails.isEmpty()) JsonNull else JsonArray(mails.map { it.toJson() }))
                    },
                    unsentCore,
                )
            },
            change = change,
        )
    }.isSuccess

/** Whether [mail] is safe on the device now. */
internal suspend fun MeronMobileState.keepUnsent(mail: UnsentMail): Boolean = changeUnsent { mails -> mails.filterNot { it.key == mail.key } + mail }

/** Forget a mail that is on a server or was thrown away; with [saved], only
 *  while that is still what is kept of it. */
internal suspend fun MeronMobileState.dropUnsent(
    key: String,
    saved: UnsentMail? = null,
) {
    if (key.isNotBlank()) changeUnsent { mails -> mails.filterNot { it.key == key && (saved == null || it == saved) } }
}

/** Forget what was kept of a reply while it was written, now that it is being
 *  sent: [kept] at the click, or saved since with all that [sent] has. */
internal suspend fun MeronMobileState.dropUnsentReply(
    threadId: String,
    kept: UnsentMail?,
    sent: UnsentMail?,
) {
    if (sent == null) return
    val key = unsentReplyKey(threadId)
    changeUnsent { mails ->
        mails.filterNot {
            it.key == key && (it == kept || (it.body == sent.body && it.attachments == sent.attachments && it.target == sent.target))
        }
    }
}

/** [draftId] holds a later reply now, which one that failed before must not replace. */
internal suspend fun MeronMobileState.releaseSentFromDraft(draftId: String) {
    val id = draftId.normalizedComposeDraftId()
    changeUnsent { mails ->
        mails.map { if (it.key.startsWith("sent:") && it.draftId.normalizedComposeDraftId() == id) it.copy(draftId = "") else it }
    }
}

private suspend fun MeronMobileState.allUnsent(): List<UnsentMail> = runCatching { unsentMail.all { readUnsent() } }.getOrDefault(emptyList())

/** What the composer holds, or null when that is nothing the user wrote. */
internal fun MeronMobileState.composeUnsent(): UnsentMail? {
    if (composeIsBlank()) return null
    if (composeUnsentKey.isBlank()) composeUnsentKey = "compose:${currentTimeMillis()}-${localSendSequence++}"
    val draft = currentComposeDraft()
    val folded = composeFoldedQuote?.takeUnless { composeEncrypt == false && composeReplyEncrypted }
    return UnsentMail(
        key = composeUnsentKey,
        accountId = composeLostAccountId.ifBlank { selectedComposeIdentity()?.accountId.orEmpty() },
        // The address shown, which is another than the one picked when its
        // account can't send; a lost account's own is kept with it.
        from = selectedComposeIdentity()?.email?.takeIf { composeLostAccountId.isBlank() } ?: composeFromEmail,
        to = to,
        cc = cc,
        bcc = bcc,
        replyTo = replyTo,
        subject = subject,
        body = draft.body,
        inReplyTo = composeInReplyTo,
        references = composeReferences,
        encrypt = composeEncrypt,
        sign = composeSign,
        // A quote folded away until now is in the kept text.
        cryptoLocked = composeCryptoLocked || (composeReplyEncrypted && composeFoldedQuote != null && composeEncrypt != false),
        replyEncrypted = composeReplyEncrypted,
        draftId = composeDraftId.takeIf { composeDraftSaved }.orEmpty(),
        quote =
            (folded ?: ReplyQuote(composeReplyQuote, composeForwardHtml, composeQuoteMarker, composeForwardInlineAttachments))
                .takeIf { it.html.isNotBlank() },
        forwards = composeForwards,
        attachments = attachments,
    )
}

/** Put a mail left over from before into a composer just opened, blank. */
internal fun MeronMobileState.restoreUnsentCompose() {
    val generation = composeSessionGeneration
    scope.launch {
        val mail = allUnsent().lastOrNull { it.threadId.isBlank() && it.key !in unsentMail.busy } ?: return@launch
        if (generation == composeSessionGeneration && screen == Screen.Compose && composeIsBlank()) fillComposer(mail)
    }
}

/** Put later edits of the draft just opened, which never reached the server, over it. */
internal fun MeronMobileState.restoreUnsentDraftEdits() {
    val generation = composeSessionGeneration
    val draftId = composeDraftId.normalizedComposeDraftId().ifBlank { return }
    val accountId = composeDraftAccountId
    val opened = composeUnsent()
    // As the server has it, until the user edits it.
    composeSavedMail = opened
    scope.launch {
        val mail =
            allUnsent().lastOrNull {
                it.threadId.isBlank() && it.key !in unsentMail.busy && it.accountId == accountId && it.draftId.normalizedComposeDraftId() == draftId
            } ?: return@launch
        if (generation == composeSessionGeneration && screen == Screen.Compose && composeUnsent() == opened) fillComposer(mail)
    }
}

private fun MeronMobileState.fillComposer(mail: UnsentMail) {
    // From here the composer holds it, so the failed send's own retry must not send it as well.
    pendingComposeSend?.takeIf { it.unsentKey == mail.key }?.let { pending ->
        if (pendingCertificateRetry == PendingCertificateRetry.Compose(pending)) pendingCertificateRetry = null
        pendingComposeSend = null
    }
    composeUnsentKey = mail.key
    composeFromAccountId = mail.accountId.takeIf { id -> composeIdentityCandidates().any { it.accountId == id } }.orEmpty()
    composeLostAccountId = mail.accountId.takeIf { composeFromAccountId.isBlank() }.orEmpty()
    composeFromEmail = mail.from
    to = mail.to
    cc = mail.cc
    bcc = mail.bcc
    replyTo = mail.replyTo
    composeAddedDefaults = null
    subject = mail.subject
    val overDraft = composeDraftSaved && composeDraftAccountId == mail.accountId && composeDraftId.normalizedComposeDraftId() == mail.draftId.normalizedComposeDraftId()
    // The signature it was written with is part of the text by now, and so is
    // the quote.
    composeSignature = null
    composeFoldedQuote = null
    // What the draft holds stays when this kept only the text.
    if (!overDraft || !mail.filesLeftOut) {
        applyReplyQuote(mail.quote)
        attachments = mail.attachments
    }
    composeForwards = mail.forwards
    body = mail.body
    composeInReplyTo = mail.inReplyTo
    composeReferences = mail.references
    composeEncrypt = mail.encrypt
    composeSign = mail.sign
    composeCryptoLocked = mail.cryptoLocked
    composeReplyEncrypted = mail.replyEncrypted
    if (!overDraft && mail.draftId.isNotBlank() && composeFromAccountId.isNotBlank() && !mail.filesLeftOut) {
        composeDraftId = mail.draftId
        composeDraftSaved = true
        composeDraftAccountId = composeFromAccountId
    }
    composeIncompleteMail = if (mail.filesLeftOut) composeUnsent() else null
    // Not saved until the user has seen what is different about it.
    when {
        composeLostAccountId.isNotBlank() -> status = trs("mobile.status.unsentAccountGone")
        mail.filesLeftOut -> status = trs("mobile.status.unsentFilesLeftOut")
        else -> autoSaveComposeDraft()
    }
}

internal fun unsentReplyKey(threadId: String): String = "reply:$threadId"

/** What the bar of [threadId] holds, as it is kept on the device. */
internal fun MeronMobileState.quickReplyUnsent(
    threadId: String,
    answered: MessageBody?,
    body: String,
    attachments: List<DraftAttachment>,
    filesLeftOut: Boolean = false,
): UnsentMail =
    UnsentMail(
        key = unsentReplyKey(threadId),
        threadId = threadId,
        from = quickReplyFrom,
        body = body,
        draftId = quickReplyDraftId.takeIf { quickReplyDraftSaved }.orEmpty(),
        target = answered?.let(UnsentReplyTarget::of),
        attachments = attachments,
        filesLeftOut = filesLeftOut,
    )

/** Put a reply that never went out back in the bar of its conversation. */
internal fun MeronMobileState.restoreUnsentReply(threadId: String) {
    if (conversationFooter != ConversationFooter.Reply) return
    val target = quickReplyTarget
    scope.launch {
        val kept = allUnsent().filter { it.threadId == threadId }
        // What was being written goes first: a reply that failed before it waits
        // for the bar to be free again, rather than take its place.
        val mail = kept.firstOrNull { it.key == unsentReplyKey(threadId) } ?: kept.firstOrNull() ?: return@launch
        if (mail.key in unsentMail.busy) return@launch
        val barIsThisConversations =
            quickReplyThreadId == threadId &&
                selectedCoreThread?.backendThreadId() == threadId &&
                voiceNotes?.recording != true &&
                !(quickReplySendInFlight && quickReplySendThreadId == threadId)
        if (!barIsThisConversations) return@launch
        // The saved draft these are later edits of, just loaded and untouched.
        val editsDraft =
            mail.draftId.isNotBlank() &&
                quickReplyDraftSaved &&
                quickReplyDraftId.normalizedComposeDraftId() == mail.draftId.normalizedComposeDraftId() &&
                quickReplyBody == quickReplyLoadedText &&
                !quickReplyFilesChanged() &&
                quickReplyTarget == target
        val barIsFree = quickReplyIsBlank() && quickReplyDraftId.isBlank() && quickReplyTarget == null
        if (!barIsFree && !editsDraft) return@launch
        // From here the bar holds it, so its Retry must not send it as well.
        pendingQuickReplySend?.takeIf { it.unsentKey == mail.key }?.let { pending ->
            if (pendingCertificateRetry == PendingCertificateRetry.QuickReply(pending)) pendingCertificateRetry = null
            messages = messages.filterNot { it.id == pending.tempMessageId }
            pendingQuickReplySend = null
            quickReplyFailure = ""
        }
        ++quickReplyGeneration
        loadQuickReplyDraftText(mail.body, quickReplyDraftId, null)
        // Not on a server yet: Back has to save it.
        quickReplyLoadedText = ""
        if (mail.from.isNotBlank()) quickReplyFrom = mail.from
        mail.target?.let { target ->
            val answered = target.message(messages)
            quickReplyTarget = answered.takeUnless { it.id == quickReplyParent(messages = messages)?.id }
        }
        if (!editsDraft) {
            quickReplyAttachments = mail.attachments
        } else if (!mail.filesLeftOut) {
            quickReplyAttachmentsLoad = null
            quickReplyAttachments = mail.attachments
        } else {
            // The draft's own are here, or join these once they are.
            quickReplyAttachments = quickReplyLoadedAttachments + mail.attachments
        }
        quickReplyUnsentKept = true
        if (mail.key != unsentReplyKey(threadId)) {
            if (keepUnsent(mail.copy(key = unsentReplyKey(threadId)))) dropUnsent(mail.key)
        }
        if (mail.filesLeftOut) status = trs("mobile.status.unsentFilesLeftOut") else autoSaveQuickReplyDraft()
    }
}

/** The user emptied the bar: what was kept of it goes too. */
internal fun MeronMobileState.dropUnsentQuickReply() {
    if (!quickReplyUnsentKept || quickReplyThreadId.isBlank()) return
    quickReplyUnsentKept = false
    val key = unsentReplyKey(quickReplyThreadId)
    scope.launch { dropUnsent(key) }
}

private fun MeronMobileState.quickReplyFilesChanged(): Boolean = quickReplyAttachments != quickReplyLoadedAttachments

/** The app leaves the screen, and Android may close it: keep what is being
 *  written and not saved yet. */
internal fun MeronMobileState.keepUnsentOnStop() {
    if (!coreLoaded) return
    val written = if (screen == Screen.Compose && !composeSendInFlight) composeUnsent() else null
    val compose = written?.takeIf { it != composeSavedMail && it != composeIncompleteMail }
    // Edits kept before and taken back since are not to return.
    val composeTakenBack =
        composeUnsentKey.takeIf {
            it.isNotBlank() && screen == Screen.Compose && !composeSendInFlight && (written == null || written == composeSavedMail)
        }
    val threadId = quickReplyThreadId
    val writtenReply =
        if (threadId.isNotBlank() && !quickReplyIsBlank()) {
            quickReplyUnsent(
                threadId = threadId,
                answered = quickReplyAnswered(),
                body = quickReplyOutgoingText(),
                attachments = quickReplyAttachments,
                filesLeftOut = quickReplyAttachmentsLoad != null,
            )
        } else {
            null
        }
    // The draft as it was last saved, or as it was opened.
    val saved = quickReplySavedMail?.takeIf { it.threadId == threadId && it.draftId == writtenReply?.draftId }
    val replyIsSaved =
        if (saved != null) writtenReply == saved else quickReplyBody == quickReplyLoadedText && !quickReplyFilesChanged()
    if (quickReplyDraftSaved && replyIsSaved) dropUnsentQuickReply()
    val reply = writtenReply?.takeUnless { replyIsSaved }
    if (composeTakenBack != null) scope.launch(start = CoroutineStart.UNDISPATCHED) { dropUnsent(composeTakenBack) }
    if (compose == null && reply == null) return
    if (reply != null) quickReplyUnsentKept = true
    scope.launch(start = CoroutineStart.UNDISPATCHED) { listOfNotNull(compose, reply).forEach { keepUnsent(it) } }
}
