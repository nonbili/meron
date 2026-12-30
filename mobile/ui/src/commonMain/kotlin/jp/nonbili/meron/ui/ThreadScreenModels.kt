package jp.nonbili.meron.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.graphics.ImageBitmap
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.RemoteContentPolicy
import jp.nonbili.meron.shared.ReplyRecipients
import jp.nonbili.meron.shared.RssFeedSettings
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.ThreadGalleryImage
import jp.nonbili.meron.shared.ThreadMediaItem
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.attachmentMediaRef
import jp.nonbili.meron.shared.buildThreadGalleryImages
import jp.nonbili.meron.shared.buildThreadMediaItems
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.normalizeSenderAddr
import jp.nonbili.meron.shared.threadIdIsAllFeeds
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// What the conversation screen is given, gathered by what it is for: its
// parameters once ran to ninety, and the function past what the Kotlin
// compiler could analyse in memory.

/**
 * What a message in the conversation can do, the same for its row, bubble,
 * pinned header and reader. The last three are ThreadScreen's own, which it
 * fills in: they depend on what the reader revealed and the gallery holds.
 */
internal data class ThreadMessageActions(
    val onForward: (MessageBody) -> Unit,
    val onReplyToMessage: (MessageBody) -> Unit,
    val onReplyAllToMessage: (MessageBody) -> Unit,
    val canReplyAllToMessage: (MessageBody) -> Boolean,
    val onEditAsNew: (MessageBody) -> Unit,
    val onOpenDraft: (MessageBody) -> Unit,
    val onToggleRead: (MessageBody) -> Unit,
    val onToggleStarred: (MessageBody) -> Unit,
    val onDelete: (MessageBody) -> Unit,
    val onOpenAttachment: (MessageAttachment) -> Unit,
    val onSaveAttachment: (MessageAttachment) -> Unit,
    val onShareImageAttachment: (MessageAttachment) -> Unit,
    val onCopyImageAttachment: (MessageAttachment) -> Unit,
    val loadImageAttachment: suspend (MessageAttachment) -> ImageBitmap?,
    val onCopyMessageText: (String, String) -> Unit,
    val onComposeTo: (String) -> Unit,
    val onRetryLoad: () -> Unit,
    val onRespondToInvite: (MessageBody, String) -> Unit,
    val onRemoveInviteEvent: (MessageBody) -> Unit,
    val onAddInviteToCalendar: (MessageBody) -> Unit,
    /** How a message's remote content may load, and how to let it. */
    val remoteContentFor: (MessageBody) -> MessageRemoteContent = { MessageRemoteContent(allowRemote = false) },
    val onOpenImageAttachment: (MessageAttachment) -> Unit = {},
    val onOpenHtmlImage: (src: String, message: MessageBody) -> Unit = { _, _ -> },
)

/** The quick reply at the foot of the conversation, and its reply-all. */
internal class QuickReplyBar(
    val body: String,
    val onChange: (String) -> Unit,
    val attachments: List<DraftAttachment>,
    val failure: String,
    /** The message the user chose to answer; null when the reply answers the conversation. */
    val replyingTo: ReplyingTo?,
    val hasContent: Boolean,
    val sending: Boolean,
    val sendShortcutMode: SendShortcutMode,
    /** Null when the replying account sends no signature. */
    val signature: ReplySignature?,
    val onAttach: () -> Unit,
    /** Null on a page beside the open one, or without a microphone. */
    val voiceNote: VoiceNoteInput?,
    val onRemoveAttachment: (DraftAttachment) -> Unit,
    val onOpenFullEditor: () -> Unit,
    val onSend: () -> Unit,
    /** Schedules the reply for a time in epoch seconds; null where nothing would send it then. */
    val onSchedule: ((Long) -> Unit)?,
    val onRetry: () -> Unit,
    val fromIdentities: List<SendIdentity>,
    val recipients: ReplyRecipients,
    val selectedFrom: SendIdentity?,
    val onSelectFrom: (SendIdentity) -> Unit,
    /** Hidden when the reply target has no other recipients. */
    val canReplyAll: Boolean,
    val onReplyAll: () -> Unit,
)

