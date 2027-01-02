package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.ui.input.key.key
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddedDefaults
import jp.nonbili.meron.shared.Addressing
import jp.nonbili.meron.shared.AllocateIdentityParams
import jp.nonbili.meron.shared.AttachmentReadParams
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.ContactSuggestParams
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.DiscardDraftParams
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.FORWARD_QUOTE_MARKER
import jp.nonbili.meron.shared.ForwardInlineImage
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.SignatureMark
import jp.nonbili.meron.shared.SignaturePlacement
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSendIdentities
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.attachmentToDraftAttachment
import jp.nonbili.meron.shared.bodyWithSignature
import jp.nonbili.meron.shared.bodyWithSwappedSignature
import jp.nonbili.meron.shared.defaultSenderFrom
import jp.nonbili.meron.shared.detectReplyFromIdentity
import jp.nonbili.meron.shared.detectSenderFromIdentity
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.forwardHtmlForSend
import jp.nonbili.meron.shared.forwardInlineImages
import jp.nonbili.meron.shared.forwardableAttachments
import jp.nonbili.meron.shared.hasReplyQuote
import jp.nonbili.meron.shared.inlineImageToDraftAttachment
import jp.nonbili.meron.shared.mayQuoteOriginal
import jp.nonbili.meron.shared.messageEditAsNewDraft
import jp.nonbili.meron.shared.messageForwardDraft
import jp.nonbili.meron.shared.newDraftMessageId
import jp.nonbili.meron.shared.noSignatureMark
import jp.nonbili.meron.shared.parseAllocatedMessageId
import jp.nonbili.meron.shared.parseAttachmentDataResponse
import jp.nonbili.meron.shared.parseContactSuggestResponse
import jp.nonbili.meron.shared.plainTextToHtml
import jp.nonbili.meron.shared.protocol.ComposeDefaults
import jp.nonbili.meron.shared.protocol.DraftForwards
import jp.nonbili.meron.shared.recipientTail
import jp.nonbili.meron.shared.replaceRecipientTail
import jp.nonbili.meron.shared.replyAllAddsRecipients
import jp.nonbili.meron.shared.replyQuoteAttribution
import jp.nonbili.meron.shared.replyQuotedHtmlBody
import jp.nonbili.meron.shared.replyQuotedPlainBody
import jp.nonbili.meron.shared.resolveSignatureHtml
import jp.nonbili.meron.shared.signaturePlainText
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.toReplyMailParams
import jp.nonbili.meron.shared.toSaveDraftParams
import jp.nonbili.meron.shared.toSendMailParams
import jp.nonbili.meron.shared.untrustedCertificateProtocol
import jp.nonbili.meron.shared.withDefaults
import jp.nonbili.meron.shared.withDefaultsSwapped
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

// Only touched from the main thread (all send paths run in the UI scope).
internal var localSendSequence = 0L

internal fun MeronMobileState.defaultSendAccountId(): String =
    selectedCoreAccountId.takeIf { selected ->
        selected != UNIFIED_ACCOUNT_ID && coreAccounts.any { it.id == selected && !accountSummaryIsRss(it) }
    } ?: coreAccounts.firstOrNull { !accountSummaryIsRss(it) }?.id.orEmpty()

internal fun MeronMobileState.composeIdentityCandidates(): List<SendIdentity> =
    coreAccounts
        .filter { !accountSummaryIsRss(it) && !it.needsReconnect }
        .flatMap { accountSendIdentities(it) }

/** Who the draft is sent from. With no account picked, that is the default From
 *  of the one new mail goes out from. */
internal fun MeronMobileState.selectedComposeIdentity(): SendIdentity? {
    val candidates = composeIdentityCandidates()
    return candidates.firstOrNull { it.accountId == composeFromAccountId && it.email == composeFromEmail }
        ?: candidates.firstOrNull { it.accountId == composeFromAccountId }
        ?: run {
            val primary = candidates.firstOrNull { it.accountId == defaultSendAccountId() } ?: candidates.firstOrNull()
            val from = defaultSenderFrom(coreAccounts.firstOrNull { it.id == primary?.accountId })
            candidates.firstOrNull { it.accountId == primary?.accountId && it.email == from } ?: primary
        }
}

/**
 * The signature for a draft sent from [accountId], already converted to the
 * plain text the composer edits. Blank when nothing is configured.
 */
internal fun MeronMobileState.signatureTextFor(accountId: String): String {
    val account = coreAccounts.firstOrNull { it.id == accountId }
    return signaturePlainText(resolveSignatureHtml(account, appSignatureHtml))
}

/**
 * Seed a fresh draft body with the sending account's signature, remembering what
 * was inserted so a later change of identity can swap it out.
 */
internal fun MeronMobileState.seedBodyWithSignature(
    body: String,
    accountId: String,
    placement: SignaturePlacement = SignaturePlacement.BelowText,
): String {
    val signature = signatureTextFor(accountId)
    // The placement is recorded even when the account sends no signature, so a
    // forward that later moves to an account with one still puts it above the
    // quote rather than after it.
    composeSignature = if (signature.isBlank()) noSignatureMark(placement) else SignatureMark(signature, placement)
    return bodyWithSignature(body, signature, placement)
}

/**
 * Move the draft to another send identity, swapping the signature it carries for
 * the new account's. Sending account B's mail under account A's signature is
 * worse than no signature at all; an edited signature is left alone.
 */
internal fun MeronMobileState.changeComposeIdentity(
    accountId: String,
    email: String,
) {
    if (accountId != composeDraftAccountId && composeDraftSaved && composeDraftAccountId.isNotBlank() && composeDraftId.isNotBlank()) {
        val owner = ComposeDraftOwner(composeDraftAccountId, composeDraftId, composeDraftThreadId())
        if (owner !in composeDraftCleanupOwners) composeDraftCleanupOwners = composeDraftCleanupOwners + owner
        composeDraftId = newDraftMessageId(accountId)
        composeDraftSaved = false
        composeDraftAccountId = ""
    }
    val suggestionsAccountId = selectedComposeIdentity()?.accountId
    composeLostAccountId = ""
    composeFromAccountId = accountId
    composeFromEmail = email
    if (suggestionsAccountId != accountId) swapComposeDefaults()
    refreshRecipientSuggestionsAfterIdentityChange(suggestionsAccountId)
    val sessionGeneration = composeSessionGeneration
    val identityGeneration = ++composeIdentityGeneration
    if (!appSignatureLoaded) {
        composeSignaturePending = true
        scope.launch {
            awaitAppSignatureLoaded()
            if (sessionGeneration == composeSessionGeneration && identityGeneration == composeIdentityGeneration) {
                applyComposeIdentitySignature(accountId)
                composeSignaturePending = false
            }
        }
        return
    }
    applyComposeIdentitySignature(accountId)
    composeSignaturePending = false
}

private fun MeronMobileState.applyComposeIdentitySignature(accountId: String) {
    val swapped = bodyWithSwappedSignature(body, composeSignature, signatureTextFor(accountId))
    body = swapped.body
    composeSignature = swapped.tracking
}

private fun MeronMobileState.composeAddressing() = Addressing(to = to, cc = cc, bcc = bcc, replyTo = replyTo)

internal fun MeronMobileState.composeDefaults(): ComposeDefaults? {
    val accountId = selectedComposeIdentity()?.accountId ?: defaultSendAccountId()
    return coreAccounts.firstOrNull { it.id == accountId }?.composeDefaults
}

private fun MeronMobileState.applyComposeAddressing(
    addressed: Addressing,
    added: AddedDefaults,
) {
    cc = addressed.cc
    bcc = addressed.bcc
    replyTo = addressed.replyTo
    composeAddedDefaults = added
}

/** Start a draft with the Reply-To, Cc and Bcc set for the account it is sent
 *  from. Called once its own addresses and From are in place. */
internal fun MeronMobileState.addComposeDefaults() {
    val (addressed, added) = composeAddressing().withDefaults(composeDefaults())
    applyComposeAddressing(addressed, added)
}

/** Trade the old account's defaults for the new one's. Not in a draft opened as
 *  it was saved, whose addresses are as the user left them. */
