package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.Addressing
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.DiscardDraftParams
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.QuickReplySignature
import jp.nonbili.meron.shared.ReplyRecipients
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSendIdentities
import jp.nonbili.meron.shared.buildReplyRecipients
import jp.nonbili.meron.shared.detectReplyFromIdentity
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.folderIsInbox
import jp.nonbili.meron.shared.hasSignatureLine
import jp.nonbili.meron.shared.mayQuoteOriginal
import jp.nonbili.meron.shared.newDraftMessageId
import jp.nonbili.meron.shared.quickReplyDraftSignature
import jp.nonbili.meron.shared.textWithTrailingSignature
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.toReplyMailParams
import jp.nonbili.meron.shared.toSaveDraftParams
import jp.nonbili.meron.shared.untrustedCertificateProtocol
import jp.nonbili.meron.shared.withDefaults
import jp.nonbili.meron.shared.withReplyQuote
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

// The message a quick reply answers: the newest incoming message that isn't a
// draft, preferring one that accepts replies so a no-reply notification or a
// bounce doesn't take it (the core decides which, see `accepts_replies`). Keeps
// mail we sent out of recipient/threading derivation — see [sentByUs] for what
// counts as ours.
internal fun MeronMobileState.quickReplyParent(
    thread: ThreadSummary? = selectedCoreThread,
    messages: List<MessageBody> = this.messages,
): MessageBody? {
    val accountId = thread?.accountId?.ifBlank { defaultSendAccountId() }.orEmpty()
    val account = coreAccounts.firstOrNull { it.id == accountId }
    val ownAddresses = account?.let(::addressesOnlyOf).orEmpty()

    val received = messages.filter { !folderIsDrafts(it.folderId) && !it.sentByUs(ownAddresses) }
    return received.lastOrNull { it.reply?.acceptsReplies != false }
        ?: received.lastOrNull()
        ?: messages.lastOrNull { !folderIsDrafts(it.folderId) }
        ?: messages.lastOrNull()
}

// The account's identities that no other account has: mail from an address
// another account has too (an alias that is also its own account, or any
// address in Local Folders, which take on every account's) is that account's,
// as in the core's reply rule. The account's primary stays its own even when
// another account can send as it.
private fun MeronMobileState.addressesOnlyOf(account: AccountSummary): Set<String> {
    fun addresses(of: AccountSummary) = accountSendIdentities(of).map { it.email.trim().lowercase() }.filter { it.isNotBlank() }
    val primary = account.email.trim().lowercase()
    val others = coreAccounts.filter { it.id != account.id }.flatMap(::addresses).toSet() - primary
    return addresses(account).toSet() - others
}

// Whether a loaded message is one we sent, as opposed to one we received. The
// core settles this from the message's own delivery headers whenever it has the
// body cached. Until then `outgoing` — like the address check kept here for rows
// shaped before that flag existed — falls back to matching From against our
// identities, which also fires for a colleague's mail from a shared alias;
// sitting in the inbox vetoes that match. An optimistic send is ours whatever
// folder it claims.
private fun MessageBody.sentByUs(ownAddresses: Set<String>): Boolean {
    if (sendStatus != SendStatus.None) return true
    if (folderIsInbox(folderId)) return false
    return outgoing || ownAddresses.contains(fromAddr.trim().lowercase())
}

// Continue a thread with the configured identity used by its most recent
// outgoing message. Null means there is no such message; blank means primary.
private fun MeronMobileState.detectRecentThreadFrom(
    account: AccountSummary,
    messages: List<MessageBody>,
): String? {
    val identities = accountSendIdentities(account)
    val byEmail = identities.associateBy { it.email.trim().lowercase() }
    val ownAddresses = addressesOnlyOf(account)
    for (message in messages.asReversed()) {
        if (folderIsDrafts(message.folderId)) continue
        if (!message.sentByUs(ownAddresses)) continue
        val identity = byEmail[message.fromAddr.trim().lowercase()] ?: continue
        return if (identity.email.equals(account.email, ignoreCase = true)) "" else identity.email
    }
    return null
}

// The address the quick reply sends from: the identity picked in the reply bar's
// From row, the identity used by the newest outgoing message, or the alias the
// inbound parent was delivered to. Blank means the account primary, which the
// send and draft paths read as "use the default".
internal fun MeronMobileState.resolveQuickReplyFrom(
    parent: MessageBody,
    account: AccountSummary?,
    pickedFrom: String = quickReplyFrom,
    messages: List<MessageBody> = this.messages,
): String {
    if (account == null) return ""
    if (pickedFrom.isNotBlank()) {
        return if (pickedFrom.equals(account.email, ignoreCase = true)) "" else pickedFrom
    }
    detectRecentThreadFrom(account, messages)?.let { return it }
    return detectReplyFromIdentity(parent, account)
}

// Identities the open thread's quick reply can send as. Empty when there is
// nothing to choose between (no thread, unknown account, or a single address) —
// the reply bar hides its From row rather than stating the obvious.
internal fun MeronMobileState.quickReplyIdentities(thread: ThreadSummary? = selectedCoreThread): List<SendIdentity> {
    if (thread == null) return emptyList()
    val accountId = thread.accountId.ifBlank { defaultSendAccountId() }
    val account = coreAccounts.firstOrNull { it.id == accountId } ?: return emptyList()
    val identities = accountSendIdentities(account)
    return if (identities.size < 2) emptyList() else identities
}

/** Backs the reply bar's recipient row: who the bar would send to as it
 * stands, its account's default Cc and Bcc included. All blank when the open thread cannot be replied to, which hides the
 * row. */
internal fun MeronMobileState.quickReplyRecipients(
    thread: ThreadSummary? = selectedCoreThread,
    messages: List<MessageBody> = this.messages,
): ReplyRecipients {
    val none = ReplyRecipients("", "")
    if (thread == null || threadIdIsRss(thread.id)) return none
    val parent = quickReplyAnswered(thread, messages) ?: return none
    val recipients = buildReplyRecipients(parent)
    val defaults = coreAccounts.firstOrNull { it.id == quickReplyAccountId(thread) }?.composeDefaults
    val (addressed, _) = Addressing(to = recipients.to, cc = recipients.cc).withDefaults(defaults)
    return ReplyRecipients(to = addressed.to, cc = addressed.cc, bcc = addressed.bcc)
}

// The identity the reply bar's From row shows as current — the resolved send-as
// address matched back to the pickable list.
// A conversation shown beside the open one has no pick of its own yet, so it
// shows the identity its reply would start from.
internal fun MeronMobileState.selectedQuickReplyIdentity(
    thread: ThreadSummary? = selectedCoreThread,
    messages: List<MessageBody> = this.messages,
): SendIdentity? {
    val identities = quickReplyIdentities(thread)
    if (identities.isEmpty()) return null
    val account = coreAccounts.firstOrNull { it.id == identities.first().accountId } ?: return null
    val pickedFrom = if (thread?.id == selectedCoreThread?.id) quickReplyFrom else ""
    val parent = quickReplyAnswered(thread, messages)
    val email = (parent?.let { resolveQuickReplyFrom(it, account, pickedFrom, messages) } ?: pickedFrom).ifBlank { account.email }
    return identities.firstOrNull { it.email.equals(email, ignoreCase = true) } ?: identities.first()
}

