package jp.nonbili.meron.ui

import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.input.key.key
import jp.nonbili.meron.shared.Addressing
import jp.nonbili.meron.shared.AttachmentReadParams
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.RssThreadParams
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.ThreadReadPage
import jp.nonbili.meron.shared.ThreadReadParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.attachmentToDraftAttachment
import jp.nonbili.meron.shared.bareAddress
import jp.nonbili.meron.shared.buildReplyRecipients
import jp.nonbili.meron.shared.decryptFailed
import jp.nonbili.meron.shared.detectSenderFromIdentity
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.forwardInlineImages
import jp.nonbili.meron.shared.forwardableAttachments
import jp.nonbili.meron.shared.forwardedHtmlQuote
import jp.nonbili.meron.shared.inlineImageToDraftAttachment
import jp.nonbili.meron.shared.newDraftMessageId
import jp.nonbili.meron.shared.notificationThreadId
import jp.nonbili.meron.shared.parseAccountListResponse
import jp.nonbili.meron.shared.parseAttachmentDataResponse
import jp.nonbili.meron.shared.parseThreadReadPage
import jp.nonbili.meron.shared.rewriteMediaRefsToCid
import jp.nonbili.meron.shared.sameRecipients
import jp.nonbili.meron.shared.splitAddressList
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.withDefaults
import jp.nonbili.meron.shared.withoutQuotedTail
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs

// The quote a saved reply was written with, rebuilt from the message it answers
// when that is loaded and the draft still ends in it unchanged. The draft's own
// HTML can't give it back: the reader serves it sanitized.

/** The loaded message a reply draft answers, if any. */
private fun MeronMobileState.draftParent(draft: MessageBody): MessageBody? {
    val parentId = draft.inReplyTo.normalizedComposeDraftId()
    if (parentId.isBlank()) return null
    return messages.firstOrNull { it.messageId.normalizedComposeDraftId() == parentId }
}

private suspend fun MeronMobileState.savedReplyQuote(
    draft: MessageBody,
    accountId: String,
): ReplyQuote? {
    val parent = draftParent(draft) ?: return null
    // Whole, or as a message chosen to answer is quoted.
    return listOf(parent, parent.withoutQuotedTail()).distinct().firstNotNullOfOrNull { quoted ->
        buildReplyQuote(quoted, accountId)?.takeIf { it.endsBody(draft.body) }
    }
}

internal fun MeronMobileState.openDraftCompose(
    message: MessageBody,
    thread: ThreadSummary,
    returnScreen: Screen = Screen.Mail,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // A draft whose body couldn't be fetched or decrypted would open blank yet
    // bound to the draft's id: Back would discard it as erased, a save replace
    // it, without the user ever seeing it.
    if (message.bodyMissing || message.crypto.decryptFailed()) {
        status = trs("compose.toast.couldNotOpenDraft")
        return
    }
    val generation = ++composeSessionGeneration
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                val copied =
                    forwardableAttachments(message).mapNotNull { attachment ->
                        val data = parseAttachmentDataResponse(client.readAttachment(AttachmentReadParams(attachment.key)))
                        data.takeIf { it.isNotBlank() }?.let { attachmentToDraftAttachment(attachment, it) }
                    }
                // A saved forward keeps its quoted HTML; without re-deriving it
                // here, reopening the draft would silently downgrade it to the
                // plain body on the next send. The reader rewrote the quote's
                // cid: refs to /media/ paths on the way in, so the inline images
                // have to be resolved again too.
                val quote = forwardedHtmlQuote(message.bodyHtml)
                val inlineImages =
                    if (quote.isBlank()) {
                        emptyList()
                    } else {
                        forwardInlineImages(message).mapNotNull { image ->
                            val data =
                                runCatching {
                                    parseAttachmentDataResponse(client.readAttachment(AttachmentReadParams(image.attachment.key)))
                                }.getOrNull()
                            data?.takeIf { it.isNotBlank() }?.let { image to it }
                        }
                    }
                val availableImages = inlineImages.map { it.first }
                val rewrittenQuote =
                    forwardInlineImages(message).fold(rewriteMediaRefsToCid(quote, availableImages)) { html, image ->
                        html.replace("/media/${image.attachment.key.trim()}", "")
                    }
                Triple(
                    copied,
                    rewrittenQuote,
                    inlineImages.map { (image, data) -> inlineImageToDraftAttachment(image, data) },
                )
            }
        }.mapCatching { restored ->
            restored to savedReplyQuote(message, thread.accountId)
        }.onSuccess { (restored, replyQuote) ->
            val (copiedAttachments, forwardHtml, inlineAttachments) = restored
            if (generation != composeSessionGeneration) return@onSuccess
            // Start from a clean composer: a draft opened after a reply would
            // otherwise inherit that reply's threading headers and be sent into
            // the wrong conversation. The draft's own headers are restored just
            // below — a reply draft has to keep threading where it belongs.
            clearComposeDraftState()
            // The sign switch is only set with encryption off: a plain draft
            // that carries it was switched off on purpose (signed only, or
            // plain), and isn't encrypted again by default.
            composeEncrypt =
                when {
                    message.crypto?.encrypted == true -> true
                    message.draftSign != null -> false
                    else -> null
                }
            composeSign = message.draftSign
            composeCryptoLocked = message.crypto?.encrypted == true
            // A reply draft to encrypted mail keeps the guard a fresh reply has:
            // switching encryption off asks, and leaves the quote out.
            composeReplyEncrypted = draftParent(message)?.crypto?.encrypted == true
            to = message.to
            cc = message.cc
            bcc = message.bcc
            replyTo = message.replyTo
            subject = message.subject
            body = message.body
            // A draft written earlier already carries whatever signature it was
            // written with, so the body stays unmanaged: a later change of From
            // must not rewrite part of it, nor append a second signature.
            composeSignature = null
            attachments = copiedAttachments
            composeForwardHtml = forwardHtml
            composeForwardInlineAttachments = inlineAttachments
            // A saved quoted reply folds its quote away again, rebuilt from the
            // message it answers, as long as the quote still ends it unchanged.
            replyQuote?.let { quote ->
                body = body.trim().removeSuffix(quote.text.trim()).trimEnd()
                composeFoldedQuote = quote
            }
            composeFromAccountId = thread.accountId
            // As it was saved, an alias included.
            composeFromEmail =
                coreAccounts
                    .firstOrNull { it.id == thread.accountId }
                    ?.let { detectSenderFromIdentity(message, it) }
                    .orEmpty()
            // A draft with no Message-ID of its own — imported, or written by
            // something that omitted the header — cannot be addressed on the
            // server: a discard would search for a header that isn't there. The
            // composer takes an id of its own and treats it as unsaved, so its
            // first save creates that draft properly instead of claiming one
            // that was never written.
            val openedDraftId = message.messageId.trim().trim('<', '>')
            composeDraftId = openedDraftId.ifBlank { newDraftMessageId(thread.accountId) }
            composeDraftSaved = openedDraftId.isNotBlank()
            composeDraftAccountId = thread.accountId
            composeInReplyTo = message.inReplyTo
            composeReferences = message.references
            composeForwards = message.draftForwards
            composeReturnScreen = returnScreen
            rememberComposeSeed()
            screen = Screen.Compose
            status = trs("mobile.status.draftReady")
            restoreUnsentDraftEdits()
        }.onFailure {
            if (generation != composeSessionGeneration) return@onFailure
            status = trsError("compose.toast.couldNotOpenDraft", it)
        }
    }
}