/** Where the thread can be moved or copied, and doing it. */
internal class ThreadTransfers(
    val moveFolders: List<FolderSummary>,
    val copyFolders: List<FolderSummary>,
    val accounts: List<AccountSummary>,
    val recent: List<RecentThreadTransferItem>,
    val loadFolders: () -> Unit,
    val loadRecent: suspend () -> Unit,
    val onMove: (FolderSummary) -> Unit,
    val onCopy: (FolderSummary) -> Unit,
    /** Ask for a new folder in the given account, then move or copy there. */
    val onMoveToNewFolder: (accountId: String) -> Unit,
    val onCopyToNewFolder: (accountId: String) -> Unit,
)

/** A feed's own actions: naming it, filing it, and moving it. */
internal class ThreadFeedActions(
    /** Names the feed in the list. */
    val onRename: (String) -> Unit,
    val loadSettings: suspend () -> RssFeedSettings,
    val saveSettings: suspend (RssFeedSettings) -> Unit,
    /** The account's article limit, which the feed follows unless it sets its own. */
    val accountRetention: Long,
    /** Files the feed under a folder (blank for none). */
    val onSetFolder: (String) -> Unit,
    /** The feed account's folders, offered when filing the feed. */
    val folders: List<String>,
    /** "Move to"; null where it has nowhere to go. */
    val move: FeedMove?,
    /** Reads the RSS accounts' folders, for [move] and the folder picker. */
    val onLoadFolders: () -> Unit,
)

/** What the top bar's actions do. */
internal class ThreadToolbarCallbacks(
    val onArchive: () -> Unit,
    val onDelete: () -> Unit,
    val onToggleStar: () -> Unit,
    val onMarkAsSpam: (() -> Unit)?,
    /** Null for a feed, which is muted with its account. */
    val onToggleMute: (() -> Unit)?,
    /** Null for a feed, which has no tags. */
    val onTags: (() -> Unit)?,
    /** Null when Tasks is switched off, which hides the action entirely. */
    val onAddToTasks: (() -> Unit)?,
    /** The same from the ⋯ menu, which asks for the list or a reminder first. */
    val onAskToTasks: (() -> Unit)? = null,
    /** A long press on the button: the list to use, or when to be reminded. */
    val onTasksMenu: (() -> Unit)? = null,
    /** The conversation has an open task: Tasks is lit, and completes it. */
    val taskOpen: Boolean = false,
    /** Its task was just completed from the button, which shows a tick. */
    val taskJustDone: Boolean = false,
    val loadPrintMessages: suspend () -> List<MessageBody>,
    val onPrintError: (String) -> Unit,
)

/** The bar's actions: which ones the open conversation offers, and what each
 *  does, whether it is pinned to the bar or left in the ⋯ menu. */