/**
 * The account the open thread's quick reply sends from. Blank when there is no
 * thread, or none of the accounts can send.
 */
internal fun MeronMobileState.quickReplyAccountId(thread: ThreadSummary? = selectedCoreThread): String {
    if (thread == null) return ""
    if (threadIdIsRss(thread.id)) return ""
    return thread.accountId.ifBlank { defaultSendAccountId() }
}

/**
 * The signature the open thread's quick reply goes out with while it is on.
 * Blank when the replying account sends none.
 */
internal fun MeronMobileState.quickReplySignatureText(): String = quickReplyAccountId().takeIf { it.isNotBlank() }?.let { signatureTextFor(it) }.orEmpty()

/**
 * The quick reply as it is saved and sent: what is in the box, with the
 * signature below it while it is on. A saved draft is thus the mail exactly as
 * it would go out, for the Drafts folder and the full composer alike, and
 * [hydrateQuickReplyFromTailDraft] takes the signature back off when it loads one.
 */
internal fun MeronMobileState.quickReplyOutgoingText(): String = signedQuickReplyText(quickReplyBody, quickReplyQuote, if (quickReplySignature == QuickReplySignature.On) quickReplySignatureText() else "")

/** [text] with the signature below it, above the [quote] it may still end in. */
private fun signedQuickReplyText(
    text: String,
    quote: String,
    signatureText: String,
): String {
    val body = text.trim()
    if (signatureText.isBlank() || quote.isBlank() || !body.endsWith(quote)) return textWithTrailingSignature(body, signatureText)
    return textWithTrailingSignature(body.removeSuffix(quote), signatureText) + "\n\n" + quote
}

/** Start a fresh quick reply: an empty box, with the signature on. */
internal fun MeronMobileState.clearQuickReplyText() {
    quickReplyBody = ""
    quickReplySignature = QuickReplySignature.On
    quickReplyQuote = ""
    quickReplyTarget = null
    quickReplyLoadedText = ""
    quickReplyAttachmentsLoad = null
}

/** Switch the signature on or off for this reply; its draft follows. */
internal fun MeronMobileState.toggleQuickReplySignature() {
    quickReplySignature =
        when (quickReplySignature) {
            QuickReplySignature.On -> QuickReplySignature.Off
            QuickReplySignature.Off -> QuickReplySignature.On
            QuickReplySignature.Unmanaged -> return
        }
    // On an empty bar it starts no new reply: one just sent from it still comes
    // back should its send fail.
    if (quickReplyIsBlank()) return
    ++quickReplyGeneration
    autoSaveQuickReplyDraft()
}

/**
 * Put a saved draft's text in the box, its signature taken off. The app-wide
 * signature is read back from the core asynchronously, so a draft loaded before
 * it lands is looked at again once it does, unless the user has since typed.
 */
internal fun MeronMobileState.loadQuickReplyDraftText(
    saved: String,
    draftId: String,
    quoteStart: Int?,
) {
    quickReplySavedMail = null
    val quoteAt = quoteStart?.takeIf { it in 0 until saved.length } ?: saved.length
    val quote = saved.substring(quoteAt).trim()
    quickReplyQuote = quote

    fun apply() {
        val (text, signature) = quickReplyDraftSignature(saved.substring(0, quoteAt), quickReplySignatureText())
        quickReplyBody =
            when {
                signature != QuickReplySignature.On -> saved
                quote.isEmpty() -> text
                else -> "$text\n\n$quote"
            }
        quickReplySignature = signature
        quickReplyLoadedText = quickReplyBody
    }
    apply()
    if (appSignatureLoaded) return
    scope.launch {
        awaitAppSignatureLoaded()
        val untouched = quickReplyDraftId == draftId && quickReplyBody == saved && quickReplySignature != QuickReplySignature.On
        if (untouched) apply()
    }
}

/** Whether the reply bar holds nothing the user put there, attachments still being read back included. */
internal fun MeronMobileState.quickReplyIsBlank(): Boolean = quickReplyBody.isBlank() && quickReplyAttachments.isEmpty() && quickReplyAttachmentsLoad == null

/** Whether the draft in the bar still lacks its attachments, and can't leave it without them yet. */
private fun MeronMobileState.waitingForQuickReplyAttachments(): Boolean {
    if (quickReplyAttachmentsLoad == null) return false
    status = trs("common.loading")
    return true
}

private suspend fun MeronMobileState.saveQuickReplyDraft(showStatus: Boolean): Boolean =
    quickReplySaveMutex.withLock {
        // Sending cancels this job, but the write it is already making lands on
        // the server regardless. Cancelling between the write and the fold below
        // is what strands the draft: runCatching swallows the CancellationException
        // as a failed save, so the id just written is never published to the bar
        // nor handed over, and the send that cancelled us finds no draft to
        // discard. Once the write is under way, see it through and record it.
        withContext(NonCancellable) { saveQuickReplyDraftLocked(showStatus) }
    }