/** The conversations either side of the open one in the list it was opened
 *  from, as that list shows them: the newer one above it, then the older one
 *  below. */
internal fun MeronMobileState.threadBrowseNeighbors(): Pair<ThreadSummary?, ThreadSummary?> {
    val current = selectedCoreThread ?: return null to null
    val threads =
        when (val source = threadBrowseSource) {
            null -> {
                return null to null
            }

            ThreadBrowseSource.MailList -> {
                coreThreads
            }

            is ThreadBrowseSource.KanbanColumn -> {
                kanbanColumnVisibleThreads(
                    column = source.column,
                    threads = kanbanColumns[kanbanColumnKey(source.column)]?.threads.orEmpty(),
                    filter = kanbanFilter,
                    search = kanbanSearch,
                    searchScope = kanbanSearchScope,
                    attachmentsOnly = kanbanAttachmentsOnly,
                )
            }
        }
    val index = threads.indexOfFirst { it.id == current.id }
    if (index < 0) return null to null
    return threads.getOrNull(index - 1) to threads.getOrNull(index + 1)
}

/** Opens [thread], a neighbour of the open conversation in the same list,
 *  with what its preview already shows. The conversation left behind becomes a
 *  preview in turn, as it stood, for swiping back to. */
internal fun MeronMobileState.browseToThread(thread: ThreadSummary) {
    val source = threadBrowseSource
    selectedCoreThread?.let { current ->
        threadPreviews = threadPreviews + (current.id to ThreadPreview(ThreadReadPage(visibleThreadMessages(), messageCursor), current.dateEpochSeconds))
    }
    flushQuickReplyAutosave()
    readCoreThread(
        thread,
        sourceFolder = (source as? ThreadBrowseSource.KanbanColumn)?.column?.folderId ?: thread.folder,
        browseSource = source,
        initialPage = threadPreviews[thread.id]?.page,
    )
}

/** Reads [neighbors] ahead, the conversations beside the open one, so swiping
 *  shows them as they are rather than a spinner. Reading a thread marks nothing
 *  read. Previews of anything else are dropped. */
internal fun MeronMobileState.prefetchThreadPreviews(neighbors: List<ThreadSummary>) {
    if (!coreLoaded) return
    val wanted = neighbors.associateBy { it.id }
    threadPreviews = threadPreviews.filterKeys { it in wanted }
    for (thread in neighbors) {
        if (threadPreviews[thread.id]?.stamp == thread.dateEpochSeconds) continue
        if (!threadPreviewReads.add(thread.id)) continue
        scope.launch {
            runCatching { readFirstThreadPage(thread) }
                .onSuccess { page ->
                    // Still beside the open one, and not opened meanwhile.
                    val neighbors = threadBrowseNeighbors()
                    if (thread.id == neighbors.first?.id || thread.id == neighbors.second?.id) {
                        threadPreviews = threadPreviews + (thread.id to ThreadPreview(page, thread.dateEpochSeconds))
                    }
                }.onFailure { Log.w("Mail", "thread preview read failed", it) }
            threadPreviewReads.remove(thread.id)
        }
    }
}