internal class ThreadToolbar(
    private val ui: ThreadScreenUi,
    private val thread: ThreadSummary?,
    val isRss: Boolean,
    private val isRssArticle: Boolean,
    private val starrable: Boolean,
    val deleteLabel: String,
    /** The actions pinned to the top bar, in order; the rest are in its ⋯ menu. */
    val pinned: List<ConversationToolbarAction>,
    private val callbacks: ThreadToolbarCallbacks,
    private val loadTransferFolders: () -> Unit,
    private val print: (subject: String) -> Unit,
) {
    private val deletesForever = thread?.folderRole == "trash" || thread?.folderRole == "drafts"

    val taskOpen: Boolean get() = callbacks.taskOpen
    val taskJustDone: Boolean get() = callbacks.taskJustDone

    fun available(action: ConversationToolbarAction): Boolean =
        when (action) {
            // A feed's archive deletes the feed, which a single article can't.
            ConversationToolbarAction.Archive -> !isRssArticle

            ConversationToolbarAction.Star -> starrable

            ConversationToolbarAction.Search -> true

            ConversationToolbarAction.Spam -> callbacks.onMarkAsSpam != null

            ConversationToolbarAction.Tags -> callbacks.onTags != null

            ConversationToolbarAction.Mute -> callbacks.onToggleMute != null

            ConversationToolbarAction.Tasks -> callbacks.onAddToTasks != null

            // A feed's delete is its archive action.
            ConversationToolbarAction.Delete,
            ConversationToolbarAction.MoveTo,
            ConversationToolbarAction.CopyTo,
            ConversationToolbarAction.Print,
            -> !isRss
        }

    /** Run [action] from the ⋯ menu, where Tasks has no long press to ask with. */
    fun runFromMenu(action: ConversationToolbarAction) {
        if (action == ConversationToolbarAction.Tasks) callbacks.onAskToTasks?.invoke() else run(action)
    }

    fun openTasksMenu() {
        callbacks.onTasksMenu?.invoke()
    }

    fun run(action: ConversationToolbarAction) {
        when (action) {
            // Deleting from Trash or Drafts, or deleting a feed (a feed's
            // archive), can't be undone: those ask first. Archive and move to
            // Trash stay one tap.
            ConversationToolbarAction.Archive -> {
                if (isRss) ui.confirmFeedDelete = true else callbacks.onArchive()
            }

            ConversationToolbarAction.Spam -> {
                callbacks.onMarkAsSpam?.invoke()
            }

            ConversationToolbarAction.Delete -> {
                if (deletesForever) ui.confirmDelete = true else callbacks.onDelete()
            }

            ConversationToolbarAction.Tags -> {
                callbacks.onTags?.invoke()
            }

            ConversationToolbarAction.Mute -> {
                callbacks.onToggleMute?.invoke()
            }

            ConversationToolbarAction.Tasks -> {
                callbacks.onAddToTasks?.invoke()
            }

            ConversationToolbarAction.Star -> {
                callbacks.onToggleStar()
            }

            ConversationToolbarAction.Search -> {
                ui.searchOpen = !ui.searchOpen
            }

            ConversationToolbarAction.MoveTo -> {
                loadTransferFolders()
                ui.moveDialogOpen = true
            }

            ConversationToolbarAction.CopyTo -> {
                loadTransferFolders()
                ui.copyDialogOpen = true
            }

            ConversationToolbarAction.Print -> {
                if (ui.printing || thread == null) return
                print(thread.subject)
            }
        }
    }
}

@Composable
internal fun rememberThreadToolbar(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    isRss: Boolean,
    isRssArticle: Boolean,
    starrable: Boolean,
    preferHtml: Boolean,
    pinned: List<ConversationToolbarAction>,
    callbacks: ThreadToolbarCallbacks,
    loadTransferFolders: () -> Unit,
): ThreadToolbar {
    val printThread = rememberPrintThread(preferHtml)
    val printError = tr("chat.couldNotPrintThread")
    val printScope = rememberCoroutineScope()
    return ThreadToolbar(
        ui = ui,
        thread = thread,
        isRss = isRss,
        isRssArticle = isRssArticle,
        starrable = starrable,
        deleteLabel = tr(thread?.let { threadDeleteActionKey(it.folderRole) } ?: "threads.actions.moveToTrash"),
        pinned = pinned,
        callbacks = callbacks,
        loadTransferFolders = loadTransferFolders,
        print = { subject ->
            ui.printing = true
            printScope.launch {
                try {
                    printThread(subject, callbacks.loadPrintMessages())
                } catch (error: kotlinx.coroutines.CancellationException) {
                    throw error
                } catch (_: Exception) {
                    callbacks.onPrintError(printError)
                } finally {
                    ui.printing = false
                }
            }
        },
    )
}

/** The conversation's pictures and media, and whose remote content may load. */
internal class ThreadMedia(
    /** The gallery's images, the one an HTML body opened included. */
    val galleryImages: List<ThreadGalleryImage>,
    val mediaItems: List<ThreadMediaItem>,
    val remoteContentFor: (MessageBody) -> MessageRemoteContent,
    val openAttachment: (MessageAttachment) -> Unit,
    val openHtmlImage: (src: String, message: MessageBody) -> Unit,
)