private fun MeronMobileState.swapComposeDefaults() {
    val before = composeAddedDefaults ?: return
    val held = currentComposeSeed()
    val (addressed, added) = composeAddressing().withDefaultsSwapped(before, composeDefaults())
    applyComposeAddressing(addressed, added)
    // A field nobody has typed in still counts as untouched, see [composeIsBlank].
    val now = currentComposeSeed()
    composeSeed =
        composeSeed.copy(
            cc = if (held.cc == composeSeed.cc) now.cc else composeSeed.cc,
            bcc = if (held.bcc == composeSeed.bcc) now.bcc else composeSeed.bcc,
            replyTo = if (held.replyTo == composeSeed.replyTo) now.replyTo else composeSeed.replyTo,
        )
}

internal fun MeronMobileState.clearComposeDraftState() {
    attachments = emptyList()
    composeSignature = null
    to = ""
    cc = ""
    bcc = ""
    replyTo = ""
    composeAddedDefaults = null
    subject = ""
    body = ""
    composeLostAccountId = ""
    composeFromAccountId = ""
    composeFromEmail = ""
    composeSignaturePending = false
    ++composeIdentityGeneration
    composeDraftId = ""
    composeDraftSaved = false
    composeDraftAccountId = ""
    composeInReplyTo = ""
    composeEncrypt = null
    composeSign = null
    composeCryptoLocked = false
    composeReplyEncrypted = false
    composeReferences = ""
    composeForwards = null
    composeForwardHtml = ""
    composeForwardInlineAttachments = emptyList()
    composeQuoteMarker = FORWARD_QUOTE_MARKER
    composeReplyQuote = ""
    composeFoldedQuote = null
    composeSeed = ComposeSeed()
    composeUnsentKey = ""
    composeSavedMail = null
    recipientSuggestionField = ""
    recipientSuggestions = emptyList()
}

/**
 * The composer with the signature this app seeded taken back out, and a reply's
 * seeded quote with it while the quote is untouched. A signature the user has
 * typed into can no longer be identified (see [bodyWithSwappedSignature]), which
 * is the same answer as "this text is theirs now". Mirrors the reply bar's
 * [quickReplyIsBlank].
 */
private fun MeronMobileState.composeBodyWithoutSignature(): String {
    val quoteAt = if (composeReplyQuote.isBlank()) -1 else body.lastIndexOf(composeReplyQuote)
    val written = if (quoteAt < 0) body else body.removeRange(quoteAt, quoteAt + composeReplyQuote.length)
    val mark = composeSignature ?: return written
    if (mark.text.isBlank()) return written
    val swapped = bodyWithSwappedSignature(written, mark, "")
    return if (swapped.tracking == null) written else swapped.body
}

/**
 * Whether the composer holds nothing the user put there. A seeded signature does
 * not count as content: it is not something they wrote, and saving on it leaves
 * an empty draft behind for every composer merely opened and closed again.
 */
internal fun MeronMobileState.composeIsBlank(): Boolean = composeBodyWithoutSignature().isBlank() && currentComposeSeed() == composeSeed

/** Records what a freshly opened composer holds, so [composeIsBlank] can tell it apart from the user's own writing. */
internal fun MeronMobileState.rememberComposeSeed() {
    composeSeed = currentComposeSeed()
}

private fun MeronMobileState.currentComposeSeed(): ComposeSeed =
    ComposeSeed(
        to = recipientEntries(to),
        cc = recipientEntries(cc),
        bcc = recipientEntries(bcc),
        replyTo = replyTo.trim(),
        subject = subject.trim(),
        attachments = attachments,
    )

internal fun recipientEntries(value: String): List<String> {
    val (completed, active) = parseRecipients(value)
    return (completed + active).map { it.trim() }.filter { it.isNotEmpty() }
}

// The draft as the core should receive it: the plain body the composer edits,
// plus — for a forward or a quoted reply — the rebuilt HTML alternative and the
// inline images it references. A reply whose quote the user has edited goes out
// plain: the cached HTML quote would no longer say what the plain one does.
internal fun MeronMobileState.currentComposeDraft(): ComposeDraft {
    composeFoldedQuote?.takeUnless { composeEncrypt == false && composeReplyEncrypted }?.let { quote ->
        // A folded quote goes out under whatever the body holds.
        val own = body.trim()
        val html = if (quote.html.isBlank()) "" else plainTextToHtml(own) + quote.html
        return ComposeDraft(
            to = to.trim(),
            cc = cc.trim(),
            bcc = bcc.trim(),
            replyTo = replyTo.trim(),
            subject = subject.trim(),
            body = if (own.isBlank()) quote.text.trim() else own + quote.text,
            attachments = if (html.isBlank()) attachments else attachments + quote.inlineAttachments,
            html = html,
        )
    }
    val quoteIntact = composeReplyQuote.isBlank() || body.trim().endsWith(composeReplyQuote)
    val html = if (quoteIntact) forwardHtmlForSend(body.trim(), composeForwardHtml, composeQuoteMarker) else ""
    return ComposeDraft(
        to = to.trim(),
        cc = cc.trim(),
        bcc = bcc.trim(),
        replyTo = replyTo.trim(),
        subject = subject.trim(),
        body = body.trim(),
        // The inline images exist only to back the quote's cid: refs. If the
        // quote is gone the HTML is empty, and attaching them would ship files
        // nothing references.
        attachments = if (html.isBlank()) attachments else attachments + composeForwardInlineAttachments,
        html = html,
    )
}

/** Contacts matching [query]: those [accountId] writes to, and the device's own. */
internal suspend fun MeronMobileState.recipientSuggestionsFor(
    query: String,
    accountId: String,
): List<ContactSuggestion> =
    coroutineScope {
        val from = suggestContactsFrom
        val deviceContacts = services.deviceContacts.takeIf { suggestDeviceContacts }
        // Asked together, so the device's contacts don't wait for a slow server.
        val onDevice =
            async(ioDispatcher) {
                runCatching {
                    deviceContacts
                        ?.takeIf { it.allowed() }
                        ?.search(query, RECIPIENT_SUGGESTION_LIMIT)
                        .orEmpty()
                }.getOrDefault(emptyList())
            }
        val known =
            runCatching {
                withContext(ioDispatcher) {
                    parseContactSuggestResponse(
                        MobileMailCommandClient(core).suggestContacts(
                            ContactSuggestParams(
                                accountId = accountId,
                                query = query,
                                limit = RECIPIENT_SUGGESTION_LIMIT,
                                from = from,
                            ),
                        ),
                    )
                }
            }.getOrDefault(emptyList())
        mergeRecipientSuggestions(known, onDevice.await())
    }

internal fun MeronMobileState.loadRecipientSuggestions(
    field: String,
    value: String,
) {
    // The From account's correspondents, not the mailbox the list is showing.
    val accountId = selectedComposeIdentity()?.accountId ?: defaultSendAccountId()
    if (accountId.isBlank() || !coreLoaded) {
        recipientSuggestions = emptyList()
        recipientSuggestionField = field
        return
    }
    recipientSuggestionField = field
    // Each call supersedes the one before: a lookup still waiting never runs,
    // and one already with the core is dropped when it answers, so a slow
    // answer for "c" cannot replace the list for "ch".
    val generation = ++recipientSuggestionGeneration
    recipientSuggestionJob?.cancel()
    val query = recipientTail(value)
    if (query.isBlank()) {
        // Nothing is listed for an empty token, so there is nothing to ask.
        recipientSuggestions = emptyList()
        return
    }
    recipientSuggestionJob =
        scope.launch {
            delay(RECIPIENT_SUGGESTION_DEBOUNCE_MS)
            val merged = recipientSuggestionsFor(query, accountId)
            if (generation != recipientSuggestionGeneration || !recipientSuggestionsCurrent(field, accountId)) return@launch
            recipientSuggestions = merged
        }
}

private const val RECIPIENT_SUGGESTION_LIMIT = 6

/** Places in a full list kept for the device's contacts. */
private const val DEVICE_SUGGESTION_PLACES = 2

/**
 * Meron's own suggestions first, as it ranks them by the user's mail, then the
 * [device] contacts it doesn't already list. Those keep a few places, or a
 * short query that much of the mail matches would never show one.
 */
internal fun mergeRecipientSuggestions(
    known: List<ContactSuggestion>,
    device: List<ContactSuggestion>,
): List<ContactSuggestion> {
    val listed = known.map { it.addr.lowercase() }.toSet()
    val added = device.filter { it.addr.lowercase() !in listed }.distinctBy { it.addr.lowercase() }
    val kept = known.take(RECIPIENT_SUGGESTION_LIMIT - minOf(added.size, DEVICE_SUGGESTION_PLACES))
    return kept + added.take(RECIPIENT_SUGGESTION_LIMIT - kept.size)
}