private suspend fun MeronMobileState.saveQuickReplyDraftLocked(showStatus: Boolean): Boolean {
    // A send is about to discard the draft; saving now could resurrect it. The
    // reply the user has since started still has to reach the server though, so
    // record that a save was turned away and run it once the send settles.
    if (quickReplySendInFlight) {
        quickReplyAutosaveDeferred = true
        return false
    }
    val thread = selectedCoreThread
    val generation = quickReplyGeneration
    val accountId = thread?.accountId?.ifBlank { defaultSendAccountId() }.orEmpty()
    val chosen = chosenReplyTarget()
    val parent = quickReplyAnswered()
    if (accountId.isBlank() || thread == null || parent == null) {
        if (showStatus) status = trs("mobile.status.openThreadBeforeSavingReply")
        return false
    }
    if (quickReplyIsBlank()) {
        if (showStatus) status = trs("mobile.status.nothingToSave")
        return false
    }
    val account = coreAccounts.firstOrNull { it.id == accountId }
    val replyFrom = resolveQuickReplyFrom(parent, account)
    val typed = quickReplyBody
    val quote = quickReplyQuote
    val signed = quickReplySignature == QuickReplySignature.On
    val replyParams =
        parent
            .toReplyMailParams(
                accountId = accountId,
                body = typed,
                from = replyFrom,
                attachments = quickReplyAttachments,
            ).withDefaults(account?.composeDefaults)
    var draftId = quickReplyDraftId.ifBlank { newDraftMessageId(accountId) }
    quickReplyInReplyTo = replyParams.inReplyTo
    quickReplyReferences = replyParams.references
    val pickedAttachments = quickReplyAttachments
    val attachmentsLoad = quickReplyAttachmentsLoad
    val edited = typed != quickReplyLoadedText || pickedAttachments.isNotEmpty()
    val barUnsent = quickReplyUnsent(thread.backendThreadId(), parent, typed, pickedAttachments)
    if (showStatus) status = trs("composer.status.savingDraft")
    // Saved unsigned, it would come back with the signature off; saved before
    // the draft's own attachments are read back, it would lose them. Everything
    // the bar holds is read above, as it may have moved on by the time they land.
    if (signed) awaitAppSignatureLoaded()
    val ownAttachments = if (attachmentsLoad == null) emptyList() else attachmentsLoad.await()
    if (ownAttachments == null) {
        // Unreadable: what the server holds is better than a draft without them.
        // While the bar is still on this conversation, [releaseQuickReplyDraft]
        // keeps what was written; once it has left, that is saved beside the draft.
        if (!edited || quickReplyThreadId == thread.backendThreadId()) return false
        draftId = newDraftMessageId(accountId)
    }
    val savedAttachments = ownAttachments.orEmpty() + pickedAttachments
    val outgoingText = withDraftReplyQuote(signedQuickReplyText(typed, quote, if (signed) signatureTextFor(accountId) else ""), chosen)
    val draft = ComposeDraft(replyParams.to, replyParams.cc, replyParams.bcc, replyParams.subject, outgoingText, savedAttachments, replyTo = replyParams.replyTo)
    // On the device first, in case the server can't be reached.
    val unsent = barUnsent.copy(body = signedQuickReplyText(typed, quote, if (signed) signatureTextFor(accountId) else ""), attachments = savedAttachments)
    unsentMail.busy += unsent.key
    if (quickReplyThreadId == unsent.threadId) quickReplyUnsentKept = true
    val kept = keepUnsent(unsent)
    return runCatching {
        withContext(ioDispatcher) {
            val client = MobileMailCommandClient(core)
            val resolvedDraftId =
                if (draftId.startsWith("local-draft-")) allocateCoreMessageId(client, accountId, draft = true) else draftId
            val params =
                draft
                    .toSaveDraftParams(
                        accountId = accountId,
                        draftId = resolvedDraftId,
                        from = replyFrom,
                    ).copy(
                        inReplyTo = replyParams.inReplyTo,
                        references = replyParams.references,
                    )
            withManagedGoogleAuth(client, accountId) { client.saveDraft(params) }
            resolvedDraftId
        }
    }.also {
        unsentMail.busy -= unsent.key
        if (it.isSuccess) {
            dropUnsent(unsent.key, unsent)
            releaseSentFromDraft(it.getOrThrow())
            quickReplySavedMail = unsent.copy(draftId = it.getOrThrow())
        }
    }.fold(
        onSuccess = { savedDraftId ->
            val threadId = thread.backendThreadId()
            val sameEditor = selectedCoreThread?.backendThreadId() == threadId && quickReplyThreadId == threadId
            val newlyAllocated = draftId.startsWith("local-draft-")
            if (sameEditor && newlyAllocated && quickReplyDraftId.isBlank()) {
                // Publish the allocated id even if the text changed or a send is
                // waiting on the save lock. The next save reuses it, and the
                // waiting send can capture it as the draft it must discard.
                quickReplyDraftId = savedDraftId
                quickReplyDraftSaved = true
                markThreadDraftEverywhere(threadId)
                true
            } else if (quickReplyGeneration != generation || !sameEditor || quickReplySendInFlight) {
                // The save still belongs to the editor that started it. Keep its
                // remote draft, but do not let its completion mutate another
                // thread or a newer version of this reply.
                //
                // A send is waiting on this save's lock and cannot read the id
                // off the bar — the bar has moved on, or never held it — so hand
                // it over directly. Without this the copy just written is the one
                // left in Drafts beside the reply that send is about to deliver.
                if (quickReplySendInFlight) quickReplySendDraftHandover = threadId to savedDraftId
                true
            } else {
                quickReplyDraftId = savedDraftId
                quickReplyDraftSaved = true
                markThreadDraftEverywhere(threadId)
                if (showStatus) status = trs("mobile.status.draftSaved")
                true
            }
        },
        onFailure = {
            if (kept && isUnreachable(it.message)) {
                status = trs("mobile.status.draftKeptOnDevice")
            } else if (showStatus || !kept) {
                status = trsError("mobile.status.draftSaveFailed", it)
            }
            false
        },
    )
}

// Hides the draft hydrated into quick reply wherever it sits in the loaded
// conversation. An optimistic sent bubble is appended after it, so tail-only
// matching would reveal the draft again while sending.
internal fun MeronMobileState.visibleThreadMessages(): List<MessageBody> {
    // Drafts a send has taken over are hidden too, until their discard comes
    // back: navigating away clears the bar's id, so reopening the conversation
    // mid-send would otherwise show the draft beside the reply it was sent as.
    val hidden = quickReplyConsumedDraftIds.toMutableSet()
    // Without the bar (the conversation-footer setting), a draft is a bubble like any other.
    if (quickReplyDraftId.isNotBlank() && effectiveConversationFooter() == ConversationFooter.Reply) {
        hidden += quickReplyDraftId.normalizedComposeDraftId()
    }
    if (hidden.isEmpty()) return messages
    return messages.filterNot {
        folderIsDrafts(it.folderId) && it.messageId.normalizedComposeDraftId() in hidden
    }
}

/**
 * What the conversation shows at its bottom: the conversation-footer setting,
 * except that a reply already in the bar, or a message chosen to answer from
 * it, keeps it, so switching the setting
 * mid-reply hides nothing unsaved. The reply keeps its bar until it is sent,
 * emptied, or left behind with its thread, through its send, so a failed one
 * still has the bar's Retry, and while the bar still owns a saved draft, which
 * the bar discards once emptied and keeps out of the conversation till then.
 */
internal fun MeronMobileState.effectiveConversationFooter(): ConversationFooter {
    val replyHeld =
        !quickReplyIsBlank() ||
            quickReplyTarget != null ||
            quickReplyDraftId.isNotBlank() ||
            (quickReplySendInFlight && quickReplySendThreadId == quickReplyThreadId) ||
            quickReplyFailure.isNotBlank()
    return if (replyHeld) ConversationFooter.Reply else conversationFooter
}

/**
 * The message the conversation's buttons reply to and forward: the one the
 * reply bar would answer, but never a draft, which would answer a message never
 * sent; the draft's own bubble is where it is edited.
 */
internal fun MeronMobileState.conversationActionTarget(
    thread: ThreadSummary?,
    messages: List<MessageBody>,
): MessageBody? = quickReplyParent(thread, messages.filterNot { it.inDraftsFolder() })?.takeUnless { it.inDraftsFolder() }

/**
 * Switch what sits at the bottom of a conversation. Back to the reply bar, the
 * draft its hydration passed over while there was no bar takes its place in it
 * now, as it would have on load.
 */
internal fun MeronMobileState.setConversationFooter(footer: ConversationFooter) {
    conversationFooter = footer
    if (footer != ConversationFooter.Reply) return
    hydrateQuickReplyFromTailDraft(quickReplyThreadId, messages)
    if (quickReplyThreadId.isNotBlank()) restoreUnsentReply(quickReplyThreadId)
}

internal fun MeronMobileState.autoSaveQuickReplyDraft() {
    scope.launch {
        saveQuickReplyDraft(showStatus = false)
    }
}

/**
 * Run a save that a send in flight turned away. The bar empties on the click, so
 * the user can start their next reply while the previous one is still going out
 * — and that reply's debounce lands inside the send, where saving is refused.
 * Nothing else reschedules it: until it runs, the copy in Drafts still holds the
 * text that was already sent, and the reply on screen is not saved anywhere.
 */