private suspend fun MeronMobileState.readFirstThreadPage(thread: ThreadSummary): ThreadReadPage {
    val backendThreadId = thread.backendThreadId()
    val response =
        withContext(ioDispatcher) {
            val client = MobileMailCommandClient(core)
            if (threadIdIsRss(backendThreadId)) {
                client.readRssThread(RssThreadParams(threadId = backendThreadId))
            } else {
                withManagedGoogleAuth(client, thread.accountId) {
                    client.readThread(ThreadReadParams(threadId = backendThreadId))
                }
            }
        }
    return parseThreadReadPage(response)
}

/** Whether [thread] is muted, as reading it says: one opened from a
 *  notification or a task has no list row to say so. */
private fun MeronMobileState.noteThreadMuted(
    thread: ThreadSummary,
    page: ThreadReadPage,
) {
    val open = selectedCoreThread ?: return
    if (open.id == thread.id && page.messages.isNotEmpty() && open.muted != page.muted) selectedCoreThread = open.copy(muted = page.muted)
}

internal fun draftThreadShouldOpenConversation(messages: List<MessageBody>): Boolean =
    messages.any { it.folderId.isNotBlank() && !folderIsDrafts(it.folderId) } ||
        messages.any { folderIsDrafts(it.folderId) && (it.references.isNotBlank() || it.inReplyTo.isNotBlank()) }

internal fun MeronMobileState.readCoreThread(
    thread: ThreadSummary,
    sourceFolder: String = thread.folder,
    browseSource: ThreadBrowseSource? = null,
    // What is already on screen for it, when swiped over from beside it.
    initialPage: ThreadReadPage? = null,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // A picker for another conversation, its folders loaded while this one was
    // on its way, would sit over this one but move the other.
    if (selectedMailMoveThreads.any { it.id != thread.id }) selectedMailMoveThreads = emptyList()
    if (selectedMailCopyThreads.any { it.id != thread.id }) selectedMailCopyThreads = emptyList()
    val backendThreadId = thread.backendThreadId()
    val readToken = activeThreadReadToken + 1
    activeThreadReadToken = readToken
    val returnScreen =
        when (screen) {
            Screen.Kanban, Screen.Contacts, Screen.Person -> screen

            // Swiped over from the conversation beside it: back still leads
            // to the list it was opened from.
            Screen.Thread -> previousTopScreen

            else -> Screen.Mail
        }
    // The core's role is for the thread's own folder. Opened under a Kanban
    // column pointed elsewhere, it is read, and deleted, there instead. A
    // unified column's folder is a role ("trash"), no mailbox of this account,
    // so the thread keeps its own.
    val unifiedColumn = (browseSource as? ThreadBrowseSource.KanbanColumn)?.column?.accountId == UNIFIED_ACCOUNT_ID
    val opensElsewhere = !unifiedColumn && sourceFolder.isNotBlank() && sourceFolder != thread.folder
    val sourceRole = if (opensElsewhere) cachedFolderRole(thread.accountId, sourceFolder) else thread.folderRole
    val readsDraftThread =
        !threadIdIsRss(backendThreadId) && (thread.folderRole == "drafts" || sourceRole == "drafts")
    val selectedThread = if (opensElsewhere) thread.copy(folder = sourceFolder, folderRole = sourceRole) else thread
    selectedCoreThread = selectedThread
    threadBrowseSource = browseSource
    messages = initialPage?.messages.orEmpty()
    messageCursor = initialPage?.nextCursor.orEmpty()
    loadingMoreMessages = false
    previousTopScreen = returnScreen
    if (quickReplyThreadId != backendThreadId) {
        ++quickReplyGeneration
        quickReplyAutosaveJob?.cancel()
        quickReplyAttachments = emptyList()
        quickReplyFailure = ""
        quickReplyDraftId = ""
        quickReplyDraftSaved = false
        quickReplyInReplyTo = ""
        quickReplyReferences = ""
        quickReplyFrom = ""
        quickReplyThreadId = backendThreadId
        quickReplyUnsentKept = false
        clearQuickReplyText()
    }
    if (!readsDraftThread) {
        screen = Screen.Thread
    }
    // Nothing is marked read on open: messages are marked incrementally as the
    // user scrolls past them (see the scroll-driven marking in ThreadUi),
    // mirroring desktop.

    // A draft standing on its own opens in the editor; one that answers a
    // conversation opens with it. True when it went to the editor.
    fun routeDraftThread(loaded: List<MessageBody>): Boolean {
        if (!readsDraftThread) return false
        if (draftThreadShouldOpenConversation(loaded)) {
            screen = Screen.Thread
            return false
        }
        val draftMessage = loaded.lastOrNull { message -> folderIsDrafts(message.folderId) } ?: loaded.lastOrNull()
        draftMessage?.let { message -> openDraftCompose(message, selectedThread, returnScreen = returnScreen) }
        return draftMessage != null
    }
    if (initialPage != null) {
        if (routeDraftThread(initialPage.messages)) return
        // Swiped over to: what its preview shows is on screen already, older
        // pages it had loaded included. Refresh it in place as a reload does,
        // which keeps those pages and their cursor, rather than replacing it
        // with the newest page alone.
        scope.launch {
            runCatching { reloadCurrentThreadMessages() }
                .onSuccess {
                    if (activeThreadReadToken == readToken) {
                        hydrateQuickReplyFromTailDraft(backendThreadId, messages)
                        restoreUnsentReply(backendThreadId)
                    }
                }.onFailure {
                    if (activeThreadReadToken != readToken) return@onFailure
                    status = trsError("mobile.status.openMessageFailed", it)
                }
        }
        return
    }
    scope.launch {
        runCatching {
            readFirstThreadPage(selectedThread)
        }.onSuccess { page ->
            // Drop any superseded read, including an older request for this
            // same conversation after the user backed out and reopened it.
            if (activeThreadReadToken != readToken || selectedCoreThread?.backendThreadId() != backendThreadId) {
                return@onSuccess
            }
            messages = mergeLocalSendMessages(messages, page.messages)
            messageCursor = page.nextCursor
            noteThreadMuted(thread, page)
            hydrateQuickReplyFromTailDraft(backendThreadId, messages)
            if (!routeDraftThread(page.messages)) restoreUnsentReply(backendThreadId)
        }.onFailure {
            if (activeThreadReadToken != readToken) return@onFailure
            status = trsError("mobile.status.openMessageFailed", it)
        }
    }
}