/** Turns device contacts in autocomplete on or off, asking for access first. */
internal fun MeronMobileState.changeSuggestDeviceContacts(enabled: Boolean) {
    fun save(value: Boolean) {
        suggestDeviceContacts = value
        deviceContactsRefused = false
        saveAppBoolean(prefs, SUGGEST_DEVICE_CONTACTS_PREF, value)
    }

    val contacts = services.deviceContacts
    when {
        !enabled || contacts == null -> {
            save(false)
        }

        contacts.allowed() -> {
            save(true)
        }

        else -> {
            contacts.requestAccess { allowed ->
                save(allowed)
                deviceContactsRefused = !allowed
            }
        }
    }
}

/** Long enough to skip the lookups a burst of typing would start, as on desktop. */
internal const val RECIPIENT_SUGGESTION_DEBOUNCE_MS = 120L

/** Whether a lookup for [field] under [accountId] still answers what is on screen. */
private fun MeronMobileState.recipientSuggestionsCurrent(
    field: String,
    accountId: String,
): Boolean = recipientSuggestionField == field && (selectedComposeIdentity()?.accountId ?: defaultSendAccountId()) == accountId

/**
 * Suggestions are one account's correspondents, so a From that moved to another
 * account makes the listed ones wrong: drop them and look the token up again.
 * An alias of the same account changes nothing.
 */
private fun MeronMobileState.refreshRecipientSuggestionsAfterIdentityChange(previousAccountId: String?) {
    if (selectedComposeIdentity()?.accountId == previousAccountId) return
    val value =
        when (recipientSuggestionField) {
            "to" -> to
            "cc" -> cc
            "bcc" -> bcc
            else -> return
        }
    recipientSuggestions = emptyList()
    loadRecipientSuggestions(recipientSuggestionField, value)
}

internal fun MeronMobileState.acceptRecipientSuggestion(
    field: String,
    contact: ContactSuggestion,
) {
    when (field) {
        "to" -> to = replaceRecipientTail(to, contact)
        "cc" -> cc = replaceRecipientTail(cc, contact)
        "bcc" -> bcc = replaceRecipientTail(bcc, contact)
    }
    recipientSuggestions = emptyList()
}

/** The recipients in these fields that have no @, so are no address at all. */
internal fun incompleteRecipients(vararg fields: String): List<String> = fields.flatMap(::recipientEntries).filterNot { "@" in parseEmailRecipient(it).second }

private suspend fun MeronMobileState.confirmIncompleteRecipients(recipients: List<String>): Boolean {
    val answer = CompletableDeferred<Boolean>()
    incompleteRecipientQuestion = recipients.joinToString() to answer
    return try {
        answer.await()
    } finally {
        if (incompleteRecipientQuestion?.second == answer) incompleteRecipientQuestion = null
    }
}

internal fun MeronMobileState.sendMail(
    sendAt: Long? = null,
    addressesConfirmed: Boolean = false,
) {
    if (composeSendInFlight) return
    if (composeSignaturePending || !appSignatureLoaded) {
        status = trs("mobile.status.waitingForSignatureSend")
        return
    }
    val identity = selectedComposeIdentity()
    val accountId = identity?.accountId ?: defaultSendAccountId()
    if (accountId.isBlank()) {
        status = trs("mobile.status.selectAccountBeforeSending")
        return
    }
    val draft = currentComposeDraft()
    if (!draft.canSend) {
        status =
            trs(
                when {
                    draft.to.isBlank() -> "composer.status.addRecipientBeforeSending"
                    draft.subject.isBlank() -> "composer.status.addSubject"
                    else -> "composer.status.addBody"
                },
            )
        return
    }
    val incomplete = incompleteRecipients(draft.to, draft.cc, draft.bcc, draft.replyTo)
    if (incomplete.isNotEmpty() && !addressesConfirmed) {
        val generation = composeSessionGeneration
        scope.launch {
            if (confirmIncompleteRecipients(incomplete) && generation == composeSessionGeneration) sendMail(sendAt, addressesConfirmed = true)
        }
        return
    }
    val unsent = composeUnsent()
    val inReplyTo = composeInReplyTo
    val references = composeReferences
    val forwards = composeForwards
    val encrypt = composeEncrypt
    // Encrypted mail is always signed; the switch speaks to the rest.
    val sign = composeSign.takeUnless { encrypt == true }
    composeSendInFlight = true
    pendingComposeSend = null
    pendingCertificateRetry = null
    unsent?.let { unsentMail.busy += it.key }
    val generation = composeSessionGeneration
    val initialDraftOwners = composeDraftOwnerSnapshot()
    status = trs("composer.status.sending")
    scope.launch {
        composeSaveMutex.withLock {
            // As sent: the last save may be older, and the app may be closed
            // before the server answers.
            unsent?.let {
                // A save that was under way let go of it.
                unsentMail.busy += it.key
                keepUnsent(it)
            }
            val draftOwners =
                if (composeSessionGeneration == generation) {
                    composeDraftOwnerSnapshot()
                } else {
                    initialDraftOwners
                }
            val params =
                runCatching {
                    withContext(ioDispatcher) {
                        val client = MobileMailCommandClient(core)
                        draft.toSendMailParams(accountId = accountId, from = identity?.email.orEmpty()).copy(
                            inReplyTo = inReplyTo,
                            references = references,
                            forwards = forwards,
                            encrypt = encrypt,
                            sign = sign,
                            messageId = allocateCoreMessageId(client = client, accountId = accountId, draft = false),
                        )
                    }
                }.getOrElse {
                    unsent?.let { mail -> unsentMail.busy -= mail.key }
                    failComposeSend(error = it)
                    return@withLock
                }
            // Remembered so a send refused by a certificate we cannot validate
            // can be sent again as the same message — including its Message-ID —
            // once the user trusts the server.
            val pending = PendingComposeSend(accountId, params, generation, draftOwners, sendAt, unsent?.key.orEmpty())
            pendingComposeSend = pending
            dispatchComposeSend(pending)
            unsentMail.busy -= pending.unsentKey
        }
    }
}

/**
 * Send a prepared message and reconcile the composer around the result. Split
 * out so a retry sends exactly the message that failed rather than whatever the
 * composer holds by the time the user gets back to it.
 */
private suspend fun MeronMobileState.dispatchComposeSend(
    pending: PendingComposeSend,
) {
    if (!runCatching {
            val encrypt = pending.params.encrypt ?: repliesToEncryptedMail(pending.accountId, pending.params.inReplyTo)
            !encrypt || confirmChangedRecipientKeys(pending.accountId, pending.params.to, pending.params.cc, pending.params.bcc)
        }.getOrElse {
            failComposeSend(pending, it)
            return
        }
    ) {
        composeSendInFlight = false
        pendingComposeSend = null
        return
    }
    val sourceDraft = pending.draftOwners.firstOrNull { it.accountId == pending.accountId && pending.sendAt != null }
    runCatching {
        withContext(ioDispatcher) {
            val client = MobileMailCommandClient(core)
            if (pending.sendAt != null) {
                client.schedule(pending.params, pending.sendAt, sourceDraft?.draftId.orEmpty())
            } else {
                withManagedGoogleAuth(client, pending.accountId) { client.send(pending.params) }
            }
        }
    }.onSuccess { response ->
        finishComposeSend(pending, sourceDraft)
        if (pending.sendAt == null) warnUndelivered(response)
    }.onFailure {
        failComposeSend(pending, it)
    }
}

/** Re-send the message a certificate rejection stopped, after it was trusted. */
internal fun MeronMobileState.retryComposeSend() {
    retryComposeSend(pendingComposeSend ?: return)
}

internal fun MeronMobileState.retryComposeSend(pending: PendingComposeSend) {
    if (composeSendInFlight) return
    pendingComposeSend = pending
    unsentMail.busy += pending.unsentKey
    composeSendInFlight = true
    status = trs("composer.status.sending")
    scope.launch {
        composeSaveMutex.withLock {
            unsentMail.busy += pending.unsentKey
            dispatchComposeSend(pending)
            unsentMail.busy -= pending.unsentKey
        }
    }
}