@Composable
internal fun rememberThreadMedia(
    ui: ThreadScreenUi,
    messages: List<MessageBody>,
    isRss: Boolean,
    // Whose remote content may load in this conversation: the account's own
    // toggle plus the app-wide sender allowlist. A reveal made here is kept in
    // [ui], for as long as the thread is open.
    remoteContentPolicy: RemoteContentPolicy,
    onAllowRemoteSender: (String) -> Unit,
    onOpenAttachment: (MessageAttachment) -> Unit,
    // Messages whose own account loads remote content, where the conversation
    // spans accounts and the policy can't tell.
    allowedMessages: Set<String> = emptySet(),
): ThreadMedia {
    val services = LocalPlatformServices.current
    // The gallery and the shared-media panel follow the same policy the bodies
    // do, so a blocked image has no tile to open and no slide to land on.
    val remoteAllowed: (MessageBody) -> Boolean = { message ->
        message.crypto?.encrypted != true &&
            (remoteContentPolicy.allows(message.fromAddr.ifBlank { message.from }) || message.id in ui.revealedRemote || message.id in allowedMessages)
    }
    val galleryImages =
        remember(messages, remoteContentPolicy, ui.revealedRemote, allowedMessages) { buildThreadGalleryImages(messages, remoteAllowed) }
    // Messages loaded or gone meanwhile leave the image that is open on screen.
    val galleryShown = remember { mutableStateOf(galleryImages) }
    if (galleryShown.value !== galleryImages) {
        ui.galleryIndex = ui.galleryIndex?.let { movedGalleryIndex(galleryShown.value, galleryImages, it) }
        galleryShown.value = galleryImages
    }
    val mediaItems =
        remember(messages, remoteContentPolicy, ui.revealedRemote, allowedMessages) { buildThreadMediaItems(messages, remoteAllowed) }

    fun remoteContentFor(message: MessageBody): MessageRemoteContent {
        if (message.crypto?.encrypted == true) return MessageRemoteContent(allowRemote = false)
        val sender =
            if (isRss || folderIsDrafts(message.folderId)) {
                ""
            } else {
                normalizeSenderAddr(message.fromAddr.ifBlank { message.from }).takeIf { '@' in it }.orEmpty()
            }
        return MessageRemoteContent(
            allowRemote = remoteAllowed(message),
            senderAddress = sender,
            senderAllowed = sender in remoteContentPolicy.allowedSenders,
            onReveal = { ui.revealedRemote = ui.revealedRemote + message.id },
            onAllowSender = { onAllowRemoteSender(sender) },
        )
    }

    fun openAttachment(attachment: MessageAttachment) {
        val ref = attachmentMediaRef(attachment)
        galleryImages
            .indexOfFirst { image ->
                (image.attachment.key.isNotBlank() && image.attachment.key == attachment.key) ||
                    (image.ref == ref && ref.isNotBlank())
            }.takeIf { it >= 0 }
            ?.let { ui.galleryIndex = it } ?: onOpenAttachment(attachment)
    }

    fun openHtmlImage(
        src: String,
        message: MessageBody,
    ) {
        val normalized = src.trim()
        if (normalized.isBlank()) return
        if (!normalized.startsWith("/media/") && !remoteAllowed(message)) return
        val idx =
            galleryImages.indexOfFirst { image ->
                image.ref == normalized ||
                    normalized.endsWith(image.ref) ||
                    (image.attachment.key.isNotBlank() && normalized.contains("/media/${image.attachment.key}"))
            }
        if (idx >= 0) {
            ui.galleryIndex = idx
        } else if (boundedRemoteImageActions && (normalized.startsWith("https://") || normalized.startsWith("http://"))) {
            // HTML-only feed pictures need not appear in the attachment list.
            val attachment = remoteHtmlImageAttachment(normalized)
            ui.htmlGalleryImage = ThreadGalleryImage(attachment, normalized, attachment.filename, "")
            ui.galleryIndex = galleryImages.size
        } else {
            services.openUrl(normalized)
        }
    }
    return ThreadMedia(
        galleryImages = galleryImages + listOfNotNull(ui.htmlGalleryImage),
        mediaItems = mediaItems,
        remoteContentFor = ::remoteContentFor,
        openAttachment = ::openAttachment,
        openHtmlImage = ::openHtmlImage,
    )
}