private fun MeronMobileState.runDeferredQuickReplyAutosave() {
    if (!quickReplyAutosaveDeferred) return
    quickReplyAutosaveDeferred = false
    if (quickReplyIsBlank()) return
    autoSaveQuickReplyDraft()
}

// Flushes any pending debounced autosave immediately — used when navigating
// away from the thread screen, mirroring closeCompose()'s autosave-on-close
// for the full composer, so the last few keystrokes aren't lost to the
// debounce window.
internal fun MeronMobileState.flushQuickReplyAutosave() {
    // A voice note under way is kept with the draft, which it saves itself.
    val attached = quickReplyAttachments
    voiceNotes?.finish()
    val savedWithNote = quickReplyAttachments !== attached
    quickReplyAutosaveJob?.cancel()
    quickReplyAutosaveJob = null
    if (quickReplyIsBlank()) {
        discardQuickReplyDraftIfEmpty()
    } else if (!savedWithNote) {
        autoSaveQuickReplyDraft()
    }
}

internal fun MeronMobileState.discardQuickReplyDraftIfEmpty() {
    if (!quickReplyIsBlank()) return
    // A send out for this conversation is still holding this draft as the copy
    // it falls back on if it fails. Emptying a *newer* reply out of the bar is
    // not permission to delete the safety net of the one already on its way.
    if (quickReplySendInFlight && quickReplySendThreadId == quickReplyThreadId) return
    dropUnsentQuickReply()
    val draftId = quickReplyDraftId.takeIf { quickReplyDraftSaved } ?: return
    val thread = selectedCoreThread ?: return
    val accountId = thread.accountId.ifBlank { defaultSendAccountId() }
    quickReplyDraftId = ""
    quickReplyDraftSaved = false
    quickReplyInReplyTo = ""
    quickReplyReferences = ""
    // What is typed next is a new reply, whatever the draft was saved with.
    quickReplySignature = QuickReplySignature.On
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                withManagedGoogleAuth(client, accountId) {
                    client.discardDraft(
                        DiscardDraftParams(accountId = accountId, draftId = draftId),
                    )
                }
            }
        }.onSuccess {
            val normalizedDraftId = draftId.normalizedComposeDraftId()
            val anotherDraftRemains =
                messages.any {
                    it.messageId.normalizedComposeDraftId() != normalizedDraftId && folderIsDrafts(it.folderId)
                }
            // Clearing only the open thread's copy leaves the thread in
            // locallyDraftedThreadIds, and the refresh below stamps the flag
            // straight back onto the row it just fetched — so the badge outlives
            // the draft everywhere the thread is listed.
            if (!anotherDraftRemains) clearThreadDraftEverywhere(thread.backendThreadId())
            syncCoreThreads(syncFirst = false)
            selectedCoreThread = selectedCoreThread?.copy(hasDraft = anotherDraftRemains)
        }
    }
}

/**
 * "Quote in reply" on text selected in [message]: the passage, quoted, goes where
 * the user writes their answer to it. That is the reply bar, after whatever it
 * already holds, so several passages can be answered in turn; or, from the reader, without the bar (the conversation-footer
 * setting), or for encrypted mail (the bar could send its decrypted text in the
 * clear), a reply to the message in the full composer. Decrypted mail its
 * sender isn't shown to have written is never quoted, as its whole quote isn't.
 */
internal fun MeronMobileState.quoteSelectionInReply(
    message: MessageBody,
    selection: String,
    fromReader: Boolean,
) {
    val quoted = quotedSelectionText(selection)
    if (quoted.isEmpty() || !message.mayQuoteOriginal()) return
    val inBar =
        !fromReader &&
            message.crypto?.encrypted != true &&
            quickReplyThreadId.isNotBlank() &&
            effectiveConversationFooter() == ConversationFooter.Reply
    if (!inBar) {
        replyToMessage(message, replyAll = false, quotedSelection = quoted)
        return
    }
    // The caret goes on the blank line under the quote, where the answer to it
    // is written.
    val text = quickReplyBody.trimEnd().let { if (it.isEmpty()) quoted else "$it\n\n$quoted" } + "\n\n"
    onQuickReplyBodyChange(text)
    quickReplyFocusRequest = QuickReplyFocusRequest(quickReplyFocusRequest.sequence + 1, caret = text.length)
}

internal fun MeronMobileState.onQuickReplyBodyChange(value: String) {
    quickReplyBody = value
    // The copy of the signature the draft came with is gone: nothing is left
    // for the app's own to double, and an emptied box starts afresh.
    if (quickReplySignature == QuickReplySignature.Unmanaged && !hasSignatureLine(value, quickReplySignatureText())) {
        quickReplySignature = if (value.isBlank()) QuickReplySignature.On else QuickReplySignature.Off
    }
    ++quickReplyGeneration
    quickReplyFailure = ""
    quickReplyAutosaveJob?.cancel()
    quickReplyAutosaveJob =
        scope.launch {
            delay(1200)
            // Waited for here rather than inside the save, which would hold off
            // the flush of anything written meanwhile.
            quickReplyAttachmentsLoad?.await()
            if (quickReplyIsBlank()) {
                discardQuickReplyDraftIfEmpty()
            } else {
                saveQuickReplyDraft(showStatus = false)
            }
        }
}

/** Escalate the quick reply bar into the full composer, seeded as a reply and
 * carrying over whatever has been typed. `replyAll` seeds the wider recipient
 * list; the bar has no recipient fields to show it in, so reply-all always
 * lands here rather than in the bar. */