private suspend fun MeronMobileState.finishComposeSend(
    pending: PendingComposeSend,
    sourceDraft: ComposeDraftOwner?,
) {
    val discardOutcome = discardComposeDraftOwners(pending.draftOwners.filterNot { it == sourceDraft })
    sourceDraft?.let {
        composeDraftCleanupOwners = composeDraftCleanupOwners - it
        removeDiscardedDraftFromOpenThread(it.draftId, it.threadId)
    }
    // The message went out, so a draft that survived its discard is stale. Left
    // to the next save's cleanup it lingered for as long as no other draft was
    // saved — and, in a thread, could hydrate the reply bar with the sent text.
    composeDraftCleanupOwners = composeDraftCleanupOwners - discardOutcome.failedOwners.toSet()
    discardOutcome.failedOwners.forEach { retrySentDraftDiscard(it) }
    dropUnsent(pending.unsentKey)
    if (pendingComposeSend == pending) pendingComposeSend = null
    if (pendingCertificateRetry == PendingCertificateRetry.Compose(pending)) pendingCertificateRetry = null
    composeSendInFlight = false
    if (pending.sendAt == null) pending.params.forwards?.let { showForwarded(it) }
    if (composeSessionGeneration == pending.composeSessionGeneration) {
        clearComposeDraftState()
        // A retry can land after the user has left the composer to read the banner;
        // only the captured composer still on screen gets closed.
        if (screen == Screen.Compose) closeCompose()
    }
    errorBanner = null
    status = if (pending.sendAt == null) trs("mobile.status.messageSent") else trs("scheduled.saved")
    syncCoreThreads(syncFirst = pending.sendAt == null)
}

private fun MeronMobileState.failComposeSend(
    pending: PendingComposeSend? = pendingComposeSend,
    error: Throwable,
) {
    composeSendInFlight = false
    val message = error.message ?: trs("compose.toast.sendFailed")
    errorBanner = message
    status = trsError("compose.toast.sendFailed", error)
    // Trusting the certificate has to resume the send, not fall back to a
    // sync: the message is still unsent and the composer may be closed by then.
    if (pending != null && untrustedCertificateProtocol(message) != null) {
        pendingCertificateRetry = PendingCertificateRetry.Compose(pending)
    } else if (pending != null && pendingCertificateRetry == PendingCertificateRetry.Compose(pending)) {
        pendingCertificateRetry = null
    }
}

private fun MeronMobileState.composeDraftOwnerSnapshot(): List<ComposeDraftOwner> =
    buildList {
        if (composeDraftSaved && composeDraftAccountId.isNotBlank() && composeDraftId.isNotBlank()) {
            add(ComposeDraftOwner(composeDraftAccountId, composeDraftId, composeDraftThreadId()))
        }
        addAll(composeDraftCleanupOwners)
    }.distinctBy { it.accountId to it.draftId }

/** The thread a compose draft belongs to, blank unless composing from a thread. */
private fun MeronMobileState.composeDraftThreadId(): String = selectedCoreThread?.takeIf { composeReturnScreen == Screen.Thread }?.id.orEmpty()

private data class ComposeDraftDiscardOutcome(
    val clearedThreadIds: Set<String> = emptySet(),
    val failedOwners: List<ComposeDraftOwner> = emptyList(),
)

private suspend fun MeronMobileState.discardComposeDraftOwners(owners: List<ComposeDraftOwner>): ComposeDraftDiscardOutcome {
    val clearedThreadIds = mutableSetOf<String>()
    val failedOwners = mutableListOf<ComposeDraftOwner>()
    owners.forEach { owner ->
        val discarded =
            runCatching {
                withContext(ioDispatcher) {
                    MobileMailCommandClient(core).discardDraft(
                        DiscardDraftParams(accountId = owner.accountId, draftId = owner.draftId),
                    )
                }
            }.isSuccess
        if (discarded) {
            composeDraftCleanupOwners = composeDraftCleanupOwners - owner
            // A discard can also happen on a later retry from saveComposeDraft, so
            // the local copy of the draft is dropped here rather than at the send.
            removeDiscardedDraftFromOpenThread(owner.draftId, owner.threadId)?.let { clearedThreadIds.add(it) }
        } else {
            failedOwners.add(owner)
        }
    }
    return ComposeDraftDiscardOutcome(clearedThreadIds, failedOwners)
}

/**
 * Delete the server-side draft of a composer the user has emptied out, mirroring
 * the reply bar's [discardQuickReplyDraftIfEmpty]. Reports whether anything was
 * deleted.
 */
private suspend fun MeronMobileState.discardEmptiedComposeDraft(generation: Int): Boolean {
    val openDraft =
        ComposeDraftOwner(composeDraftAccountId, composeDraftId, composeDraftThreadId())
            .takeIf { composeDraftSaved && it.accountId.isNotBlank() && it.draftId.isNotBlank() }
    // The composer's own draft is deliberately not queued in
    // composeDraftCleanupOwners: it keeps its id, so a failed discard followed by
    // the user typing again would save under that id and then have the cleanup
    // delete the replacement. A retry comes from the next blank save instead.
    val owners = (listOfNotNull(openDraft) + composeDraftCleanupOwners).distinctBy { it.accountId to it.draftId }
    if (owners.isEmpty()) return false
    val outcome = discardComposeDraftOwners(owners)
    if (outcome.failedOwners.isNotEmpty()) return false
    // A newer composer may have opened while the discard was in flight; its draft
    // id and account are not this session's to clear.
    if (generation != composeSessionGeneration) return false
    composeDraftId = ""
    composeDraftSaved = false
    composeDraftAccountId = ""
    syncCoreThreads(syncFirst = false)
    return true
}

internal fun MeronMobileState.saveComposeDraft() {
    val generation = composeSessionGeneration
    scope.launch(start = CoroutineStart.UNDISPATCHED) {
        saveComposeDraft(showStatus = true, generation = generation)
    }
}

internal fun MeronMobileState.autoSaveComposeDraft() {
    if (composeIncompleteMail != null && composeUnsent() == composeIncompleteMail) return
    val generation = composeSessionGeneration
    scope.launch(start = CoroutineStart.UNDISPATCHED) {
        saveComposeDraft(showStatus = false, generation = generation)
    }
}