/** Whether the bar's reply to [answered] goes to just the people [draft] does. */
private fun MeronMobileState.quickReplyWouldAddress(
    answered: MessageBody,
    draft: MessageBody,
): Boolean {
    val recipients = buildReplyRecipients(answered)
    val defaults = coreAccounts.firstOrNull { it.id == quickReplyAccountId() }?.composeDefaults
    val (expected, _) = Addressing(to = recipients.to, cc = recipients.cc).withDefaults(defaults)
    return sameRecipients(draft.to, expected.to) &&
        sameRecipients(draft.cc, expected.cc) &&
        sameRecipients(draft.bcc, expected.bcc) &&
        sameRecipients(draft.replyTo, expected.replyTo)
}

// Pre-fills the quick-reply bar from an already-saved draft reply sitting at
// the tail of the conversation, so the user can continue and send it inline
// instead of being forced into the full editor. No-op when the tail message
// isn't a draft, or is already the one loaded (e.g. re-entrant calls from
// loadMoreThreadMessages).
internal fun MeronMobileState.hydrateQuickReplyFromTailDraft(
    threadBackendId: String,
    mergedMessages: List<MessageBody>,
) {
    if (quickReplyThreadId != threadBackendId) return
    // No bar to fill: the conversation-footer setting put buttons, or nothing, there.
    if (conversationFooter != ConversationFooter.Reply) return
    val tail = mergedMessages.lastOrNull() ?: return
    if (!folderIsDrafts(tail.folderId)) return
    val normalizedTailId = tail.messageId.normalizedComposeDraftId()
    // A draft a send already consumed, whose discard has not come back yet: it
    // holds the text we just sent, not a reply left unfinished.
    if (normalizedTailId.isNotBlank() && normalizedTailId in quickReplyConsumedDraftIds) return
    // A send still out for this conversation owns whatever draft sits at the
    // tail — the copy it is about to discard, or the one its autosave was
    // mid-write on when the click cancelled it. The bar empties on the click
    // now, so a full bar no longer stands guard over that window.
    if (quickReplySendInFlight && quickReplySendThreadId == threadBackendId) return
    if (quickReplyDraftId.isNotBlank() && quickReplyDraftId.normalizedComposeDraftId() == normalizedTailId) return
    // Only a draft we can address on the server. A row synced from its envelope
    // carries no Message-ID yet — and no body either — so taking it would put an
    // empty bar in front of the user calling itself their saved draft, under an
    // id that names nothing: the next save would append a second copy and leave
    // this one stranded. Reading the thread back-fills the header.
    val tailDraftId = tail.messageId.trim().trim('<', '>')
    if (tailDraftId.isBlank()) return
    // Nor one whose body couldn't be fetched or decrypted: the bar would show
    // empty while holding the draft's id, so a keystroke's autosave would
    // replace it, or Back would discard it, without the user ever seeing it.
    if (tail.bodyMissing || tail.crypto.decryptFailed()) return
    // Nor one addressed otherwise than the bar would. Its saves take the
    // recipients from the message answered and the account's defaults, so
    // leaving the thread would quietly rewrite the draft, unseen: drop someone
    // added in the full composer, or bring back a default removed there. Edit
    // on the draft opens it there.
    val chosen = savedReplyTarget(tail, mergedMessages)
    val answered = chosen?.message ?: quickReplyParent(messages = mergedMessages) ?: return
    if (!quickReplyWouldAddress(answered, tail)) return
    // Nor a forward: saved from the bar it would become a reply, and lose the
    // message it forwards.
    if (tail.draftForwards != null) return
    // Only into a bar that is free. Hydration fills an empty reply from a saved
    // draft; it is not entitled to replace a reply the user began before this
    // read came back, nor to drop the id that reply is already saved under.
    if (!quickReplyIsBlank() || quickReplyDraftId.isNotBlank() || quickReplyTarget != null) return
    // A voice note being recorded is a reply begun, too.
    if (voiceNotes?.recording == true) return
    ++quickReplyGeneration
    quickReplyDraftId = tailDraftId
    quickReplyLoadedAttachments = emptyList()
    quickReplyTarget = chosen?.message
    if (chosen == null) {
        loadQuickReplyDraftText(tail.body, tailDraftId, tail.bodyQuoteStart)
    } else {
        // Its quote shows as the message above the box, not as text in it.
        loadQuickReplyDraftText(chosen.text, tailDraftId, tail.bodyQuoteStart?.takeIf { it < chosen.text.length })
    }
    quickReplyDraftSaved = true
    quickReplyInReplyTo = tail.inReplyTo
    quickReplyReferences = tail.references
    quickReplyFrom = tail.fromAddr
    quickReplyFailure = ""
    if (!tail.hasAttachments) {
        quickReplyAttachments = emptyList()
        return
    }
    val load =
        scope.async {
            runCatching {
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    forwardableAttachments(tail).map { attachment ->
                        val data = parseAttachmentDataResponse(client.readAttachment(AttachmentReadParams(attachment.key)))
                        check(data.isNotBlank()) { "attachment unavailable" }
                        attachmentToDraftAttachment(attachment, data)
                    }
                }
            }.getOrNull()
        }
    quickReplyAttachmentsLoad = load
    scope.launch {
        val copied = load.await()
        // The bar has moved on, or loaded the draft again.
        if (quickReplyAttachmentsLoad !== load) return@launch
        quickReplyAttachmentsLoad = null
        if (copied == null) {
            releaseQuickReplyDraft()
            return@launch
        }
        // Any picked while these loaded stay.
        quickReplyLoadedAttachments = copied
        quickReplyAttachments = copied + quickReplyAttachments
        ++quickReplyGeneration
    }
}