/** Where the image at [index] of [before] is in [after]; null when it is gone. */
internal fun movedGalleryIndex(
    before: List<ThreadGalleryImage>,
    after: List<ThreadGalleryImage>,
    index: Int,
): Int? {
    // Past the end is one from a body, kept apart from the attachments.
    val image = before.getOrNull(index) ?: return after.size
    return after
        .indexOfFirst { it.messageId == image.messageId && it.ref == image.ref && it.attachment.key == image.attachment.key }
        .takeIf { it >= 0 }
}

/** The messages of the thread [ThreadScreen] shows that match its search. */
internal fun threadSearchMatches(
    messages: List<MessageBody>,
    normalizedSearch: String,
): List<String> =
    if (normalizedSearch.isBlank()) {
        emptyList()
    } else {
        messages.filter { threadMessageSearchText(it).contains(normalizedSearch) }.map { it.id }
    }

/** The open conversation's message actions. */
internal fun MeronMobileState.threadMessageActions(popAppBack: () -> Unit): ThreadMessageActions =
    ThreadMessageActions(
        onForward = { openMessageCompose(it, forward = true) },
        onReplyToMessage = { replyToMessage(it, replyAll = false) },
        onReplyAllToMessage = ::replyAllToMessage,
        canReplyAllToMessage = ::canReplyAllToMessage,
        onEditAsNew = { openMessageCompose(it, forward = false) },
        onOpenDraft = { message ->
            selectedCoreThread?.let { thread ->
                openDraftCompose(message, thread, returnScreen = Screen.Thread)
            }
        },
        onToggleRead = ::toggleMessageRead,
        onToggleStarred = ::toggleMessageStarred,
        onDelete = { message -> deleteMessage(message, onThreadEmptied = popAppBack) },
        onOpenAttachment = ::openMessageAttachment,
        onSaveAttachment = ::saveMessageAttachment,
        onShareImageAttachment = ::shareImageAttachment,
        onCopyImageAttachment = ::copyImageAttachment,
        loadImageAttachment = { attachment ->
            val cacheKey = attachment.key.ifBlank { attachment.url }
            loadCachedImageBitmap(cacheKey) {
                if (attachment.key.isNotBlank()) {
                    withContext(ioDispatcher) { decodeImageBitmap(readAttachmentBytes(attachment)) }
                } else {
                    loadImageBitmapRef(attachment.url)
                }
            }
        },
        onCopyMessageText = { label, value ->
            services.copyText(label, value)
            status = trs("common.copied")
        },
        onComposeTo = { email ->
            openComposeTo(email, selectedCoreThread?.accountId ?: selectedCoreAccountId)
        },
        onRetryLoad = { retryOpenThreadLoad() },
        onRespondToInvite = { message, response -> scope.launch { respondToInvite(message, response) } },
        onRemoveInviteEvent = { message -> scope.launch { removeInviteFromCalendar(message) } },
        onAddInviteToCalendar = { message -> scope.launch { addInviteToCalendar(message) } },
    )

/** The quick reply of [pageThread]: the open one's, or a preview's empty one
 *  beside it. */
