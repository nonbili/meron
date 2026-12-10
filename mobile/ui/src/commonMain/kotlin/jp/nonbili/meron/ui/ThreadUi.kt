package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Print
import androidx.compose.material.icons.filled.Report
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import dev.chrisbanes.haze.rememberHazeState
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.RemoteContentPolicy
import jp.nonbili.meron.shared.ReplyRecipients
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.attachmentMediaRef
import jp.nonbili.meron.shared.buildThreadGalleryImages
import jp.nonbili.meron.shared.buildThreadMediaItems
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.normalizeSenderAddr
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch

@Composable
internal fun MarkAsSpamMenuItem(onClick: () -> Unit) {
    DropdownMenuItem(
        text = { Text(tr("threads.actions.markAsSpam")) },
        leadingIcon = { Icon(Icons.Filled.Report, contentDescription = null) },
        onClick = onClick,
    )
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalComposeUiApi::class)
@Composable
internal fun ThreadScreen(
    thread: ThreadSummary?,
    messages: List<MessageBody>,
    accountEmail: String,
    wallpaperPresetId: String,
    wallpaperCustomUrl: String,
    preferHtml: Boolean,
    onPreferHtmlChange: (Boolean) -> Unit,
    onBack: () -> Unit,
    onArchive: () -> Unit,
    onMarkAsSpam: (() -> Unit)? = null,
    /** Names the feed in the list; null where the thread is not a feed. */
    onRenameFeed: ((String) -> Unit)? = null,
    /** Files the feed under a folder (blank for none); null where the thread is not a feed. */
    onSetFeedFolder: ((String) -> Unit)? = null,
    /** The feed account's folders, offered when filing the feed. */
    feedFolders: List<String> = emptyList(),
    /** What the feed account's Inbox (no folder) is called. */
    feedInboxName: String = "",
    /** The feed's "Move to"; null where the thread is not a feed. */
    feedMove: FeedMove? = null,
    /** Reads the RSS accounts' folders, for [feedMove] and the folder picker. */
    onRequestFeedMoveTargets: () -> Unit = {},
    /** A feed's article opened on its own (a starred one), not the feed's page. */
    isRssArticle: Boolean = false,
    /** False for an RSS account's "All" thread, whose items are starred one by one. */
    starrable: Boolean = true,
    onDelete: () -> Unit,
    onToggleStar: () -> Unit,
    /** Null when Tasks is switched off, which hides the action entirely. */
    onAddToTasks: (() -> Unit)? = null,
    onTags: (() -> Unit)? = null,
    /** The actions pinned to the top bar, in order; the rest are in its ⋯ menu. */
    toolbar: List<ConversationToolbarAction> = DEFAULT_CONVERSATION_TOOLBAR,
    moveFolders: List<FolderSummary>,
    copyFolders: List<FolderSummary>,
    transferAccounts: List<jp.nonbili.meron.shared.AccountSummary> = emptyList(),
    loadTransferFolders: () -> Unit = {},
    onMoveToFolder: (FolderSummary) -> Unit,
    onCreateFolderAndMove: (String) -> Unit,
    onCopyToFolder: (FolderSummary) -> Unit,
    recentTransfers: List<RecentThreadTransferItem> = emptyList(),
    loadRecentTransferFolders: suspend () -> Unit = {},
    quickReplyBody: String,
    canLoadOlder: Boolean,
    loadingOlder: Boolean,
    onLoadOlder: () -> Unit,
    loadPrintMessages: suspend () -> List<MessageBody>,
    onPrintError: (String) -> Unit,
    onQuickReplyChange: (String) -> Unit,
    quickReplyAttachments: List<DraftAttachment>,
    quickReplyFailure: String,
    // See ReplyBar's `hasContent`: a bar holding only its seeded signature has
    // nothing to send.
    quickReplyHasContent: Boolean,
    quickReplySending: Boolean = false,
    sendShortcutMode: SendShortcutMode,
    conversationLayout: ConversationLayout,
    onQuickReplyAttach: () -> Unit,
    onRemoveQuickReplyAttachment: (DraftAttachment) -> Unit,
    onOpenFullReply: () -> Unit,
    onReplyAll: () -> Unit,
    canReplyAllToThread: Boolean,
    onSendReply: () -> Unit,
    onRetryReply: () -> Unit,
    quickReplyFromIdentities: List<SendIdentity>,
    quickReplyRecipients: ReplyRecipients,
    quickReplySelectedFrom: SendIdentity?,
    onSelectQuickReplyFrom: (SendIdentity) -> Unit,
    onForward: (MessageBody) -> Unit,
    onReplyToMessage: (MessageBody) -> Unit,
    onReplyAllToMessage: (MessageBody) -> Unit,
    canReplyAllToMessage: (MessageBody) -> Boolean,
    onEditAsNew: (MessageBody) -> Unit,
    // What sits at the bottom of the conversation, and the message its
    // buttons reply to and forward: the one the reply bar would answer.
    conversationFooter: ConversationFooter,
    conversationReplyTarget: MessageBody?,
    onOpenDraft: (MessageBody) -> Unit,
    onToggleMessageRead: (MessageBody) -> Unit,
    onToggleMessageStarred: (MessageBody) -> Unit,
    onDeleteMessage: (MessageBody) -> Unit,
    onOpenAttachment: (MessageAttachment) -> Unit,
    onSaveAttachment: (MessageAttachment) -> Unit,
    onShareImageAttachment: (MessageAttachment) -> Unit,
    onCopyImageAttachment: (MessageAttachment) -> Unit,
    loadImageAttachment: suspend (MessageAttachment) -> ImageBitmap?,
    // Whose remote content may load in this conversation: the account's own
    // toggle plus the app-wide sender allowlist. A reveal made here is kept
    // below, for as long as the thread is open.
    remoteContentPolicy: RemoteContentPolicy,
    onAllowRemoteSender: (String) -> Unit,
    onComposeTo: (String) -> Unit,
    onCopyMessageText: (String, String) -> Unit,
    onRetryLoadMessages: () -> Unit,
    onRespondToInvite: (MessageBody, String) -> Unit,
    onRemoveInviteEvent: (MessageBody) -> Unit,
    onAddInviteToCalendar: (MessageBody) -> Unit,
    markAsReadAfter: Int,
    autoReadActive: Boolean,
    onMessagesRead: (List<String>) -> Unit,
    onViewedToBottom: () -> Unit,
    snackbarHost: SnackbarHostState,
    swipe: ThreadSwipeState,
    /** Pulling the conversation down from its top closes it, as pulling the
     *  message reader down does. Held above the pages, which it moves together. */
    pull: PullToDismissState,
    /** The conversations beside this one in the list it was opened from, null
     *  where there is none (or swiping away is not safe right now). */
    onSwipeToPrevious: (() -> Unit)? = null,
    onSwipeToNext: (() -> Unit)? = null,
    /** False for a conversation laid out beside the open one, to be swiped over
     *  to: it shows as it would open, but takes no input, handles no back, and
     *  neither marks anything read nor loads older mail. */
    active: Boolean = true,
    modifier: Modifier = Modifier,
) {
    val isRss = thread?.let { threadIdIsRss(it.id) } ?: false
    val deleteLabel = tr(thread?.let { threadDeleteActionKey(it.folderRole) } ?: "threads.actions.moveToTrash")
    val services = LocalPlatformServices.current
    val ui = remember(thread?.id) { ThreadScreenUi() }
    val printThread = rememberPrintThread(preferHtml)
    val printError = tr("chat.couldNotPrintThread")
    val printScope = rememberCoroutineScope()
    val filedIn = thread?.folder?.takeUnless { it.equals(INBOX_FOLDER, ignoreCase = true) }.orEmpty()
    ThreadDialogs(
        ui = ui,
        thread = thread,
        deleteLabel = deleteLabel,
        feedInboxName = feedInboxName,
        feedFolders = feedFolders,
        filedIn = filedIn,
        feedMove = feedMove,
        onRenameFeed = onRenameFeed,
        onSetFeedFolder = onSetFeedFolder,
        onDelete = onDelete,
        onArchive = onArchive,
        moveFolders = moveFolders,
        copyFolders = copyFolders,
        transferAccounts = transferAccounts,
        recentTransfers = recentTransfers,
        onMoveToFolder = onMoveToFolder,
        onCreateFolderAndMove = onCreateFolderAndMove,
        onCopyToFolder = onCopyToFolder,
    )

    // The bar's actions: which ones the open conversation offers, and what each
    // does, whether it is pinned to the bar or left in the ⋯ menu.
    fun toolbarActionAvailable(action: ConversationToolbarAction): Boolean =
        when (action) {
            // A feed's archive deletes the feed, which a single article can't.
            ConversationToolbarAction.Archive -> !isRssArticle

            ConversationToolbarAction.Star -> starrable

            ConversationToolbarAction.Search -> true

            ConversationToolbarAction.Spam -> onMarkAsSpam != null

            ConversationToolbarAction.Tags -> onTags != null

            ConversationToolbarAction.Tasks -> onAddToTasks != null

            // A feed's delete is its archive action.
            ConversationToolbarAction.Delete,
            ConversationToolbarAction.MoveTo,
            ConversationToolbarAction.CopyTo,
            ConversationToolbarAction.Print,
            -> !isRss
        }

    val deletesForever = thread?.folderRole == "trash" || thread?.folderRole == "drafts"

    fun runToolbarAction(action: ConversationToolbarAction) {
        when (action) {
            ConversationToolbarAction.Archive -> {
                if (isRss) ui.confirmFeedDelete = true else onArchive()
            }

            ConversationToolbarAction.Spam -> {
                onMarkAsSpam?.invoke()
            }

            ConversationToolbarAction.Delete -> {
                if (deletesForever) ui.confirmDelete = true else onDelete()
            }

            ConversationToolbarAction.Tags -> {
                onTags?.invoke()
            }

            ConversationToolbarAction.Tasks -> {
                onAddToTasks?.invoke()
            }

            ConversationToolbarAction.Star -> {
                onToggleStar()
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
                ui.printing = true
                val subject = thread.subject
                printScope.launch {
                    try {
                        printThread(subject, loadPrintMessages())
                    } catch (error: kotlinx.coroutines.CancellationException) {
                        throw error
                    } catch (_: Exception) {
                        onPrintError(printError)
                    } finally {
                        ui.printing = false
                    }
                }
            }
        }
    }
    // As many of the pinned actions as the bar has room for beside back and ⋯
    // (each chip with its bar and chip margins, and a gap between them, plus the
    // print spinner while it spins); the rest join the menu, so ⋯ and what it
    // holds stay in reach however many are pinned.
    // The bar lays out inside its own window insets (a side navigation bar or a
    // cutout in landscape), so those come off the window's width first.
    val density = LocalDensity.current
    val layoutDirection = LocalLayoutDirection.current
    val barInsets = TopAppBarDefaults.windowInsets
    val barWidth =
        with(density) {
            (
                LocalWindowInfo.current.containerSize.width -
                    barInsets.getLeft(this, layoutDirection) -
                    barInsets.getRight(this, layoutDirection)
            ).toDp()
        }
    val barReserved = (4 + 4 + 48) * 2 + 8 + (if (ui.printing) 32 else 0)
    val barActionRoom = ((barWidth - barReserved.dp) / 48.dp).toInt().coerceAtLeast(0)
    val pinnedActions = toolbar.filter(::toolbarActionAvailable).take(barActionRoom)

    fun inMenu(action: ConversationToolbarAction) = action !in pinnedActions && toolbarActionAvailable(action)

    // The pickers list recent destinations, opened from the menu or the bar.
    LaunchedEffect(ui.overflowOpen || ui.moveDialogOpen || ui.copyDialogOpen, thread?.accountId) {
        if (ui.overflowOpen || ui.moveDialogOpen || ui.copyDialogOpen) loadRecentTransferFolders()
    }
    val normalizedSearch = ui.threadSearch.trim().lowercase()
    // The gallery and the shared-media panel follow the same policy the bodies
    // do, so a blocked image has no tile to open and no slide to land on.
    val remoteAllowed: (MessageBody) -> Boolean = { message ->
        message.crypto?.encrypted != true &&
            (remoteContentPolicy.allows(message.fromAddr.ifBlank { message.from }) || message.id in ui.revealedRemote)
    }
    val galleryImages =
        remember(messages, remoteContentPolicy, ui.revealedRemote) { buildThreadGalleryImages(messages, remoteAllowed) }
    val displayedGalleryImages = galleryImages + listOfNotNull(ui.htmlGalleryImage)
    val mediaItems =
        remember(messages, remoteContentPolicy, ui.revealedRemote) { buildThreadMediaItems(messages, remoteAllowed) }
    val searchMatches =
        remember(messages, normalizedSearch) {
            if (normalizedSearch.isBlank()) {
                emptyList()
            } else {
                messages
                    .filter {
                        threadMessageSearchText(
                            it,
                        ).contains(normalizedSearch)
                    }.map { it.id }
            }
        }
    val activeSearchId = searchMatches.getOrNull(ui.activeSearchIndex).orEmpty()
    // Which messages were unread when they first appeared. Scroll-driven read
    // marking clears `unread` while the user reads, so a default derived from
    // the live flag would collapse an open message out from under them — and
    // reaching the bottom, which marks the whole thread read, would collapse
    // every one of them at once.
    val unreadOnArrival = remember(thread?.id) { mutableSetOf<String>() }
    messages.forEach { if (it.unread) unreadOnArrival += it.id }
    // Mail-client default: the newest message is open, along with anything
    // unread or matched by the in-thread search; everything older collapses to
    // a summary line until the user taps it.
    val lastMessageId = messages.lastOrNull()?.id.orEmpty()
    // Messages that have been the newest while the thread was showing. A reply
    // arriving must not collapse the one it displaced, which the reader may be
    // in the middle of. Emptied by an expand-all or collapse-all, which starts
    // over from the newest.
    val wasNewest = remember(thread?.id) { mutableSetOf<String>() }
    if (lastMessageId.isNotEmpty()) wasNewest += lastMessageId

    fun isMessageExpanded(message: MessageBody): Boolean {
        // The match the user navigated to always shows its body: landing on a
        // collapsed summary would hide the very text that was searched for.
        if (message.id == activeSearchId) return true
        return ui.expandOverrides[message.id]
            // Collapsing all still leaves the newest open: a thread of nothing
            // but summary lines has nothing to read, and it is the one a reply
            // answers.
            ?: ui.expandAll?.let { it || message.id in wasNewest }
            ?: (message.id in wasNewest || message.id in unreadOnArrival || searchMatches.contains(message.id))
    }
    // What the menu's expand-all / collapse-all item would do now: true to
    // expand, false to collapse, null where there is nothing to offer.
    val expandAllAction: Boolean? =
        when {
            conversationLayout != ConversationLayout.Traditional -> null

            messages.any { !isMessageExpanded(it) } -> true

            // Collapsing all leaves the newest open, which is all a thread of
            // one has.
            messages.size > 1 -> false

            else -> null
        }
    val listState = rememberLazyListState()
    // The quick reply floats over the end of the list, whose viewport runs on
    // underneath it. What the reader can see ends at the card's top, so
    // everything that asks where the viewport ends — read marking, the
    // keyboard anchor — takes the card's height off first.
    var replyBarHeightPx by remember { mutableIntStateOf(0) }
    // The header pinned over a long message, its top gap included; zero while
    // nothing is pinned.
    var pinnedHeaderHeightPx by remember { mutableIntStateOf(0) }
    // The conversation, captured for the frosted bands at either end of it.
    val hazeState = rememberHazeState()
    val showFooter = thread != null && !isRss && messages.isNotEmpty() && conversationFooter != ConversationFooter.None
    val showReplyBar = showFooter && conversationFooter == ConversationFooter.Reply
    val replyOverlayPx = if (showFooter) replyBarHeightPx else 0
    val headerItemCount = threadHeaderItemCount(canLoadOlder || loadingOlder)
    // Expanding or collapsing a card can dispose the view that holds focus (the
    // tapped card, or its web view), and focus then falls to the next focusable
    // thing, the quick reply, which opens the keyboard. Drop focus first, unless
    // the reply is what the reader is typing in.
    val focusManager = LocalFocusManager.current
    val releaseFocusBeforeToggle = { if (ui.keyboardAnchor == null) focusManager.clearFocus() }

    fun applyExpandAll(expand: Boolean) {
        releaseFocusBeforeToggle()
        // The list keeps the message at the top of the screen where it is as
        // the rows around it change height — or, for a reader at the end, the
        // end.
        if (!listState.canScrollForward) ui.endHoldRequest += 1
        ui.expandOverrides = emptyMap()
        wasNewest.clear()
        ui.expandAll = expand
    }

    fun toggleExpanded(
        message: MessageBody,
        expanded: Boolean,
    ) {
        releaseFocusBeforeToggle()
        ui.expandOverrides = ui.expandOverrides + (message.id to !expanded)
        if (!expanded) ui.scrollToExpandedId = message.id
    }

    ThreadScrollEffects(
        ui = ui,
        threadId = thread?.id,
        active = active,
        listState = listState,
        messages = messages,
        canLoadOlder = canLoadOlder,
        loadingOlder = loadingOlder,
        onLoadOlder = onLoadOlder,
        replyOverlayPx = replyOverlayPx,
        normalizedSearch = normalizedSearch,
        searchMatchCount = searchMatches.size,
        activeSearchId = activeSearchId,
    )
    BackHandler(
        enabled = active && ui.searchOpen && !ui.detailsOpen && ui.readerMessage == null && ui.galleryIndex == null,
        onBack = ui::closeSearch,
    )
    if (thread != null && active) {
        MarkReadOnScroll(
            threadId = thread.id,
            messages = messages,
            listState = listState,
            headerItemCount = headerItemCount,
            replyOverlayPx = replyOverlayPx,
            markAsReadAfter = markAsReadAfter,
            autoReadActive = autoReadActive,
            onMessagesRead = onMessagesRead,
            onViewedToBottom = onViewedToBottom,
        )
    }

    fun goToSearchMatch(delta: Int) {
        if (searchMatches.isEmpty()) return
        val next = ui.activeSearchIndex + delta
        ui.activeSearchIndex =
            when {
                next < 0 -> searchMatches.lastIndex
                next > searchMatches.lastIndex -> 0
                else -> next
            }
    }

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

    fun galleryIndexForAttachment(attachment: MessageAttachment): Int? {
        val ref = attachmentMediaRef(attachment)
        return galleryImages
            .indexOfFirst { image ->
                (image.attachment.key.isNotBlank() && image.attachment.key == attachment.key) ||
                    (image.ref == ref && ref.isNotBlank())
            }.takeIf { it >= 0 }
    }

    fun openGalleryForAttachment(attachment: MessageAttachment) {
        galleryIndexForAttachment(attachment)?.let { ui.galleryIndex = it } ?: onOpenAttachment(attachment)
    }

    fun openGalleryForHtmlSrc(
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
            ui.htmlGalleryImage =
                jp.nonbili.meron.shared
                    .ThreadGalleryImage(attachment, normalized, attachment.filename, "")
            ui.galleryIndex = galleryImages.size
        } else {
            services.openUrl(normalized)
        }
    }

    val messageActions =
        ThreadMessageActions(
            onForward = onForward,
            onReplyToMessage = onReplyToMessage,
            onReplyAllToMessage = onReplyAllToMessage,
            canReplyAllToMessage = canReplyAllToMessage,
            onEditAsNew = onEditAsNew,
            onOpenDraft = onOpenDraft,
            onToggleRead = onToggleMessageRead,
            onToggleStarred = onToggleMessageStarred,
            onDelete = onDeleteMessage,
            onOpenAttachment = onOpenAttachment,
            onSaveAttachment = onSaveAttachment,
            onShareImageAttachment = onShareImageAttachment,
            onCopyImageAttachment = onCopyImageAttachment,
            loadImageAttachment = loadImageAttachment,
            onCopyMessageText = onCopyMessageText,
            onComposeTo = onComposeTo,
            onRetryLoad = onRetryLoadMessages,
            onRespondToInvite = onRespondToInvite,
            onRemoveInviteEvent = onRemoveInviteEvent,
            onAddInviteToCalendar = onAddInviteToCalendar,
            remoteContentFor = ::remoteContentFor,
            onOpenImageAttachment = ::openGalleryForAttachment,
            onOpenHtmlImage = ::openGalleryForHtmlSrc,
        )

    Box(
        modifier =
            modifier
                .fillMaxSize()
                .then(if (active) Modifier else Modifier.blockPointerInput()),
    ) {
        Scaffold(
            topBar = {
                TopAppBar(
                    // The subject is at the top of the list instead, in full;
                    // the bar keeps only its floating buttons. Searching, the
                    // search takes the actions' place as one long chip.
                    title = {
                        if (ui.searchOpen) {
                            ConversationSearchChip(
                                query = ui.threadSearch,
                                onQueryChange = { ui.threadSearch = it },
                                matchLabel = if (normalizedSearch.isBlank()) "" else "${if (searchMatches.isEmpty()) 0 else ui.activeSearchIndex + 1}/${searchMatches.size}",
                                canNavigate = searchMatches.isNotEmpty(),
                                onPrevious = { goToSearchMatch(-1) },
                                onNext = { goToSearchMatch(1) },
                                modifier = Modifier.padding(end = 4.dp),
                            )
                        }
                    },
                    navigationIcon = {
                        FloatingBarChip(CircleShape, Modifier.padding(start = 4.dp).width(FLOATING_BAR_CHIP_HEIGHT)) {
                            // Searching, back leaves the search, as the system back does.
                            if (ui.searchOpen) {
                                IconButton(onClick = ui::closeSearch) {
                                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("chat.closeThreadSearch"))
                                }
                            } else {
                                IconButton(onClick = onBack) {
                                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                                }
                            }
                        }
                    },
                    actions = {
                        if (!ui.searchOpen) {
                            ThreadBarActions(
                                ui = ui,
                                thread = thread,
                                isRss = isRss,
                                deleteLabel = deleteLabel,
                                pinnedActions = pinnedActions,
                                inMenu = ::inMenu,
                                runToolbarAction = ::runToolbarAction,
                                canRenameFeed = onRenameFeed != null,
                                canSetFeedFolder = onSetFeedFolder != null,
                                feedMove = feedMove,
                                onRequestFeedMoveTargets = onRequestFeedMoveTargets,
                                filedIn = filedIn,
                                expandAllAction = expandAllAction,
                                onExpandAll = ::applyExpandAll,
                                conversationFooter = conversationFooter,
                                conversationReplyTarget = conversationReplyTarget,
                                onReplyToMessage = onReplyToMessage,
                                canReplyAllToThread = canReplyAllToThread,
                                onReplyAll = onReplyAll,
                                preferHtml = preferHtml,
                                onPreferHtmlChange = onPreferHtmlChange,
                            )
                        }
                    },
                    // See-through: the conversation scrolls on under the bar,
                    // between its floating chips, and under the status bar.
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent, scrolledContainerColor = Color.Transparent),
                )
            },
            snackbarHost = { SnackbarHost(snackbarHost) },
        ) { innerPadding ->
            val barHeight = innerPadding.calculateTopPadding()
            // The list runs up under the app bar, search and all.
            val underBar = barHeight
            val underBarPx = with(LocalDensity.current) { underBar.roundToPx() }
            // And down under the navigation bar, below the reply card, which
            // itself stays above it.
            val navBarHeight = innerPadding.calculateBottomPadding()
            val contentPadding =
                PaddingValues(
                    start = innerPadding.calculateStartPadding(layoutDirection),
                    top = barHeight - underBar,
                    end = innerPadding.calculateEndPadding(layoutDirection),
                )
            // Behind the reply card as well as the messages, so the card floats
            // on the conversation. Not inside the keyboard's padding: the
            // picture keeps its crop while the keyboard comes and goes.
            ChatWallpaperBackground(
                presetId = wallpaperPresetId,
                customUrl = wallpaperCustomUrl,
                modifier = Modifier.fillMaxSize().padding(contentPadding).readerHazeSource(hazeState, zIndex = 0f),
            )
            Column(
                Modifier
                    .fillMaxSize()
                    .padding(contentPadding)
                    .consumeWindowInsets(innerPadding)
                    .imePadding(),
            ) {
                // Only the conversation itself pages: not while searching it,
                // and not under the reader, gallery or details over it.
                val swipeOpen = !ui.searchOpen && !ui.detailsOpen && ui.readerMessage == null && ui.galleryIndex == null
                Box(
                    Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .then(
                            if (active) {
                                Modifier.threadSwipe(
                                    state = swipe,
                                    onPrevious = onSwipeToPrevious?.takeIf { swipeOpen },
                                    onNext = onSwipeToNext?.takeIf { swipeOpen },
                                )
                            } else {
                                Modifier
                            },
                        )
                        // Not while typing a reply, whose field scrolls too.
                        .pullToDismiss(
                            pull,
                            enabled = LocalPullToClose.current && active && swipeOpen && WindowInsets.ime.getBottom(LocalDensity.current) == 0,
                            isAtTop = { !listState.canScrollBackward },
                            isAtBottom = { !listState.canScrollForward },
                            onDismiss = onBack,
                        ),
                ) {
                    if (messages.isEmpty()) {
                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            CircularProgressIndicator()
                        }
                    } else {
                        ThreadMessageList(
                            ui = ui,
                            subject = (thread?.subject ?: "").ifBlank { tr("threads.noSubject") },
                            messages = messages,
                            accountEmail = accountEmail,
                            preferHtml = preferHtml,
                            isRss = isRss,
                            conversationLayout = conversationLayout,
                            canLoadOlder = canLoadOlder,
                            loadingOlder = loadingOlder,
                            onLoadOlder = onLoadOlder,
                            listState = listState,
                            hazeState = hazeState,
                            underBar = underBar,
                            underBarPx = underBarPx,
                            navBarHeight = navBarHeight,
                            replyOverlayPx = replyOverlayPx,
                            pinnedHeaderHeightPx = pinnedHeaderHeightPx,
                            onPinnedHeaderHeightChange = { pinnedHeaderHeightPx = it },
                            normalizedSearch = normalizedSearch,
                            activeSearchId = activeSearchId,
                            isMessageExpanded = ::isMessageExpanded,
                            onToggleExpanded = ::toggleExpanded,
                            actions = messageActions,
                        )
                    }
                    if (showFooter) {
                        ThreadFooter(
                            ui = ui,
                            thread = thread,
                            showReplyBar = showReplyBar,
                            deleteLabel = deleteLabel,
                            navBarHeight = navBarHeight,
                            onHeightChange = { replyBarHeightPx = it },
                            conversationReplyTarget = conversationReplyTarget,
                            actions = messageActions,
                            onDelete = { runToolbarAction(ConversationToolbarAction.Delete) },
                            messages = messages,
                            listState = listState,
                            headerItemCount = headerItemCount,
                            underBarPx = underBarPx,
                            replyOverlayPx = replyOverlayPx,
                            quickReplyBody = quickReplyBody,
                            onQuickReplyChange = onQuickReplyChange,
                            quickReplyAttachments = quickReplyAttachments,
                            quickReplyFailure = quickReplyFailure,
                            sendShortcutMode = sendShortcutMode,
                            onQuickReplyAttach = onQuickReplyAttach,
                            onRemoveQuickReplyAttachment = onRemoveQuickReplyAttachment,
                            onOpenFullReply = onOpenFullReply,
                            onSendReply = onSendReply,
                            onRetryReply = onRetryReply,
                            quickReplyHasContent = quickReplyHasContent,
                            quickReplySending = quickReplySending,
                            quickReplyFromIdentities = quickReplyFromIdentities,
                            quickReplyRecipients = quickReplyRecipients,
                            quickReplySelectedFrom = quickReplySelectedFrom,
                            onSelectQuickReplyFrom = onSelectQuickReplyFrom,
                        )
                    }
                }
            }
        }

        ThreadOverlays(
            ui = ui,
            thread = thread,
            messages = messages,
            mediaItems = mediaItems,
            galleryImages = displayedGalleryImages,
            isRss = isRss,
            accountEmail = accountEmail,
            preferHtml = preferHtml,
            actions = messageActions,
        )
    }
}