internal fun MeronMobileState.openQuickReplyInFullEditor(replyAll: Boolean = false) {
    // A voice note under way goes along. Saving it here would race with the
    // editor, which has to know the draft it takes over.
    quickReplyHandingOver = true
    voiceNotes?.finish()
    quickReplyHandingOver = false
    if (waitingForQuickReplyAttachments()) return
    val thread = selectedCoreThread
    val accountId = thread?.accountId?.ifBlank { defaultSendAccountId() }.orEmpty()
    val chosen = chosenReplyTarget()
    val parent = quickReplyAnswered()
    if (accountId.isBlank() || thread == null || parent == null) {
        status = trs("mobile.status.openThreadBeforeReplying")
        return
    }
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssNoReplies")
        return
    }
    ++quickReplyGeneration
    val replyFrom = resolveQuickReplyFrom(parent, coreAccounts.firstOrNull { it.id == accountId })
    val generation = ++composeSessionGeneration
    val open: MeronMobileState.(ReplyQuote?) -> Unit = open@{ quote ->
        if (generation != composeSessionGeneration || selectedCoreThread?.id != thread.id) return@open
        // The bar as it stands now, not at the tap: loading the quote's images
        // can take a moment the user keeps typing through.
        //
        // With the signature on, only the text is handed over: the full composer
        // inserts and tracks its own copy, swappable if the draft later changes
        // identity. Left off, or edited by the user, the composer adds none.
        // A quote in the bar keeps the signature above it, where the bar puts it.
        val holdsQuote = quickReplyQuote.isNotBlank() && quickReplyBody.trim().endsWith(quickReplyQuote)
        val composerSigns = quickReplySignature == QuickReplySignature.On && !holdsQuote
        val outgoingText = quickReplyOutgoingText()
        val params =
            parent.toReplyMailParams(
                accountId = accountId,
                body = quickReplyBody.trim(),
                from = replyFrom,
                attachments = quickReplyAttachments,
                replyAll = replyAll,
            )
        composeSignaturePending = false
        ++composeIdentityGeneration
        // What the composer held before is kept on its own.
        composeUnsentKey = ""
        composeSavedMail = null
        composeLostAccountId = ""
        to = params.to
        cc = params.cc
        bcc = params.bcc
        replyTo = ""
        subject = params.subject
        // A quote goes under what was typed, with the signature between the two.
        // A bar holding a saved quoted reply already has both.
        val alreadyQuoted = quote?.inBody(params.body) == true
        body =
            if (alreadyQuoted || !composerSigns) {
                composeSignature = null
                outgoingText
            } else {
                seedBodyWithSignature(params.body, accountId)
            }
        attachments = quickReplyAttachments
        // A quick reply is plain text; nothing carries over from an earlier
        // forward, only the quote of the message it answers: folded away, or
        // left where it is when the bar already holds it.
        applyReplyQuote(quote?.takeIf { alreadyQuoted })
        composeFoldedQuote = quote?.takeUnless { alreadyQuoted }
        composeFromAccountId = accountId
        composeFromEmail = replyFrom
        // Hand off any draft already saved for this quick reply so continuing in the
        // full editor keeps editing the same server-side draft instead of creating a
        // duplicate one.
        composeDraftId = quickReplyDraftId
        composeDraftSaved = quickReplyDraftSaved
        composeDraftAccountId = if (quickReplyDraftSaved) accountId else ""
        composeInReplyTo = params.inReplyTo
        composeEncrypt = if (parent.crypto?.encrypted == true) true else null
        composeReplyEncrypted = parent.crypto?.encrypted == true
        composeCryptoLocked = parent.crypto?.encrypted == true && alreadyQuoted
        composeReferences = params.references
        composeForwards = null
        quickReplyAutosaveJob?.cancel()
        quickReplyAttachments = emptyList()
        quickReplyFailure = ""
        quickReplyDraftId = ""
        quickReplyDraftSaved = false
        quickReplyInReplyTo = ""
        quickReplyReferences = ""
        quickReplyFrom = ""
        // The thread is still behind the composer, so the bar the user comes
        // back to is a fresh quick reply.
        clearQuickReplyText()
        composeReturnScreen = Screen.Thread
        addComposeDefaults()
        rememberComposeSeed()
        // The user attached these, so closing the editor keeps them.
        composeSeed = composeSeed.copy(attachments = emptyList())
        screen = Screen.Compose
        status = ""
        if (quickReplyUnsentKept) {
            quickReplyUnsentKept = false
            val replyKey = unsentReplyKey(thread.backendThreadId())
            // Kept as the editor's from now on.
            val moved = composeUnsent()
            scope.launch { if (moved == null || keepUnsent(moved)) dropUnsent(replyKey) }
        }
    }
    if (appSignatureLoaded && !quoteReplies && chosen == null) {
        open(null)
    } else {
        scope.launch {
            awaitAppSignatureLoaded()
            open(barReplyQuoteFor(parent, accountId, chosen = chosen != null))
        }
    }
}