/**
 * Let go of a draft whose attachments can't be read: saved or sent from the bar
 * it would lose them. It shows as a bubble of its own again, to be opened from
 * there; what was written meanwhile stays, as a new reply.
 */
internal fun MeronMobileState.releaseQuickReplyDraft() {
    ++quickReplyGeneration
    quickReplyDraftId = ""
    quickReplyDraftSaved = false
    quickReplyInReplyTo = ""
    quickReplyReferences = ""
    if (quickReplyBody == quickReplyLoadedText) clearQuickReplyText()
    if (!quickReplyIsBlank()) autoSaveQuickReplyDraft()
    status = trs("chat.messageLoadFailed")
}

internal fun ThreadSummary.backendThreadId(): String = threadId.ifBlank { id }

/** Item keys are present only when a starred RSS row represents one article. */
internal fun ThreadSummary.rssItemKeys(): List<String> = listOf(id).takeIf { threadIdIsRss(backendThreadId()) && threadId.isNotBlank() && threadId != id }.orEmpty()

// Re-read the currently open thread and replace its message list with the
// canonical copy from the core. Used after sending a quick reply so the stored
// sent message replaces the optimistic one. Runs on ioDispatcher; guards against
// the user having switched threads while the read was in flight.
internal suspend fun MeronMobileState.reloadCurrentThreadMessages(reportOlderPageFailure: Boolean = false) {
    val thread = selectedCoreThread ?: return
    if (!coreLoaded) return
    val generation = ++threadRefreshGeneration
    val boundary = oldestServerMessage(messages)

    suspend fun readPage(before: String?): ThreadReadPage =
        withContext(ioDispatcher) {
            val client = MobileMailCommandClient(core)
            parseThreadReadPage(
                if (threadIdIsRss(thread.id)) {
                    client.readRssThread(RssThreadParams(threadId = thread.id, beforeCursor = before))
                } else {
                    withManagedGoogleAuth(client, thread.accountId) {
                        client.readThread(ThreadReadParams(threadId = thread.id, beforeCursor = before))
                    }
                },
            )
        }
    var page = readPage(null)
    var loaded = page.messages
    // The newest page is shown as soon as it is read. Older pages the user
    // scrolled back to are then re-read one at a time: replacing the list with
    // the newest page alone would drop them from under the reader, and waiting
    // on all of them would hold a new message back behind a slow download.
    while (true) {
        // A newer refresh has already written fresher pages than these.
        if (selectedCoreThread?.id != thread.id || threadRefreshApplied > generation) return
        threadRefreshApplied = generation
        // Until a page is re-read its messages stay as they were, and so does
        // the cursor that continues from them. That covers a load-more landing
        // meanwhile too: its pages reach further back than this refresh.
        val wholeThread = page.nextCursor.isBlank()
        val older = if (wholeThread) emptyList() else messagesOlderThan(messages, loaded)
        messages = mergeLocalSendMessages(messages, older + loaded)
        if (older.isEmpty()) messageCursor = page.nextCursor
        noteThreadMuted(thread, page)
        if (wholeThread || page.messages.isEmpty() || refreshReachedBoundary(loaded, boundary)) return
        // An older page that cannot be read keeps what it showed before; the
        // newer pages above are already refreshed. Only a caller with somewhere
        // to say so hears about it.
        page =
            try {
                readPage(page.nextCursor)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (reportOlderPageFailure) throw e
                return
            }
        val known = loaded.map { it.id }.toSet()
        loaded = (page.messages.filterNot { it.id in known } + loaded).sortedBy { it.dateEpochSeconds }
    }
}