private suspend fun MeronMobileState.saveComposeDraft(
    showStatus: Boolean,
    generation: Int,
    keepObsoleteDraft: Boolean = false,
): Boolean {
    return composeSaveMutex.withLock {
        if (generation != composeSessionGeneration) return@withLock false
        // A send is about to discard the draft; saving now could resurrect it.
        if (composeSendInFlight) return@withLock false
        if (composeSignaturePending || !appSignatureLoaded) {
            if (showStatus) status = trs("mobile.status.waitingForSignatureSave")
            return@withLock false
        }
        val identityGeneration = composeIdentityGeneration
        val identity = selectedComposeIdentity()
        val accountId = identity?.accountId ?: defaultSendAccountId()
        if (accountId.isBlank()) {
            if (showStatus) status = trs("mobile.status.selectAccountBeforeSaving")
            return@withLock false
        }
        val draft = currentComposeDraft()
        if (composeIsBlank()) {
            // Everything the user wrote is gone. A copy already on the server has
            // to go with it, or closing and reopening would bring back the text
            // they deliberately erased.
            dropUnsent(composeUnsentKey)
            val discarded = discardEmptiedComposeDraft(generation)
            // Same reason the save path rechecks below: a status line belongs to
            // whichever composer is open now.
            if (generation != composeSessionGeneration) return@withLock false
            if (showStatus) status = trs(if (discarded) "mail.toast.draftDiscarded" else "mobile.status.nothingToSave")
            return@withLock false
        }
        if (composeLostAccountId.isNotBlank()) {
            composeUnsent()?.let { keepUnsent(it) }
            status = trs("mobile.status.unsentAccountGone")
            return@withLock false
        }
        val draftId = composeDraftId.ifBlank { newDraftMessageId(accountId) }
        val cleanupOwners = composeDraftCleanupOwners
        val draftThreadId = composeDraftThreadId().ifBlank { null }
        val inReplyTo = composeInReplyTo
        val references = composeReferences
        val forwards = composeForwards
        val encrypt = composeEncrypt
        val sign = composeSign
        val unsent = composeUnsent()
        if (showStatus) status = trs("composer.status.savingDraft")
        // On the device first: the server may not be reachable, and the app may
        // be closed before it is. All the composer holds is read above, as
        // another may be open by the time this is written.
        val kept =
            unsent?.let {
                unsentMail.busy += it.key
                keepUnsent(it)
            } ?: false
        var resolvedDraftId = draftId
        var allocatedRemoteDraft = false
        val result =
            runCatching {
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    resolvedDraftId =
                        if (draftId.startsWith("local-draft-")) {
                            allocateCoreMessageId(client, accountId, draft = true).also { allocatedRemoteDraft = true }
                        } else {
                            draftId
                        }
                    val params =
                        draft
                            .toSaveDraftParams(
                                accountId = accountId,
                                draftId = resolvedDraftId,
                                from = identity?.email.orEmpty(),
                            ).copy(
                                inReplyTo = inReplyTo,
                                references = references,
                                forwards = forwards,
                                encrypt = encrypt,
                                sign = sign,
                            )
                    withManagedGoogleAuth(client, accountId) { client.saveDraft(params) }
                    resolvedDraftId
                }
            }
        unsent?.let {
            unsentMail.busy -= it.key
            if (result.isSuccess) dropUnsent(it.key, it)
        }
        val sessionObsolete = generation != composeSessionGeneration
        val identityObsolete = identityGeneration != composeIdentityGeneration
        val obsolete = sessionObsolete || identityObsolete || composeSendInFlight
        if (obsolete) {
            val keepClosingDraft = keepObsoleteDraft && sessionObsolete && result.isSuccess
            if (keepClosingDraft) {
                discardComposeDraftOwners(cleanupOwners)
                draftThreadId?.let { markThreadDraftEverywhere(it) }
                syncCoreThreads(syncFirst = false)
                return@withLock true
            }
            if (allocatedRemoteDraft && resolvedDraftId.isNotBlank()) {
                discardObsoleteComposeDraft(accountId, resolvedDraftId)
            }
            return@withLock false
        }
        result.fold(
            onSuccess = { savedDraftId ->
                composeDraftId = savedDraftId
                composeDraftSaved = true
                composeSavedMail = unsent?.copy(draftId = savedDraftId)
                composeDraftAccountId = accountId
                discardComposeDraftOwners(cleanupOwners)
                selectedCoreThread?.let { markThreadDraftEverywhere(it.id) }
                if (showStatus) status = trs("mobile.status.draftSaved")
                syncCoreThreads(syncFirst = false)
                runCatching { reloadCurrentThreadMessages() }
                true
            },
            onFailure = {
                status =
                    if (kept && isUnreachable(it.message)) {
                        trs("mobile.status.draftKeptOnDevice")
                    } else if (showStatus) {
                        trsError("mobile.status.draftSaveFailed", it)
                    } else {
                        trsError("composer.status.draftAutosaveFailed", it)
                    }
                false
            },
        )
    }
}

private suspend fun MeronMobileState.discardObsoleteComposeDraft(
    accountId: String,
    draftId: String,
) {
    runCatching {
        withContext(ioDispatcher) {
            MobileMailCommandClient(core).discardDraft(DiscardDraftParams(accountId = accountId, draftId = draftId))
        }
    }
}

/** Whether the open conversation's reply target has other recipients, so
 * reply-all would reach someone the reply bar does not. */
internal fun MeronMobileState.canReplyAllToThread(
    thread: ThreadSummary? = selectedCoreThread,
    messages: List<MessageBody> = this.messages,
): Boolean {
    if (thread == null || threadIdIsRss(thread.id)) return false
    val parent = quickReplyAnswered(thread, messages) ?: return false
    return replyAllAddsRecipients(parent)
}

/** The same question for one message, for its own menu. */
internal fun MeronMobileState.canReplyAllToMessage(message: MessageBody): Boolean = replyAllAddsRecipients(message)

internal fun MeronMobileState.replyAllToMessage(message: MessageBody) = replyToMessage(message, replyAll = true)

/** Reply (or reply-all) to one message, rather than to the conversation's reply
 * target: the message menu and the reader act on the message they belong to.
 * Opens the full composer — for reply-all the recipients are the point of the
 * action, and only the composer shows them. The reply bar and any draft it
 * holds are left untouched. */
internal fun MeronMobileState.replyToMessage(
    message: MessageBody,
    replyAll: Boolean,
    // A passage of the message, already quoted ("Quote in reply"), to write under.
    quotedSelection: String = "",
) {
    val thread = selectedCoreThread
    val accountId = thread?.accountId?.ifBlank { defaultSendAccountId() }.orEmpty()
    if (accountId.isBlank() || thread == null) {
        status = trs("mobile.status.openThreadBeforeReplying")
        return
    }
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssNoReplies")
        return
    }
    val account = coreAccounts.firstOrNull { it.id == accountId }
    // The bar's From override belongs to the bar's own reply; this one sends
    // from whichever identity this message was addressed to.
    val replyFrom = account?.let { detectReplyFromIdentity(message, it) }.orEmpty()
    val params =
        message.toReplyMailParams(
            accountId = accountId,
            body = "",
            from = replyFrom,
            replyAll = replyAll,
        )
    val generation = ++composeSessionGeneration
    val open: MeronMobileState.(ReplyQuote?) -> Unit = open@{ quote ->
        if (generation != composeSessionGeneration) return@open
        // A reply of its own, not a continuation of whatever the composer last
        // held: threading headers and leftover forward state go first.
        clearComposeDraftState()
        to = params.to
        cc = params.cc
        bcc = params.bcc
        subject = params.subject
        body = seedBodyWithSignature(if (quotedSelection.isEmpty()) params.body else "$quotedSelection\n\n", accountId)
        composeFoldedQuote = quote
        composeFromAccountId = accountId
        composeFromEmail = replyFrom
        composeInReplyTo = params.inReplyTo
        composeEncrypt = if (message.crypto?.encrypted == true) true else null
        composeReplyEncrypted = message.crypto?.encrypted == true
        // Decrypted text in the body itself: this reply can only go encrypted.
        composeCryptoLocked = message.crypto?.encrypted == true && quotedSelection.isNotEmpty()
        composeReferences = params.references
        composeReturnScreen = Screen.Thread
        addComposeDefaults()
        rememberComposeSeed()
        screen = Screen.Compose
        status = ""
    }
    if (appSignatureLoaded && !quoteReplies) {
        open(null)
    } else {
        scope.launch {
            awaitAppSignatureLoaded()
            open(replyQuoteFor(message, accountId))
        }
    }
}

/**
 * The original quoted under a reply (see `settings.composer.quoteReplies`): the
 * plain text the composer edits, the HTML alternative with the inline images it
 * references (both empty for a text-only original), and the attribution line
 * that marks where the quote starts.
 */
internal data class ReplyQuote(
    val text: String,
    val html: String,
    val marker: String,
    val inlineAttachments: List<DraftAttachment>,
)

/** Whether [body] already ends in this quote, untouched, as a saved quoted
 *  reply does until its quote is edited. */
internal fun ReplyQuote.endsBody(body: String): Boolean = body.trim().endsWith(text.trim())

/** Whether [body] already quotes the message, edited or not: its attribution
 *  line is still there. Such a body is the user's as it stands. */
internal fun ReplyQuote.inBody(body: String): Boolean = body.contains(marker)

/** The quote for a reply to [message], or null when the user does not quote
 *  replies or the message has no body to quote. Reads the original's inline
 *  images, so it is a round trip for an HTML mail that has any. */
internal suspend fun MeronMobileState.replyQuoteFor(
    message: MessageBody,
    accountId: String,
): ReplyQuote? = if (quoteReplies) buildReplyQuote(message, accountId) else null

/** [replyQuoteFor] whatever the setting says: a saved reply that already holds
 *  its quote is rebuilt from it. */
internal suspend fun MeronMobileState.buildReplyQuote(
    message: MessageBody,
    accountId: String,
): ReplyQuote? {
    if (!hasReplyQuote(message) || !message.mayQuoteOriginal()) return null
    val dateLabel = formatMessageFullTimestamp(message.dateEpochSeconds)
    val images =
        if (message.bodyHtml.isBlank()) {
            emptyList()
        } else {
            runCatching {
                withContext(ioDispatcher) { readQuoteInlineImages(MobileMailCommandClient(core), accountId, message) }
            }.getOrDefault(emptyList())
        }
    return ReplyQuote(
        text = replyQuotedPlainBody(message, dateLabel),
        html = replyQuotedHtmlBody(message, dateLabel, images.map { it.first }),
        marker = replyQuoteAttribution(message, dateLabel),
        inlineAttachments = images.map { (image, data) -> inlineImageToDraftAttachment(image, data) },
    )
}