/** Send the quick reply, or with [sendAt] (epoch seconds) schedule it for then. */
internal fun MeronMobileState.sendQuickReply(sendAt: Long? = null) {
    if (quickReplySendInFlight) return
    if (waitingForQuickReplyAttachments()) return
    val thread = selectedCoreThread
    val threadId = thread?.backendThreadId().orEmpty()
    val accountId = thread?.accountId?.ifBlank { defaultSendAccountId() }.orEmpty()
    val chosen = chosenReplyTarget()
    val parent = quickReplyAnswered()
    val sentAttachments = quickReplyAttachments
    if (accountId.isBlank() || thread == null || parent == null) {
        status = trs("mobile.status.openThreadBeforeReplying")
        return
    }
    if (threadIdIsRss(thread.id)) {
        status = trs("mobile.status.rssNoReplies")
        return
    }
    if (quickReplyIsBlank()) {
        status = trs("mobile.status.writeReplyBeforeSending")
        return
    }
    // The box doesn't show the signature, so nothing there would tell that the
    // reply went out without one.
    if (quickReplySignature == QuickReplySignature.On && !appSignatureLoaded) {
        status = trs("mobile.status.waitingForSignatureSend")
        return
    }
    val sentBody = quickReplyOutgoingText()
    quickReplyFailure = ""
    quickReplyAutosaveJob?.cancel()
    quickReplySendInFlight = true
    // Which conversation the send belongs to, so a read landing mid-send knows
    // the draft at its tail is this send's and not a reply left unfinished.
    // The bar is empty from the click, so its own emptiness no longer says so.
    quickReplySendThreadId = threadId
    pendingCertificateRetry = null
    pendingQuickReplySend = null
    val generation = quickReplyGeneration
    // The bar's draft as it stood at the click. Read here rather than in the
    // coroutine below, which starts a turn later: a tap that leaves the
    // conversation in between would clear the bar, and this send would have no
    // owner to discard.
    val claimedDraftOwner =
        quickReplyDraftId
            .takeIf { quickReplyDraftSaved && it.isNotBlank() }
            ?.let { ComposeDraftOwner(accountId, it, threadId) }
    // Hold it from the click too. The allocation below is long enough to leave
    // the conversation and come back, and the draft rehydrated in between holds
    // the text being sent — indistinguishable, by the time the send settles,
    // from a newer reply the user has started.
    claimedDraftOwner?.let { quickReplyConsumedDraftIds += it.draftId.normalizedComposeDraftId() }
    val account = coreAccounts.firstOrNull { it.id == accountId }
    val replyFrom = resolveQuickReplyFrom(parent, account)
    val baseParams =
        parent
            .toReplyMailParams(
                accountId = accountId,
                body = sentBody,
                from = replyFrom,
                attachments = sentAttachments,
            ).withDefaults(account?.composeDefaults)
    // Empty the visible bar on the click, not when the send settles. The work
    // below — an autosave still holding the lock, then an identity round trip,
    // then the send itself — runs for seconds against a slow mailbox, and
    // leaving the text sitting there reads as a tap that did nothing.
    //
    // Only what the user can see is cleared. The draft id stays on the bar: a
    // failed send keeps that draft as its safety net, and edits made after the
    // failure have to write back into the same copy rather than open a second
    // one beside it. The success path below clears the id once there is nothing
    // left to fall back to.
    val barUnsent = unsentMail.keptNow(unsentReplyKey(threadId))
    quickReplyUnsentKept = false
    val barBodyAtClick = quickReplyBody
    val barSignatureAtClick = quickReplySignature
    val barQuoteAtClick = quickReplyQuote
    quickReplyAttachments = emptyList()
    clearQuickReplyText()
    // Render the sent bubble optimistically — on the click, before the send
    // round-trip — so replying feels instant. The bubble shows a "Sending…"
    // status until the canonical stored message replaces it on re-fetch; on
    // failure it flips to "Failed" and stays visible so the reply isn't lost.
    // A counter suffix keeps ids unique even for two sends in the same
    // millisecond — message ids key the conversation list, duplicates crash.
    val tempId = "local-send-${currentTimeMillis()}-${localSendSequence++}"
    // A scheduled reply has none: it is listed under Scheduled until it is sent.
    val bubble =
        MessageBody(
            id = tempId,
            folderId = parent.folderId,
            from = trs("chat.you"),
            fromAddr = replyFrom.ifBlank { account?.email.orEmpty() },
            to = baseParams.to,
            cc = baseParams.cc,
            bcc = baseParams.bcc,
            replyTo = baseParams.replyTo,
            subject = baseParams.subject,
            body = sentBody,
            references = baseParams.references,
            dateEpochSeconds = currentTimeMillis() / 1000,
            hasAttachments = sentAttachments.isNotEmpty(),
            attachments =
                sentAttachments.map {
                    MessageAttachment(filename = it.displayName, mimeType = it.mimeType, sizeBytes = it.sizeBytes)
                },
            sendStatus = SendStatus.Sending,
        )
    if (sendAt == null) messages = messages + bubble
    val schedule =
        sendAt?.let {
            QuickReplySchedule(
                sendAt = it,
                barBody = barBodyAtClick,
                barSignature = barSignatureAtClick,
                barQuote = barQuoteAtClick,
                barTarget = chosen,
                barAttachments = sentAttachments,
                bubble = bubble,
                draft =
                    ComposeDraft(baseParams.to, baseParams.cc, baseParams.bcc, baseParams.subject, withDraftReplyQuote(sentBody, chosen), sentAttachments, replyTo = baseParams.replyTo)
                        .toSaveDraftParams(accountId = accountId, draftId = "", from = replyFrom)
                        .copy(inReplyTo = baseParams.inReplyTo, references = baseParams.references),
            )
        }
    val sentUnsent =
        UnsentMail(
            key = "sent:$tempId",
            threadId = threadId,
            // By name, the primary too: blank would pick the sender again.
            from = bubble.fromAddr,
            body = sentBody,
            draftId = claimedDraftOwner?.draftId.orEmpty(),
            target = UnsentReplyTarget.of(parent),
            attachments = sentAttachments,
        )
    scope.launch {
        // On the device before anything that needs the server: the bar no
        // longer holds it.
        if (keepUnsent(sentUnsent)) {
            // The same text, kept while it was being written; not that of a
            // reply begun since.
            dropUnsentReply(threadId, barUnsent, sentUnsent)
        }
        val pending =
            quickReplySaveMutex.withLock {
                // Settle who owns the draft this reply consumed *before* the
                // identity allocation below: that is a round trip, and until the
                // owner is resolved and held, reopening the conversation can
                // hydrate the very draft being sent, and a failed allocation can
                // leave a handover behind for some later send to act on.
                //
                // Any autosave from before the click has finished by now — it
                // held this same lock — so whatever it handed over is here.
                val resolvedOwner =
                    claimedDraftOwner
                        ?: quickReplyDraftId
                            .takeIf { quickReplyDraftSaved && it.isNotBlank() && quickReplyThreadId == threadId }
                            ?.let { ComposeDraftOwner(accountId, it, threadId) }
                        ?: quickReplySendDraftHandover
                            ?.takeIf { it.first == threadId }
                            ?.let { ComposeDraftOwner(accountId, it.second, threadId) }
                quickReplySendDraftHandover = null
                resolvedOwner?.let { quickReplyConsumedDraftIds += it.draftId.normalizedComposeDraftId() }
                if (resolvedOwner != null && resolvedOwner != claimedDraftOwner) keepUnsent(sentUnsent.copy(draftId = resolvedOwner.draftId))
                val outboundMessageId =
                    runCatching {
                        withContext(ioDispatcher) { allocateCoreMessageId(MobileMailCommandClient(core), accountId, draft = false) }
                    }.getOrElse {
                        quickReplySendInFlight = false
                        quickReplySendThreadId = ""
                        resolvedOwner?.let { owner ->
                            quickReplyConsumedDraftIds -= owner.draftId.normalizedComposeDraftId()
                        }
                        // Nothing was sent, so take the optimistic bubble back
                        // down rather than leave a reply that does not exist.
                        messages = messages.filterNot { message -> message.id == tempId }
                        // No send was ever dispatched, so there is no pending
                        // reply for Retry to resend. Put the reply back where the
                        // user left it instead: the box they typed it into, ready
                        // to send again. Only if they have not started another.
                        quickReplyFailure = it.message.orEmpty()
                        if (schedule != null) {
                            restoreUnscheduledReply(PendingQuickReplySend(accountId, baseParams, tempId, threadId, resolvedOwner, generation, schedule))
                        } else if (quickReplyGeneration == generation) {
                            quickReplyBody = barBodyAtClick
                            quickReplySignature = barSignatureAtClick
                            quickReplyQuote = barQuoteAtClick
                            quickReplyTarget = chosen
                            quickReplyAttachments = sentAttachments
                            // The bar's again, to be saved or erased from there.
                            quickReplyUnsentKept = true
                            if (keepUnsent(sentUnsent.copy(key = unsentReplyKey(threadId)))) dropUnsent(sentUnsent.key)
                        }
                        status = trsError("compose.toast.sendFailed", it)
                        return@launch
                    }
                // The quote goes out with the mail but stays out of the bar and
                // the bubble: the conversation already shows what it answers.
                val quote = barReplyQuoteFor(parent, accountId, chosen = chosen != null)
                val params =
                    baseParams
                        .copy(messageId = outboundMessageId)
                        .let { if (quote == null) it else it.withReplyQuote(quote.text, quote.html, quote.marker, quote.inlineAttachments) }
                // The bubble went up on the click; only its id was still unknown.
                messages =
                    messages.map { message ->
                        if (message.id == tempId) message.copy(messageId = outboundMessageId) else message
                    }
                PendingQuickReplySend(
                    accountId = accountId,
                    params = params,
                    tempMessageId = tempId,
                    threadId = threadId,
                    draftOwner = resolvedOwner,
                    quickReplyGeneration = generation,
                    schedule = schedule,
                    barUnsent = barUnsent,
                    unsent = sentUnsent,
                )
            }
        pendingQuickReplySend = pending
        if (sendAt == null) status = trs("mobile.status.sendingReply")
        dispatchQuickReplySend(pending)
    }
}

internal fun MeronMobileState.retryQuickReplySend() {
    val pending = pendingQuickReplySend ?: return
    // The reply is resent from the params it was captured with, so it only has
    // to belong to the conversation on screen. Requiring the bar to be untouched
    // made a failed send unretryable the moment the user typed anything.
    if (selectedCoreThread?.backendThreadId() != pending.threadId) return
    retryQuickReplySend(pending)
}

internal fun MeronMobileState.retryQuickReplySend(pending: PendingQuickReplySend) {
    if (quickReplySendInFlight) return
    pendingQuickReplySend = pending
    quickReplySendInFlight = true
    // A retry is a send: it owns this conversation's draft for as long as it is
    // out, exactly as the first attempt did. Without this the guards that read
    // the pair see a blank thread and stand down for the whole retry.
    quickReplySendThreadId = pending.threadId
    quickReplyFailure = ""
    messages = messages.map { if (it.id == pending.tempMessageId) it.copy(sendStatus = SendStatus.Sending) else it }
    status = trs("mobile.status.sendingReply")
    scope.launch { dispatchQuickReplySend(pending) }
}