// The messages on screen that sit further back than a refresh has read so
// far: everything ahead of the first one it did read.
internal fun messagesOlderThan(
    current: List<MessageBody>,
    loaded: List<MessageBody>,
): List<MessageBody> {
    val oldest = loaded.firstOrNull() ?: return emptyList()
    val loadedIds = loaded.map { it.id }.toSet()
    // A row the core has since collapsed into its copy in another folder was
    // read again under that copy's id.
    val loadedMessageIds = loaded.mapNotNull { it.messageId.normalizedMessageId().takeIf(String::isNotBlank) }.toSet()
    val at = current.indexOfFirst { it.id in loadedIds }
    val older =
        if (at >= 0) {
            // Not one the refresh passed over: that was deleted meanwhile.
            current.take(at).filter { it.dateEpochSeconds <= oldest.dateEpochSeconds }
        } else {
            current.filter { it.dateEpochSeconds < oldest.dateEpochSeconds }
        }
    return older.filter { isServerMessage(it) && it.messageId.normalizedMessageId() !in loadedMessageIds }
}

private fun isServerMessage(message: MessageBody): Boolean = !message.id.startsWith("local-send-") && !message.id.startsWith("local-draft-")

// The oldest message that came from the core: how far back the reader has
// paged. Optimistic sends and local drafts are not on any page.
internal fun oldestServerMessage(messages: List<MessageBody>): MessageBody? = messages.firstOrNull(::isServerMessage)

// Whether a refresh has re-read as far back as `boundary`. By identity, since
// one timestamp can span pages: its own id, or its Message-ID when the core
// has since collapsed it into its copy in another folder. A strictly older
// message covers a boundary that was deleted and will never come back.
internal fun refreshReachedBoundary(
    loaded: List<MessageBody>,
    boundary: MessageBody?,
): Boolean {
    if (boundary == null) return true
    val messageId = boundary.messageId.normalizedMessageId()
    return loaded.any {
        it.id == boundary.id ||
            it.dateEpochSeconds < boundary.dateEpochSeconds ||
            (messageId.isNotBlank() && it.messageId.normalizedMessageId() == messageId)
    }
}

// Retry loading bodies for the open thread. Re-reading is enough: the core
// re-attempts the on-demand IMAP fetch for any message without a cached body.
internal fun MeronMobileState.retryOpenThreadLoad() {
    scope.launch {
        runCatching { reloadCurrentThreadMessages(reportOlderPageFailure = true) }
            .onFailure { status = trsError("mobile.status.openMessageFailed", it) }
    }
}

/** The key a bubble keeps its state under (whether its long body and quote
 *  are open) when the server's copy of a sent reply takes its place under a new
 *  id. The desktop does the same (messageRenderKey). */
internal object SentCopyKeys {
    private val keys = mutableMapOf<String, String>()

    fun record(
        copyId: String,
        localId: String,
    ) {
        if (copyId != localId) keys[copyId] = keyFor(localId)
    }

    fun keyFor(id: String): String = keys[id] ?: id
}

internal fun mergeLocalSendMessages(
    current: List<MessageBody>,
    refreshed: List<MessageBody>,
): List<MessageBody> {
    val refreshedIds = refreshed.map { it.id }.toSet()
    val refreshedByMessageId =
        refreshed
            .mapNotNull { message ->
                message.messageId
                    .normalizedMessageId()
                    .takeIf(String::isNotBlank)
                    ?.let { it to message.id }
            }.toMap()
    val unresolved =
        current.filter { message ->
            val localSend = message.id.startsWith("local-send-")
            val localDraft = message.id.startsWith("local-draft-")
            if (!localSend && !localDraft && message.sendStatus == SendStatus.None) return@filter false
            if (message.id in refreshedIds) return@filter false
            val messageId = message.messageId.normalizedMessageId()
            val copy = refreshedByMessageId[messageId]
            if (messageId.isNotBlank() && copy != null) SentCopyKeys.record(copy, message.id)
            messageId.isBlank() || copy == null
        }
    // Fallback candidates: outgoing, non-draft rows this read newly revealed. A
    // message we were already showing before the send cannot be its server
    // copy, and a draft — even one holding this very reply — is not a sent copy.
    val knownIds = current.map { it.id }.toSet()
    val candidates = refreshed.filter { it.outgoing && it.id !in knownIds && !folderIsDrafts(it.folderId) }
    val paired = pairLocalSendsWithServerCopies(unresolved.filter { it.id.startsWith("local-send-") }, candidates)
    for ((localId, copyId) in paired) SentCopyKeys.record(copyId, localId)
    val local = unresolved.filter { it.id !in paired }
    if (local.isEmpty()) return refreshed
    return (refreshed + local).sortedBy { it.dateEpochSeconds }
}