/** Unfold the folded quote into the end of the body, where the user can trim it
 *  like any other text; from then on it is part of the body. */
internal fun MeronMobileState.expandComposeQuote() {
    val quote = composeFoldedQuote ?: return
    if (composeEncrypt == true) composeCryptoLocked = true
    body = body.trimEnd('\n') + quote.text
    applyReplyQuote(quote)
    composeFoldedQuote = null
}

/** Drop the folded quote: the reply goes out without it. */
internal fun MeronMobileState.removeComposeQuote() {
    composeFoldedQuote = null
}

/** Carry a reply's quote, already in the body, into the composer: the HTML that
 *  stands for it at send time while the plain quote stays untouched. */
internal fun MeronMobileState.applyReplyQuote(quote: ReplyQuote?) {
    composeForwardHtml = quote?.html.orEmpty()
    composeForwardInlineAttachments = quote?.inlineAttachments.orEmpty()
    composeQuoteMarker = quote?.marker ?: FORWARD_QUOTE_MARKER
    composeReplyQuote = quote?.text?.trim().orEmpty()
}

// The inline images a quoted original's HTML shows, with their bytes. Images
// whose bytes can't be read are left out of the quote's cid: rewrite rather than
// being referenced with no part behind them.
internal suspend fun MeronMobileState.readQuoteInlineImages(
    client: MobileMailCommandClient,
    accountId: String,
    message: MessageBody,
): List<Pair<ForwardInlineImage, String>> =
    forwardInlineImages(message).mapNotNull { image ->
        runCatching {
            readAttachmentData(client, accountId, image.attachment.key)
        }.getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?.let { image to it }
    }

internal fun MeronMobileState.discardComposeDraft() {
    ++composeSessionGeneration
    val identity = selectedComposeIdentity()
    val accountId = composeDraftAccountId.ifBlank { identity?.accountId ?: defaultSendAccountId() }
    val draftId = composeDraftId.takeIf { composeDraftSaved }
    val unsentKey = composeUnsentKey
    scope.launch { dropUnsent(unsentKey) }
    val draftOwners =
        buildList {
            if (!draftId.isNullOrBlank() && accountId.isNotBlank()) add(ComposeDraftOwner(accountId, draftId, composeDraftThreadId()))
            addAll(composeDraftCleanupOwners)
        }.distinctBy { it.accountId to it.draftId }
    composeDraftCleanupOwners = draftOwners
    val returnScreen = composeReturnScreen
    val thread = selectedCoreThread
    val draftThread = thread?.takeIf { folderIsDrafts(it.folder) }
    if (!draftId.isNullOrBlank() && accountId.isBlank()) {
        status = trs("mobile.status.selectAccountBeforeDiscarding")
        return
    }
    val previousMessages = messages
    val previousThread = selectedCoreThread
    val previousThreads = coreThreads
    val previousKanbanColumns = kanbanColumns
    val optimisticallyClearedThreadId = removeDiscardedDraftFromOpenThread(draftId, composeDraftThreadId())
    if (draftThread != null) {
        removeThreadEverywhere(draftThread.id)
        locallyDiscardedThreadIds = locallyDiscardedThreadIds + draftThread.id
    }
    clearComposeDraftState()
    screen = returnScreen
    status = trs("mobile.status.discardingDraft")
    scope.launch(start = CoroutineStart.UNDISPATCHED) {
        composeSaveMutex.withLock {
            val outcome = discardComposeDraftOwners(draftOwners)
            if (outcome.failedOwners.isEmpty()) {
                status = trs("mail.toast.draftDiscarded")
                syncCoreThreads(syncFirst = true)
                if (thread != null) {
                    refreshKanbanColumnsForMailEvent(accountId, thread.folder, refresh = true)
                }
                if (draftThread == null) {
                    runCatching { reloadCurrentThreadMessages() }
                }
            } else {
                val openDraftFailed = draftOwners.firstOrNull { it.draftId == draftId } in outcome.failedOwners
                // Roll back only the drafts that survived: one owner failing must not
                // bring back a draft another owner really did delete. The open
                // draft's own thread is restored only when its draft is the one that
                // stayed behind.
                if (openDraftFailed) {
                    restoreUndiscardedDraftMessages(previousMessages, outcome.failedOwners)
                    selectedCoreThread = previousThread
                    coreThreads = previousThreads
                    kanbanColumns = previousKanbanColumns
                    if (draftThread != null) {
                        locallyDiscardedThreadIds = locallyDiscardedThreadIds - draftThread.id
                    }
                }
                // The snapshots above predate the per-owner clearing, and whole-map
                // restores would also drop a marker set meanwhile by an autosave for
                // another thread, so the flags are re-applied one thread at a time.
                outcome.clearedThreadIds.forEach { clearThreadDraftEverywhere(it) }
                outcome.failedOwners.forEach { markThreadDraftEverywhere(it.threadId) }
                if (openDraftFailed) {
                    optimisticallyClearedThreadId?.let { markThreadDraftEverywhere(it) }
                }
                status = trs("mobile.status.draftDiscardFailed")
            }
        }
    }
}

/**
 * Drop a discarded draft from the open thread, returning the id of the thread
 * whose draft marker was cleared, or null when nothing was cleared.
 * [draftThreadId] is the thread the caller knows the draft belongs to.
 */
internal fun MeronMobileState.removeDiscardedDraftFromOpenThread(
    draftId: String?,
    draftThreadId: String = "",
): String? {
    val normalizedDraftId = draftId?.normalizedComposeDraftId().orEmpty()
    if (normalizedDraftId.isBlank()) return null
    val remaining =
        messages.filterNot { message ->
            message.id == "local-draft-$normalizedDraftId" ||
                message.messageId.normalizedComposeDraftId() == normalizedDraftId
        }
    val foundInOpenThread = remaining.size != messages.size
    // Finding the draft in the open thread proves it lived there; otherwise only
    // the caller knows. Absence proves nothing on its own: a quick reply saves a
    // draft without adding a message locally, the list is empty while a thread
    // loads, and a cleanup owner can belong to a thread that is no longer open.
    val threadId = if (foundInOpenThread) selectedCoreThread?.id.orEmpty() else draftThreadId
    if (threadId.isBlank()) return null
    if (foundInOpenThread) messages = remaining
    // Another draft still sitting in the thread keeps the marker on.
    if (threadId == selectedCoreThread?.id && remaining.any { folderIsDrafts(it.folderId) }) {
        selectedCoreThread = selectedCoreThread?.copy(hasDraft = true)
        return null
    }
    clearThreadDraftEverywhere(threadId)
    return threadId
}

/**
 * Puts back the messages of drafts a failed discard left behind, at roughly
 * their old place, keeping whatever arrived while the discard was in flight.
 */
private fun MeronMobileState.restoreUndiscardedDraftMessages(
    previousMessages: List<MessageBody>,
    owners: List<ComposeDraftOwner>,
) {
    val draftIds = owners.map { it.draftId.normalizedComposeDraftId() }.toSet()
    val presentIds = messages.map { it.id }.toSet()
    val restored = messages.toMutableList()
    previousMessages.forEachIndexed { index, message ->
        if (message.id in presentIds) return@forEachIndexed
        val belongsToOwner =
            draftIds.any { draftId ->
                message.id == "local-draft-$draftId" || message.messageId.normalizedComposeDraftId() == draftId
            }
        if (belongsToOwner) restored.add(index.coerceAtMost(restored.size), message)
    }
    messages = restored
}

internal fun String.normalizedComposeDraftId(): String = trim().trim('<', '>').lowercase()

internal suspend fun allocateCoreMessageId(
    client: MobileMailCommandClient,
    accountId: String,
    draft: Boolean,
): String {
    val id = parseAllocatedMessageId(client.allocateIdentity(AllocateIdentityParams(accountId, draft)))
    require(id.isNotBlank()) { "Core did not allocate a message identity" }
    return id
}

private suspend fun MeronMobileState.readAttachmentData(
    client: MobileMailCommandClient,
    accountId: String,
    key: String,
): String {
    val response =
        withManagedGoogleAuth(client, accountId) {
            client.readAttachment(AttachmentReadParams(key))
        }
    return parseAttachmentDataResponse(response)
}

/** What a forward of this message says it forwards; null for one without a
 *  Message-ID, which nothing could be marked by. */
private fun MessageBody.asForwarded(): DraftForwards? {
    val original = messageId.trim().trim('<', '>')
    if (original.isBlank()) return null
    // A message's id starts with its account's.
    return DraftForwards(messageId = original, account = id.substringBefore('#'))
}