internal fun MeronMobileState.quickReplyBar(
    pageThread: ThreadSummary?,
    pageMessages: List<MessageBody>,
    active: Boolean,
    pickAttachmentInto: ((DraftAttachment) -> Unit) -> Unit,
): QuickReplyBar {
    val attach: (DraftAttachment) -> Unit = { attachment ->
        quickReplyAttachments = quickReplyAttachments + attachment
        ++quickReplyGeneration
        quickReplyFailure = ""
        if (!quickReplyHandingOver) autoSaveQuickReplyDraft()
    }
    return QuickReplyBar(
        body = if (active) quickReplyBody else "",
        onChange = ::onQuickReplyBodyChange,
        attachments = if (active) quickReplyAttachments else emptyList(),
        failure = if (active) quickReplyFailure else "",
        replyingTo = if (active) chosenReplyTarget()?.let { ReplyingTo(it, ::clearReplyTarget) } else null,
        hasContent = active && !quickReplyIsBlank() && quickReplyAttachmentsLoad == null,
        sending = active && quickReplySendInFlight,
        sendShortcutMode = sendShortcutMode,
        signature =
            if (active) {
                quickReplySignatureText().takeIf { it.isNotBlank() }?.let { ReplySignature(it, quickReplySignature, ::toggleQuickReplySignature) }
            } else {
                null
            },
        onAttach = { pickAttachmentInto(attach) },
        voiceNote =
            voiceNotes?.takeIf { active && pageThread != null }?.let { notes ->
                VoiceNoteInput(
                    notes,
                    target = pageThread?.id.orEmpty(),
                    onRecorded = { note -> if (selectedCoreThread?.id == pageThread?.id) attach(note) },
                )
            },
        onRemoveAttachment = { attachment ->
            quickReplyAttachments = quickReplyAttachments.filterNot { it.id == attachment.id }
            ++quickReplyGeneration
            quickReplyFailure = ""
            if (quickReplyIsBlank()) {
                discardQuickReplyDraftIfEmpty()
            } else {
                autoSaveQuickReplyDraft()
            }
        },
        onOpenFullEditor = { openQuickReplyInFullEditor() },
        onSend = { sendQuickReply() },
        onSchedule = if (canScheduleMail()) ({ time -> sendQuickReply(time) }) else null,
        onRetry = ::retryQuickReplySend,
        fromIdentities = quickReplyIdentities(pageThread),
        recipients = quickReplyRecipients(pageThread, pageMessages),
        selectedFrom = selectedQuickReplyIdentity(pageThread, pageMessages),
        onSelectFrom = { identity ->
            quickReplyFrom = identity.email
            ++quickReplyGeneration
            // The saved draft carries the From header, so re-save it
            // against the newly chosen identity instead of waiting
            // for the next keystroke's debounce.
            if (quickReplyDraftSaved) autoSaveQuickReplyDraft()
        },
        canReplyAll = canReplyAllToThread(pageThread, pageMessages),
        onReplyAll = { openQuickReplyInFullEditor(replyAll = true) },
    )
}

/** Moving and copying the open conversation to the mail accounts' folders. */
internal fun MeronMobileState.threadTransfers(
    active: Boolean,
    popAppBack: () -> Unit,
): ThreadTransfers {
    val mailAccounts = coreAccounts.filterNot { accountSummaryIsRss(it) }
    val mailFolders = mailAccounts.flatMap { account -> foldersByAccount[account.id].orEmpty() }
    return ThreadTransfers(
        moveFolders = mailFolders,
        copyFolders = mailFolders,
        accounts = mailAccounts,
        recent = if (active) recentTransferItems(selectedCoreThread) else emptyList(),
        loadFolders = {
            selectedCoreThread?.let { thread -> ensureThreadActionFolders(thread, includeAllMailAccounts = true) {} }
        },
        loadRecent = { loadRecentTransferFolders(selectedCoreThread) },
        onMove = { folder ->
            selectedCoreThread?.let { thread ->
                moveThreadToFolder(thread, folder.name, folder.accountId.ifBlank { thread.accountId }) {
                    popAppBack()
                }
            }
        },
        onCopy = { folder ->
            selectedCoreThread?.let { thread ->
                copyThreadToFolder(thread, folder)
            }
        },
        onMoveToNewFolder = { accountId ->
            selectedCoreThread?.let { thread ->
                promptTransferFolder(accountId) { folder -> moveThreadToFolder(thread, folder.name, accountId, popAppBack) }
            }
        },
        onCopyToNewFolder = { accountId ->
            selectedCoreThread?.let { thread ->
                promptTransferFolder(accountId) { folder -> copyThreadToFolder(thread, folder) }
            }
        },
    )
}

/** [feed]'s own actions, while it is the open page and a feed's own page, not
 *  one of its entries opened on its own or the "All" card. */