// How far the server's Date header may sit from the moment we rendered the
// bubble and still be the same message — enough for a slow submission plus
// modest clock skew, short enough not to swallow a genuinely later reply.
private const val SENT_COPY_MATCH_WINDOW_SECONDS = 600L

// Match optimistic bubbles to the server's copies of them when the Message-ID
// we generated did not come back. Proton Bridge replaces that id with one of
// its own (`@protonmail.internalid`), so identity has to come from the
// envelope: same sender, same subject, same recipients, and a send time close
// to when we rendered the bubble.
//
// Two replies into one thread share every one of those fields, so pairing is
// decided globally rather than by first match: every plausible pair is ranked
// by whether the content matches and then by how far apart the two times are,
// and pairs are taken best-first. That keeps a copy arriving out of order from
// claiming the wrong bubble — which would hide one reply and show the other
// twice — while still settling on time alone when a server reflows the body it
// stored and no content match exists.
//
// Returns each bubble that found a copy, by id, with the copy's id.
private fun pairLocalSendsWithServerCopies(
    locals: List<MessageBody>,
    candidates: List<MessageBody>,
): Map<String, String> {
    val ranked =
        locals
            .flatMap { local ->
                candidates
                    .filter { candidate -> isPlausibleSentCopy(local, candidate) }
                    .map { candidate ->
                        Triple(
                            local.id to candidate.id,
                            if (local.contentSignature() == candidate.contentSignature()) 0 else 1,
                            abs(candidate.dateEpochSeconds - local.dateEpochSeconds),
                        )
                    }
            }.sortedWith(compareBy({ it.second }, { it.third }))

    val pairedLocals = mutableMapOf<String, String>()
    val claimed = mutableSetOf<String>()
    for ((pair, _, _) in ranked) {
        val (localId, candidateId) = pair
        if (localId in pairedLocals || candidateId in claimed) continue
        pairedLocals[localId] = candidateId
        claimed += candidateId
    }
    return pairedLocals
}

// The envelope test every pair must clear before ranking.
private fun isPlausibleSentCopy(
    local: MessageBody,
    candidate: MessageBody,
): Boolean {
    if (bareAddress(candidate.fromAddr).lowercase() != bareAddress(local.fromAddr).lowercase()) return false
    if (candidate.subject.trim() != local.subject.trim()) return false
    if (candidate.recipientKey() != local.recipientKey()) return false
    return abs(candidate.dateEpochSeconds - local.dateEpochSeconds) <= SENT_COPY_MATCH_WINDOW_SECONDS
}

// What distinguishes two replies that share an envelope: what they say and what
// they carry. Whitespace-insensitive, since a server may rewrap the body it
// stored — a mismatch demotes a pair rather than rejecting it.
private fun MessageBody.contentSignature(): String {
    val normalizedBody =
        body
            .split(whitespaceRun)
            .filter { it.isNotBlank() }
            .joinToString(" ")
            .lowercase()
    val files = attachments.map { it.filename.trim().lowercase() }.sorted().joinToString("|")
    return "$files\u0000$normalizedBody"
}

private val whitespaceRun = Regex("\\s+")

// Order-independent set of the bare To/Cc addresses, for envelope comparison.
private fun MessageBody.recipientKey(): String =
    (splitAddressList(to) + splitAddressList(cc))
        .map { bareAddress(it).lowercase() }
        .filter { it.isNotBlank() }
        .sorted()
        .joinToString(",")

private fun String.normalizedMessageId(): String = trim().trim('<', '>').lowercase()

// Re-read the open thread on a push/sync event so live IDLE updates (new mail,
// or our own sent copy) appear in the conversation, not just the thread list.
// Mirrors desktop's refreshOpenThread: skip when the event is for a different
// account than the open thread (it may differ from the selected mailbox account
// in unified / kanban / starred views).
internal suspend fun MeronMobileState.refreshOpenThreadFor(eventAccount: String) {
    val open = selectedCoreThread ?: return
    if (eventAccount.isNotBlank() && open.accountId.isNotBlank() && open.accountId != eventAccount) {
        return
    }
    runCatching { reloadCurrentThreadMessages() }
}

/** Opens the conversation a tapped notification names, layered over whatever
 *  the user was looking at: the mailbox behind it keeps its account, folder,
 *  search and filter, so backing out returns to the Mail or Kanban view the tap
 *  interrupted rather than to the notification's own folder. The thread is
 *  opened directly by composite id without searching the mailbox. */
internal fun MeronMobileState.openNotificationThread(target: NotificationThreadTarget) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    // A picker left open would sit over this conversation but move another.
    selectedMailMoveThreads = emptyList()
    selectedMailCopyThreads = emptyList()
    if (target.chatId != 0L) {
        selectedCoreThread = null
        chatOpenedFrom = null
        chats.open(ChatRef(target.accountId, target.chatId))
        screen = Screen.Chats
        return
    }
    if (target.threadKey.isBlank()) {
        openNotificationMailbox(target)
        return
    }
    openLinkedThread(notificationThreadId(target.accountId, target.folder, target.threadKey), target.accountId) { thread ->
        if (target.move) askWhereToMoveOpenThread(thread)
    }
}