/** Mark the message a forward just sent carried, in the open conversation and
 *  the ones read ahead beside it, as the core has: only the copies in the
 *  account it was forwarded from. */
private fun MeronMobileState.showForwarded(forwards: DraftForwards) {
    val mark = { message: MessageBody ->
        val original = message.asForwarded()
        // The core matches Message-IDs whatever their case.
        val isIt = original?.account == forwards.account && original.messageId.equals(forwards.messageId, ignoreCase = true)
        if (isIt && !message.forwarded) message.copy(forwarded = true) else message
    }
    messages = messages.map(mark)
    threadPreviews =
        threadPreviews.mapValues { (_, preview) ->
            preview.copy(page = preview.page.copy(messages = preview.page.messages.map(mark)))
        }
}

internal fun MeronMobileState.openMessageCompose(
    message: MessageBody,
    forward: Boolean,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // Both forwarding and editing as new re-publish the original body and
    // attachments. Apply the reply-quote authentication policy before copying
    // any decrypted data or changing the active composer.
    if (!message.mayQuoteOriginal()) return
    val generation = ++composeSessionGeneration
    scope.launch {
        awaitAppSignatureLoaded()
        if (generation != composeSessionGeneration) return@launch
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                val accountId = selectedCoreThread?.accountId.orEmpty()
                val copiedAttachments =
                    forwardableAttachments(message).mapNotNull { attachment ->
                        readAttachmentData(client, accountId, attachment.key).takeIf { it.isNotBlank() }?.let {
                            attachmentToDraftAttachment(attachment, it)
                        }
                    }
                // Only a forward quotes the original's HTML, so only a forward
                // needs its inline images re-attached.
                val inlineImages = if (forward) readQuoteInlineImages(client, accountId, message) else emptyList()
                val draft =
                    if (forward) {
                        messageForwardDraft(
                            message = message,
                            attachments = copiedAttachments,
                            dateLabel = formatMessageFullTimestamp(message.dateEpochSeconds),
                            inlineImages = inlineImages.map { it.first },
                        )
                    } else {
                        messageEditAsNewDraft(message, copiedAttachments)
                    }
                draft to inlineImages.map { (image, data) -> inlineImageToDraftAttachment(image, data) }
            }
        }.onSuccess { (draft, inlineAttachments) ->
            if (generation != composeSessionGeneration) return@onSuccess
            // A forward and a copy are both new conversations: everything the
            // previous draft left behind goes, threading headers included, or
            // they would thread themselves under the last reply's parent.
            clearComposeDraftState()
            composeCryptoLocked = message.crypto?.encrypted == true
            composeEncrypt = if (composeCryptoLocked) true else null
            to = draft.to
            cc = draft.cc
            bcc = draft.bcc
            subject = draft.subject
            // A forward's body is the quote, so the signature goes above it. A
            // copied message ("edit as new") already carries the signature it
            // was written with, and must not collect a second one.
            body =
                if (forward) {
                    seedBodyWithSignature(
                        draft.body,
                        selectedCoreThread?.accountId.orEmpty().ifBlank { defaultSendAccountId() },
                        SignaturePlacement.AboveQuote,
                    )
                } else {
                    composeSignature = null
                    draft.body
                }
            attachments = draft.attachments
            composeForwardHtml = draft.html
            if (forward) composeForwards = message.asForwarded()
            composeForwardInlineAttachments = inlineAttachments
            composeFromAccountId = selectedCoreThread?.accountId ?: selectedCoreAccountId.takeUnless(::isMergedAccount).orEmpty()
            // A copy goes out as the identity that sent the original; a forward
            // (or a copy of someone else's mail) starts from the default.
            val sender = coreAccounts.firstOrNull { it.id == composeFromAccountId }
            composeFromEmail =
                if (forward || sender == null) defaultSenderFrom(sender) else detectSenderFromIdentity(message, sender)
            composeDraftId = ""
            composeDraftSaved = false
            composeDraftAccountId = ""
            composeReturnScreen = Screen.Thread
            addComposeDefaults()
            rememberComposeSeed()
            screen = Screen.Compose
            status = trs(if (forward) "mobile.status.forwardDraftReady" else "mobile.status.copiedIntoCompose")
        }.onFailure {
            if (generation != composeSessionGeneration) return@onFailure
            status = trsError(if (forward) "mobile.status.forwardFailed" else "mobile.status.editAsNewFailed", it)
        }
    }
}

/**
 * Open a compose screen addressed to one person (the "message this participant"
 * action in a thread), signature included like any other new message.
 */
internal fun MeronMobileState.openComposeTo(
    email: String,
    accountId: String,
    returnScreen: Screen = Screen.Thread,
) {
    openSignatureCompose {
        clearComposeDraftState()
        composeFromAccountId = accountId
        composeFromEmail = defaultSenderFrom(coreAccounts.firstOrNull { it.id == accountId })
        to = email
        body = seedBodyWithSignature("", accountId.ifBlank { defaultSendAccountId() })
        composeReturnScreen = returnScreen
        addComposeDefaults()
        rememberComposeSeed()
        screen = Screen.Compose
    }
}

/**
 * Open a compose screen from a `mailto:` link. The link's own body counts as
 * text the user asked for, so the signature goes below it.
 */
internal fun MeronMobileState.openMailtoCompose(draft: ComposeDraft) {
    openMailtoCompose(draft, onOpened = {})
}

internal fun MeronMobileState.openMailtoCompose(
    draft: ComposeDraft,
    onOpened: () -> Unit,
) {
    openSignatureCompose {
        clearComposeDraftState()
        to = draft.to
        cc = draft.cc
        bcc = draft.bcc
        subject = draft.subject
        attachments = draft.attachments
        body = seedBodyWithSignature(draft.body, defaultSendAccountId())
        composeReturnScreen = if (screen == Screen.Kanban) screen else Screen.Mail
        addComposeDefaults()
        rememberComposeSeed()
        screen = Screen.Compose
        onOpened()
    }
}

internal fun MeronMobileState.openCompose() {
    // Everything the previous draft left behind goes, the sender and threading
    // headers included: a fresh message that kept `composeInReplyTo` would
    // thread itself into the conversation the last reply belonged to, and one
    // that kept `composeFromAccountId` would send from an account other than
    // the one whose signature it is about to be seeded with.
    openSignatureCompose {
        clearComposeDraftState()
        body = seedBodyWithSignature("", defaultSendAccountId())
        composeReturnScreen = if (screen == Screen.Kanban) screen else Screen.Mail
        addComposeDefaults()
        rememberComposeSeed()
        screen = Screen.Compose
        restoreUnsentCompose()
    }
}

private fun MeronMobileState.openSignatureCompose(open: MeronMobileState.() -> Unit) {
    val generation = ++composeSessionGeneration
    if (appSignatureLoaded) {
        if (generation == composeSessionGeneration) open()
        return
    }
    scope.launch {
        awaitAppSignatureLoaded()
        if (generation == composeSessionGeneration) open()
    }
}

internal fun MeronMobileState.closeCompose() {
    // A voice note under way is kept with the draft.
    voiceNotes?.finish()
    val generation = composeSessionGeneration
    val returnScreen = composeReturnScreen
    showLocalDraftInOpenThread()
    screen = returnScreen
    // Start immediately so the closing session is snapshotted before another
    // compose can open. A later session suppresses state updates but keeps the
    // remote copy written for the composer that was just closed.
    scope.launch(start = CoroutineStart.UNDISPATCHED) {
        saveComposeDraft(showStatus = false, generation = generation, keepObsoleteDraft = true)
    }
}