internal fun MeronMobileState.threadFeedActions(
    feed: ThreadSummary?,
    active: Boolean,
    feedTitle: String,
    moveOpen: Boolean,
    setMoveOpen: (Boolean) -> Unit,
    popAppBack: () -> Unit,
): ThreadFeedActions? {
    if (feed == null || !active || !threadIdIsRss(feed.id) || feed.rssItemKeys().isNotEmpty() || threadIdIsAllFeeds(feed.id)) {
        return null
    }
    val folders = foldersByAccount[feed.accountId]
    return ThreadFeedActions(
        onRename = { name -> renameFeed(feed, name) },
        loadSettings = {
            withContext(ioDispatcher) { MobileMailCommandClient(core).rssFeedSettings(feed.id) }
        },
        saveSettings = { settings ->
            withContext(ioDispatcher) { MobileMailCommandClient(core).rssFeedSettings(feed.id, settings) }
            refreshAfterFeedSettings(feed.id, feed.accountId)
        },
        accountRetention = coreAccounts.firstOrNull { it.id == feed.accountId }?.rssRetentionLimit ?: 0,
        onSetFolder = { folder -> setFeedFolder(feed, folder) },
        folders = folders.orEmpty().filter { it.role == "folder" }.map { it.name },
        move = feedMove(feed, feedTitle, moveOpen, setMoveOpen, popAppBack),
        onLoadFolders = { loadFeedMoveTargets() },
    )
}

/** What the open conversation's top bar does. */
internal fun MeronMobileState.threadToolbarCallbacks(
    pageThread: ThreadSummary?,
    active: Boolean,
    popAppBack: () -> Unit,
): ThreadToolbarCallbacks =
    ThreadToolbarCallbacks(
        onArchive = {
            selectedCoreThread?.let {
                archiveOrRemove(it)
                popAppBack()
            }
        },
        onDelete = {
            selectedCoreThread?.let {
                deleteThread(it)
                popAppBack()
            }
        },
        onToggleStar = {
            selectedCoreThread?.let { t ->
                toggleStar(t)
                selectedCoreThread = t.copy(starred = !t.starred)
            }
        },
        onMarkAsSpam =
            pageThread
                ?.takeIf { active && spamFolderForThread(it) != null }
                ?.let { thread -> { markThreadAsSpam(thread, onMoved = popAppBack) } },
        onToggleMute =
            selectedCoreThread
                ?.takeIf { !threadIdIsRss(it.id) }
                ?.let { thread -> { toggleMute(thread) } },
        onTags =
            selectedCoreThread
                ?.takeIf { !threadIdIsRss(it.id) }
                ?.let { thread -> { selectedTagThread = thread } },
        onAddToTasks =
            selectedCoreThread
                ?.takeIf { tasksEnabled && !threadIdIsRss(it.id) }
                ?.let { thread ->
                    {
                        scope.launch {
                            requestAddMailToTasks(thread)
                        }
                        Unit
                    }
                },
        onAskToTasks =
            selectedCoreThread?.let { thread ->
                {
                    scope.launch { requestAddMailToTasks(thread, ask = true) }
                    Unit
                }
            },
        onTasksMenu =
            selectedCoreThread?.let { thread ->
                {
                    scope.launch { openMailTaskMenu(thread) }
                    Unit
                }
            },
        taskOpen = threadTaskOpen(pageThread?.id),
        taskJustDone = threadTaskJustDone(pageThread?.id),
        loadPrintMessages = { loadThreadForPrinting() },
        onPrintError = { status = it },
    )

/** What the menu's expand-all / collapse-all item would do now: true to
 *  expand, false to collapse, null where there is nothing to offer. */
internal fun expandAllAction(
    messages: List<MessageBody>,
    conversationLayout: ConversationLayout,
    isMessageExpanded: (MessageBody) -> Boolean,
): Boolean? =
    when {
        conversationLayout != ConversationLayout.Traditional -> null

        messages.any { !isMessageExpanded(it) } -> true

        // Collapsing all leaves the newest open, which is all a thread of
        // one has.
        messages.size > 1 -> false

        else -> null
    }