private suspend fun MeronMobileState.dispatchQuickReplySend(pending: PendingQuickReplySend) {
    val encryptedReply =
        runCatching { repliesToEncryptedMail(pending.accountId, pending.params.inReplyTo) }.getOrElse {
            pending.draftOwner?.let { quickReplyConsumedDraftIds -= it.draftId.normalizedComposeDraftId() }
            quickReplySendInFlight = false
            quickReplySendThreadId = ""
            quickReplyFailure = it.message.orEmpty()
            messages = messages.map { message -> if (message.id == pending.tempMessageId) message.copy(sendStatus = SendStatus.Failed) else message }
            if (pending.schedule != null) status = trsError("mobile.status.replyFailed", it)
            restoreUnscheduledReply(pending)
            return
        }
    if (encryptedReply && !runCatching { confirmChangedRecipientKeys(pending.accountId, pending.params.to, pending.params.cc, pending.params.bcc) }.getOrDefault(false)) {
        pending.draftOwner?.let { quickReplyConsumedDraftIds -= it.draftId.normalizedComposeDraftId() }
        quickReplySendInFlight = false
        quickReplySendThreadId = ""
        messages = messages.map { if (it.id == pending.tempMessageId) it.copy(sendStatus = SendStatus.Failed) else it }
        restoreUnscheduledReply(pending)
        return
    }
    // Claim the draft this reply consumed for as long as the send is settling,
    // so reopening the conversation before the discard returns cannot hydrate
    // the sent text back into the reply bar.
    val consumedDraftId =
        pending.draftOwner
            ?.draftId
            ?.normalizedComposeDraftId()
            .orEmpty()
    if (consumedDraftId.isNotBlank()) quickReplyConsumedDraftIds += consumedDraftId
    val schedule = pending.schedule
    // The core discards a scheduled reply's draft itself, once the reply is
    // safely queued and even if that has to wait for a connection.
    val coreDiscardsDraft = schedule != null && pending.draftOwner != null && !barKeepsDraftOf(pending)
    runCatching {
        withContext(ioDispatcher) {
            val client = MobileMailCommandClient(core)
            if (schedule != null) {
                client.schedule(pending.params, schedule.sendAt, if (coreDiscardsDraft) pending.draftOwner?.draftId.orEmpty() else "")
            } else {
                withManagedGoogleAuth(client, pending.accountId) { client.send(pending.params) }
            }
        }
    }.onSuccess { response ->
        dropUnsent(pending.unsentKey)
        if (schedule != null) dropUnsentReply(pending.threadId, pending.barUnsent, pending.unsent)
        val sameEditorGeneration = quickReplyGeneration == pending.quickReplyGeneration
        // The bar has carried on writing into this same draft — it moved on but
        // kept the id — so it holds the user's next reply now, not the text that
        // just went out, and the autosave following this send will write theirs
        // over it. That is the one case where the draft stays.
        val barKeptTheDraft = !coreDiscardsDraft && barKeepsDraftOf(pending)
        // Everything else — the bar untouched, or moved to another thread or
        // another draft — leaves nobody pointing at the consumed copy, and not
        // discarding it is what strands it in Drafts beside the sent reply.
        var consumedDraftDiscarded = false
        pending.draftOwner?.takeIf { !barKeptTheDraft }?.let { owner ->
            consumedDraftDiscarded = coreDiscardsDraft ||
                runCatching {
                    withContext(ioDispatcher) {
                        MobileMailCommandClient(core).discardDraft(
                            DiscardDraftParams(accountId = owner.accountId, draftId = owner.draftId),
                        )
                    }
                }.isSuccess
            if (consumedDraftDiscarded) {
                removeDiscardedDraftFromOpenThread(owner.draftId, owner.threadId)
                // The bar can still be claiming the copy just deleted — an empty
                // box that was typed in and cleared keeps its id. Leaving the
                // claim would point the next save at a draft that is gone.
                if (quickReplyDraftId.normalizedComposeDraftId() == owner.draftId.normalizedComposeDraftId()) {
                    quickReplyDraftId = ""
                    quickReplyDraftSaved = false
                }
            }
        }
        if (pendingQuickReplySend == pending) pendingQuickReplySend = null
        if (pendingCertificateRetry == PendingCertificateRetry.QuickReply(pending)) pendingCertificateRetry = null
        quickReplySendInFlight = false
        quickReplySendThreadId = ""
        if (sameEditorGeneration) {
            quickReplyFailure = ""
            quickReplyAttachments = emptyList()
            quickReplyDraftId = ""
            quickReplyDraftSaved = false
            quickReplyInReplyTo = ""
            quickReplyReferences = ""
            ++quickReplyGeneration
            clearQuickReplyText()
        }
        status = trs(if (schedule == null) "mobile.status.replySent" else "scheduled.saved")
        val threadStillOpen = selectedCoreThread?.backendThreadId() == pending.threadId
        if (threadStillOpen) {
            messages =
                if (schedule == null) {
                    messages.map { if (it.id == pending.tempMessageId) it.copy(sendStatus = SendStatus.None) else it }
                } else {
                    // A bubble an earlier attempt that failed left.
                    messages.filterNot { it.id == pending.tempMessageId }
                }
        }
        errorBanner = null
        if (schedule == null) warnUndelivered(response)
        syncCoreThreads(syncFirst = false)
        refreshKanbanColumnsHoldingThread(pending.threadId)
        if (threadStillOpen) {
            runCatching { reloadCurrentThreadMessages() }.onSuccess {
                // The read can race the server-side discard and return its stale
                // pre-discard row. The discard already succeeded, so reconcile
                // that row once more after applying the refreshed conversation.
                pending.draftOwner?.takeIf { !barKeptTheDraft && consumedDraftDiscarded }?.let { owner ->
                    removeDiscardedDraftFromOpenThread(owner.draftId, owner.threadId)
                }
            }
        }
        // Only now stop hiding it. Released any earlier, the refreshes above can
        // paint the server's pre-discard draft row beside the reply it was sent
        // as, leaving both cards on screen until the next read drops one.
        val undiscardedDraft = pending.draftOwner?.takeIf { !barKeptTheDraft && !consumedDraftDiscarded }
        if (undiscardedDraft != null) {
            // The reply went out, so the copy left behind is stale rather than
            // a safety net: released now, it could hydrate the sent text back
            // into the bar. It stays hidden until a retry removes it.
            retrySentDraftDiscard(undiscardedDraft)
        } else if (consumedDraftId.isNotBlank() && !coreDiscardsDraft) {
            // One the core discards may still be there: it stays hidden.
            quickReplyConsumedDraftIds -= consumedDraftId
        }
        runDeferredQuickReplyAutosave()
    }.onFailure {
        // A failed send leaves the draft as the safety net it was written to be.
        if (consumedDraftId.isNotBlank()) quickReplyConsumedDraftIds -= consumedDraftId
        quickReplySendInFlight = false
        quickReplySendThreadId = ""
        val message = it.message ?: trs("compose.toast.sendFailed")
        status = trsError("mobile.status.replyFailed", it)
        // The bubble belongs to this send, not to whoever holds the bar now.
        // Gating it on the editor left it reading "Sending…" for good once the
        // user started their next reply — the one state it must never show is a
        // send that is no longer happening.
        messages = messages.map { if (it.id == pending.tempMessageId) it.copy(sendStatus = SendStatus.Failed) else it }
        // Retry resends the params this send captured, so the conversation being
        // open is enough to offer it; the bar having moved on is not a reason to
        // hide the only way back to a reply that never went out.
        if (selectedCoreThread?.backendThreadId() == pending.threadId) {
            quickReplyFailure = message
        }
        restoreUnscheduledReply(pending)
        if (untrustedCertificateProtocol(message) != null) {
            errorBanner = message
            pendingCertificateRetry = PendingCertificateRetry.QuickReply(pending)
        } else if (pendingCertificateRetry == PendingCertificateRetry.QuickReply(pending)) {
            pendingCertificateRetry = null
        }
        runDeferredQuickReplyAutosave()
    }
}