private fun MeronMobileState.showLocalDraftInOpenThread() {
    val thread = selectedCoreThread ?: return
    if (composeReturnScreen != Screen.Thread) return
    // As the draft was saved, folded quote and all, and answering the same
    // parent: reopening it folds the quote away again (see openDraftCompose).
    val draft = currentComposeDraft()
    if (composeIsBlank()) return
    val accountId = selectedComposeIdentity()?.accountId ?: thread.accountId.ifBlank { defaultSendAccountId() }
    if (accountId.isBlank()) return
    val draftId = composeDraftId.ifBlank { newDraftMessageId(accountId) }
    composeDraftId = draftId
    val normalizedDraftId = draftId.trim().trim('<', '>').lowercase()
    val localDraft =
        MessageBody(
            id = "local-draft-$normalizedDraftId",
            folderId = "Drafts",
            from = selectedComposeIdentity()?.email.orEmpty(),
            to = draft.to,
            cc = draft.cc,
            bcc = draft.bcc,
            replyTo = draft.replyTo,
            subject = draft.subject,
            body = draft.body,
            dateEpochSeconds = currentTimeMillis() / 1000,
            fromAddr = selectedComposeIdentity()?.email.orEmpty(),
            messageId = draftId,
            inReplyTo = composeInReplyTo,
            references = composeReferences,
            draftForwards = composeForwards,
            outgoing = true,
            hasAttachments = attachments.isNotEmpty(),
        )
    messages =
        (
            messages.filterNot {
                it.id == localDraft.id || it.messageId
                    .trim()
                    .trim('<', '>')
                    .lowercase() == normalizedDraftId
            } + localDraft
        ).sortedBy { it.dateEpochSeconds }
    selectedCoreThread = thread.copy(hasDraft = true)
    markThreadDraftEverywhere(thread.id)
}

internal fun MeronMobileState.markThreadDraftEverywhere(threadId: String) {
    if (threadId.isBlank()) return
    val canonicalId =
        (listOfNotNull(selectedCoreThread).asSequence() + coreThreads.asSequence())
            .firstOrNull { it.id == threadId || it.threadId == threadId }
            ?.backendThreadId()
            ?: threadId
    locallyDraftedThreadIds = locallyDraftedThreadIds + canonicalId
    coreThreads = threadsWithDraftFlag(coreThreads, setOf(canonicalId))
    selectedCoreThread =
        selectedCoreThread?.let { thread ->
            if (thread.id == threadId || thread.threadId == threadId) thread.copy(hasDraft = true) else thread
        }
    kanbanColumns =
        kanbanColumns.mapValues { (_, state) ->
            state.copy(threads = threadsWithDraftFlag(state.threads, setOf(threadId)))
        }
    mailboxCache =
        mailboxCache.mapValues { (_, cached) ->
            cached.copy(threads = threadsWithDraftFlag(cached.threads, setOf(threadId)))
        }
}

internal fun MeronMobileState.clearThreadDraftEverywhere(threadId: String) {
    if (threadId.isBlank()) return
    val matchingIds =
        buildSet {
            add(threadId)
            (
                listOfNotNull(selectedCoreThread).asSequence() +
                    coreThreads.asSequence() +
                    kanbanColumns.values.asSequence().flatMap { it.threads.asSequence() } +
                    mailboxCache.values.asSequence().flatMap { it.threads.asSequence() }
            ).filter { it.id == threadId || it.threadId == threadId }
                .forEach {
                    add(it.id)
                    if (it.threadId.isNotBlank()) add(it.threadId)
                }
        }
    locallyDraftedThreadIds = locallyDraftedThreadIds - matchingIds
    coreThreads = threadsWithoutDraftFlag(coreThreads, threadId)
    selectedCoreThread =
        selectedCoreThread?.let { thread ->
            if (thread.id == threadId || thread.threadId == threadId) thread.copy(hasDraft = false) else thread
        }
    kanbanColumns =
        kanbanColumns.mapValues { (_, state) ->
            state.copy(threads = threadsWithoutDraftFlag(state.threads, threadId))
        }
    mailboxCache =
        mailboxCache.mapValues { (_, cached) ->
            cached.copy(threads = threadsWithoutDraftFlag(cached.threads, threadId))
        }
}

private fun threadsWithoutDraftFlag(
    threads: List<ThreadSummary>,
    threadId: String,
): List<ThreadSummary> =
    threads.map { thread ->
        if (thread.id == threadId || thread.threadId == threadId) thread.copy(hasDraft = false) else thread
    }

internal fun MeronMobileState.withLocalDraftFlags(threads: List<ThreadSummary>): List<ThreadSummary> = threadsWithDraftFlag(threads, locallyDraftedThreadIds)

// A just-discarded draft can briefly reappear in a server refetch: some IMAP
// providers (Gmail included) don't guarantee an expunge on one connection is
// visible to a concurrent read session immediately. Keep hiding a discarded
// thread until a fetch actually confirms it's gone, then stop tracking it.
internal fun MeronMobileState.withoutLocallyDiscardedThreads(threads: List<ThreadSummary>): List<ThreadSummary> {
    if (locallyDiscardedThreadIds.isEmpty()) return threads
    locallyDiscardedThreadIds =
        locallyDiscardedThreadIds.filter { id -> threads.any { it.id == id } }.toSet()
    if (locallyDiscardedThreadIds.isEmpty()) return threads
    return threads.filterNot { it.id in locallyDiscardedThreadIds }
}

internal fun threadsWithDraftFlag(
    threads: List<ThreadSummary>,
    threadId: String,
): List<ThreadSummary> = threadsWithDraftFlag(threads, setOf(threadId))

internal fun threadsWithDraftFlag(
    threads: List<ThreadSummary>,
    threadIds: Set<String>,
): List<ThreadSummary> {
    if (threadIds.isEmpty()) return threads
    var changed = false
    val updated =
        threads.map { thread ->
            if (thread.id !in threadIds && thread.threadId !in threadIds) {
                thread
            } else if (thread.hasDraft) {
                thread
            } else {
                changed = true
                thread.copy(hasDraft = true)
            }
        }
    return if (changed) updated else threads
}

// Let the user fix an account's credentials. OAuth accounts go straight to
// the provider's sign-in for that address — the setup screen would only offer
// the same button with nothing saying which account it is for. Password
// accounts re-open account setup pre-filled, to re-enter the password (the
// IMAP/SMTP host fields keep their last values).
internal fun MeronMobileState.reconnectAccount(account: AccountSummary) {
    val isOAuth = account.authType == "oauth" || account.provider == "gmail" || account.provider == "outlook"
    when {
        accountSummaryIsRss(account) -> {
            passwordServerSettingsOpen = false
        }

        isOAuth -> {
            oauthEmail = account.email
            if (account.provider == "gmail" || account.provider == "outlook") oauthProvider = account.provider
            oauthAuthorizationCode = ""
            addSection = AddAccountSection.Mail
            passwordServerSettingsOpen = false
            errorBanner = null
            if (signInThroughServer(oauthProvider, reconnect = account.id)) return
            // A Gmail account reconnects the way it signed in: a browser
            // sign-in stays out of the device's Google accounts.
            val deviceGmail = oauthProvider == "gmail" && (!mobileHost.supportsGoogleDeviceAuth || mobileHost.isManagedGoogleAccount(account.id))
            if (deviceGmail) connectGoogleDeviceAccount() else launchOAuthFlow()
            return
        }

        else -> {
            resetPasswordAccountForm()
            displayName = account.displayName
            senderName = account.senderName
            email = account.email
            username = account.email
            password = ""
            // The prefilled address is already the account's own; don't let the
            // on-blur lookup re-run and rewrite the form around it.
            lastAutodiscoverEmail = account.email
            if (account.imapHost.isNotBlank()) host = account.imapHost
            hostTouched = host.isNotBlank()
            if (account.imapPort > 0) imapPort = account.imapPort.toString()
            imapPortTouched = account.imapPort > 0
            imapSecurity =
                when {
                    account.starttls -> MailSecurity.STARTTLS
                    account.tls -> MailSecurity.TLS
                    else -> MailSecurity.NONE
                }
            imapSecurityTouched =
                account.imapPort > 0 && imapSecurity != mailSecurityForPort(account.imapPort)
            if (account.smtpHost.isNotBlank()) smtpHost = account.smtpHost
            smtpHostTouched = smtpHost.isNotBlank()
            if (account.smtpPort > 0) smtpPort = account.smtpPort.toString()
            smtpPortTouched = account.smtpPort > 0
            smtpSecurity =
                when {
                    account.smtpStarttls -> MailSecurity.STARTTLS
                    account.smtpTls -> MailSecurity.TLS
                    else -> MailSecurity.NONE
                }
            smtpSecurityTouched =
                account.smtpPort > 0 && smtpSecurity != mailSecurityForPort(account.smtpPort)
            passwordServerSettingsOpen = true
        }
    }
    errorBanner = null
    previousTopScreen = if (screen == Screen.Kanban) screen else Screen.Mail
    showAddAccount(if (accountSummaryIsRss(account)) AddAccountSection.Rss else AddAccountSection.Mail)
}