/** Shows the folder picker over [thread], just opened. On a cold start the
 *  conversation can be there before the accounts whose folders it lists. */
private fun MeronMobileState.askWhereToMoveOpenThread(thread: ThreadSummary) {
    scope.launch {
        snapshotFlow { initialAccountsLoaded }.first { it }
        ensureThreadActionFolders(thread, includeAllMailAccounts = true) {
            // Left or swiped away from while the folders loaded: nothing to ask.
            // Back leaves the conversation selected, so the screen counts too.
            if (screen == Screen.Thread && selectedCoreThread?.id == thread.id) selectedMailMoveThreads = listOf(thread)
        }
    }
}

/** A group summary names an account and folder but no conversation, so this one
 *  does navigate the mailbox. Hiding an account from the side nav only drops it
 *  from the drawer list; its mail is still reachable, including from here. */
private fun MeronMobileState.openNotificationMailbox(target: NotificationThreadTarget) {
    mailSearch = ""
    mailFilter = FilterMode.All
    mailAttachmentsOnly = false
    selectedCoreAccountId = target.accountId
    selectedCoreFolder = target.folder
    syncing = true
    scope.launchThreadListRead(threadRemovalGuard) { read ->
        val folderReadVersion = folderReadGuard.version
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                val accounts =
                    coreAccounts.takeIf { accounts -> accounts.any { it.id == target.accountId } }
                        ?: parseAccountListResponse(client.listAccounts())
                val account =
                    accounts.firstOrNull { it.id == target.accountId }
                        ?: error("Account not found: ${target.accountId}")
                val result =
                    loadAccountInbox(
                        client = client,
                        account = account,
                        requestedFolder = target.folder,
                        query = "",
                        filter = FilterMode.All,
                        syncFirst = false,
                    )
                accounts to result
            }
        }.onSuccess { (accounts, result) ->
            if (coreAccounts.isEmpty()) {
                coreAccounts = accounts
            }
            coreFolders = reconcileFolderUnread(result.folders, folderReadVersion)
            if (result.folders.isNotEmpty()) {
                foldersByAccount = foldersByAccount + reconcileFolderUnread(result.folders, folderReadVersion).groupBy { it.accountId }
            }
            selectedCoreFolder = result.folder
            coreThreads = withLocalDraftFlags(read.filter(result.threads))
            visibleMailboxKey = mailboxCacheKey(target.accountId, result.folder, "", FilterMode.All)
            mailboxCursor = result.nextCursor
            mailboxAccountCursors = result.accountCursors
            mailboxPageDepth = MAILBOX_PAGE_SIZE
            syncing = false
            initialThreadsLoaded = true
            selectedMailThreadIds = emptySet()
            // Loading the mailbox is not enough on its own: nothing else on this
            // path moves the app off the screen it was on, so the tap would land
            // behind Settings, Kanban, Compose, or a thread left open.
            selectedCoreThread = null
            previousTopScreen = Screen.Mail
            screen = Screen.Mail
        }.onFailure {
            syncing = false
            status = trsError("compose.toast.couldNotOpenNotificationThread", it)
        }
    }
}

internal fun MeronMobileState.loadMoreThreadMessages() {
    val thread = selectedCoreThread ?: return
    if (!coreLoaded || messageCursor.isBlank() || loadingMoreMessages) return
    val cursor = messageCursor
    loadingMoreMessages = true
    scope.launch {
        runCatching {
            withContext(ioDispatcher) {
                val client = MobileMailCommandClient(core)
                if (threadIdIsRss(thread.id)) {
                    client.readRssThread(RssThreadParams(threadId = thread.id, beforeCursor = cursor))
                } else {
                    withManagedGoogleAuth(client, thread.accountId) {
                        client.readThread(ThreadReadParams(threadId = thread.id, beforeCursor = cursor))
                    }
                }
            }
        }.onSuccess {
            val page = parseThreadReadPage(it)
            val existingIds = messages.map { message -> message.id }.toSet()
            val older = page.messages.filterNot { message -> message.id in existingIds }
            messages = (older + messages).sortedBy { message -> message.dateEpochSeconds }
            messageCursor = page.nextCursor
            loadingMoreMessages = false
            if (older.isEmpty()) status = trs("mobile.status.noOlderMessagesInThread")
        }.onFailure {
            loadingMoreMessages = false
            status = trsError("mobile.status.loadOlderMessagesFailed", it)
        }
    }
}

// Fetch a separate snapshot: printing must not change scroll position or the
// open conversation, and must include messages outside the currently loaded page.
internal suspend fun MeronMobileState.loadThreadForPrinting(): List<MessageBody> {
    val thread = checkNotNull(selectedCoreThread)
    check(coreLoaded)
    val threadId = thread.backendThreadId()
    return withContext(ioDispatcher) {
        val client = MobileMailCommandClient(core)
        loadPrintThread { cursor ->
            parseThreadReadPage(
                withManagedGoogleAuth(client, thread.accountId) {
                    client.readThread(ThreadReadParams(threadId = threadId, forPrint = true, beforeCursor = cursor))
                },
            )
        }
    }
}