/**
 * Whether [pending]'s draft holds something else by now: the reply the bar has
 * moved on to, or what the full editor took over from it.
 */
private fun MeronMobileState.barKeepsDraftOf(pending: PendingQuickReplySend): Boolean {
    val draftId = pending.draftOwner?.draftId?.normalizedComposeDraftId()
    if (draftId.isNullOrBlank() || quickReplyGeneration == pending.quickReplyGeneration) return false
    if (composeDraftId.normalizedComposeDraftId() == draftId) return true
    // An empty box is not "the user's next reply". Typing one and
    // clearing it again moves the generation on while leaving the id
    // claimed, and treating that as kept is what left the draft in
    // Drafts still holding the reply that already went out.
    return !quickReplyIsBlank() &&
        quickReplyThreadId == pending.draftOwner.threadId &&
        quickReplyDraftId.normalizedComposeDraftId() == draftId
}

/**
 * Put a reply that couldn't be scheduled back in the bar, to schedule or send
 * again. If the bar has moved on (another reply, another conversation), save it
 * to Drafts instead: the save pending at the tap was cancelled, so nothing else
 * may hold what was written. No-op for a reply sent now.
 */
private fun MeronMobileState.restoreUnscheduledReply(pending: PendingQuickReplySend) {
    val schedule = pending.schedule ?: return
    if (quickReplyGeneration == pending.quickReplyGeneration) {
        quickReplyBody = schedule.barBody
        quickReplySignature = schedule.barSignature
        quickReplyQuote = schedule.barQuote
        quickReplyTarget = schedule.barTarget
        quickReplyAttachments = schedule.barAttachments
        // It is sent again from the bar, not by its Retry.
        quickReplyFailure = ""
        if (pendingQuickReplySend == pending) pendingQuickReplySend = null
        autoSaveQuickReplyDraft()
        scope.launch { dropUnsent(pending.unsentKey) }
        return
    }
    // No Retry while the rescue below runs: scheduled again meanwhile, the
    // reply would end up both in Drafts and in the outbox.
    val failure = quickReplyFailure
    quickReplyFailure = ""
    if (pendingQuickReplySend == pending) pendingQuickReplySend = null
    val ownDraftId = pending.draftOwner?.draftId.orEmpty()
    val heldId = ownDraftId.normalizedComposeDraftId()
    // Decided once: a draft the bar or the full editor carries on with is
    // theirs for good, even after they have let go of it.
    var draftId =
        ownDraftId.takeIf {
            heldId.isNotBlank() &&
                quickReplyDraftId.normalizedComposeDraftId() != heldId &&
                composeDraftId.normalizedComposeDraftId() != heldId
        }
    // Its older text must not fill the bar while the newer is written over it.
    val held = draftId != null
    if (held) quickReplyConsumedDraftIds += heldId
    scope.launch {
        var saved = false
        for (delayMs in listOf(0L) + sentDraftDiscardRetryDelaysMs) {
            delay(delayMs)
            saved =
                quickReplySaveMutex.withLock {
                    // Opened in the full editor since.
                    if (held && draftId == ownDraftId && composeDraftId.normalizedComposeDraftId() == heldId) draftId = null
                    runCatching {
                        withContext(NonCancellable + ioDispatcher) {
                            val client = MobileMailCommandClient(core)
                            val id = draftId ?: allocateCoreMessageId(client, pending.accountId, draft = true).also { draftId = it }
                            withManagedGoogleAuth(client, pending.accountId) { client.saveDraft(schedule.draft.copy(draftId = id)) }
                        }
                    }.isSuccess
                }
            if (saved) break
            // Until a save lands, the bubble shows what hasn't been kept.
            if (selectedCoreThread?.backendThreadId() == pending.threadId && messages.none { it.id == pending.tempMessageId }) {
                messages = messages + schedule.bubble.copy(sendStatus = SendStatus.Failed)
            }
        }
        if (held) quickReplyConsumedDraftIds -= heldId
        if (saved) {
            dropUnsent(pending.unsentKey)
            messages = messages.filterNot { it.id == pending.tempMessageId }
            markThreadDraftEverywhere(pending.threadId)
            status = trs("composer.status.savedToDrafts")
        } else if (selectedCoreThread?.backendThreadId() == pending.threadId && pendingQuickReplySend == null && !quickReplySendInFlight) {
            pendingQuickReplySend = pending
            quickReplyFailure = failure.ifBlank { trs("compose.toast.sendFailed") }
        }
    }
}

/**
 * Keep trying to discard the draft of a message that already went out, after
 * the discard that followed the send failed. Until one succeeds the draft stays
 * among [MeronMobileState.quickReplyConsumedDraftIds]: hidden from the
 * conversation and never hydrated into the reply bar, where it would put text
 * that was already sent one tap from going out twice.
 */
internal fun MeronMobileState.retrySentDraftDiscard(owner: ComposeDraftOwner) {
    val id = owner.draftId.normalizedComposeDraftId()
    if (id.isBlank()) return
    quickReplyConsumedDraftIds += id
    scope.launch {
        for (delayMs in sentDraftDiscardRetryDelaysMs) {
            delay(delayMs)
            // Reopened in the full composer meanwhile: it is the user's again.
            if (composeDraftId.normalizedComposeDraftId() == id) {
                quickReplyConsumedDraftIds -= id
                return@launch
            }
            val discarded =
                runCatching {
                    withContext(ioDispatcher) {
                        MobileMailCommandClient(core).discardDraft(
                            DiscardDraftParams(accountId = owner.accountId, draftId = owner.draftId),
                        )
                    }
                }.isSuccess
            if (discarded) {
                quickReplyConsumedDraftIds -= id
                removeDiscardedDraftFromOpenThread(owner.draftId, owner.threadId)
                return@launch
            }
        }
        // Still hidden, so it cannot come back into the reply bar this session;
        // the Drafts folder is where the user can remove it.
        status = trs("composer.status.couldNotDiscardDraft")
    }
}

private fun MeronMobileState.quickReplyEditorOwns(pending: PendingQuickReplySend): Boolean =
    selectedCoreThread?.backendThreadId() == pending.threadId &&
        quickReplyThreadId == pending.threadId &&
        quickReplyGeneration == pending.quickReplyGeneration
