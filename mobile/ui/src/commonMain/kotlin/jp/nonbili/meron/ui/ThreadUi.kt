package jp.nonbili.meron.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.interaction.DragInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.DriveFileMove
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.ReplyAll
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Print
import androidx.compose.material.icons.filled.Report
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.filled.UnfoldLess
import androidx.compose.material.icons.filled.UnfoldMore
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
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
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.takeWhile
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.time.TimeSource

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
    val chat = LocalChatColors.current
    val services = LocalPlatformServices.current
    var searchOpen by remember(thread?.id) { mutableStateOf(false) }
    var threadSearch by remember(thread?.id) { mutableStateOf("") }
    var activeSearchIndex by remember(thread?.id) { mutableStateOf(0) }
    var detailsOpen by remember(thread?.id) { mutableStateOf(false) }
    var readerMessage by remember(thread?.id) { mutableStateOf<MessageBody?>(null) }
    // Messages whose remote content the reader revealed by hand. Scoped to the
    // open thread: a reveal is for this reading of this message, where trusting
    // the sender is the decision that outlives it.
    var revealedRemote by remember(thread?.id) { mutableStateOf(emptySet<String>()) }
    var galleryIndex by remember(thread?.id) { mutableStateOf<Int?>(null) }
    var htmlGalleryImage by remember(thread?.id) { mutableStateOf<jp.nonbili.meron.shared.ThreadGalleryImage?>(null) }
    var moveDialogOpen by remember(thread?.id) { mutableStateOf(false) }
    var copyDialogOpen by remember(thread?.id) { mutableStateOf(false) }
    val printThread = rememberPrintThread(preferHtml)
    val printError = tr("chat.couldNotPrintThread")
    var printing by remember(thread?.id) { mutableStateOf(false) }
    val printScope = rememberCoroutineScope()
    var overflowOpen by remember(thread?.id) { mutableStateOf(false) }
    // The feed's name while it is being edited; null while the dialog is closed.
    var feedName by remember(thread?.id) { mutableStateOf<String?>(null) }
    // The feed's folder while it is being picked; null while the dialog is closed.
    var feedFolder by remember(thread?.id) { mutableStateOf<String?>(null) }
    // Its state is kept by the caller: ThreadScreen is at the compiler's
    // limit for flow analysis, and one more local tips it over.
    FeedMoveDialog(feedMove)
    val filedIn = thread?.folder?.takeUnless { it.equals(INBOX_FOLDER, ignoreCase = true) }.orEmpty()
    feedFolder?.let { folder ->
        FeedFolderDialog(
            folder = folder,
            inboxName = feedInboxName,
            folders = feedFolderChoices(filedIn, feedFolders),
            onFolderChange = { feedFolder = it },
            onSave = {
                feedFolder = null
                if (folder.trim() != filedIn) onSetFeedFolder?.invoke(folder.trim())
            },
            onDismiss = { feedFolder = null },
        )
    }
    feedName?.let { name ->
        RenameFeedDialog(
            name = name,
            onNameChange = { feedName = it },
            onSave = {
                feedName = null
                // Saving the name it already has is a no-op, not a rename.
                if (name.trim() != thread?.subject?.trim()) onRenameFeed?.invoke(name.trim())
            },
            onDismiss = { feedName = null },
        )
    }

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

    // Deleting from Trash or Drafts, or deleting a feed (a feed's archive),
    // can't be undone: those ask first, from the bar, the ⋯ menu and the footer
    // alike. Archive and move to Trash stay one tap.
    var confirmDelete by remember(thread?.id) { mutableStateOf(false) }
    var confirmFeedDelete by remember(thread?.id) { mutableStateOf(false) }
    val deletesForever = thread?.folderRole == "trash" || thread?.folderRole == "drafts"
    if (confirmDelete) {
        MeronAlertDialog(
            onDismissRequest = { confirmDelete = false },
            title = { Text(deleteLabel) },
            text = { Text(tr("chat.deleteConversationForeverText")) },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmDelete = false
                        onDelete()
                    },
                ) {
                    Text(deleteLabel, color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmDelete = false }) { Text(tr("buttons.cancel")) }
            },
        )
    }
    if (confirmFeedDelete) {
        MeronAlertDialog(
            onDismissRequest = { confirmFeedDelete = false },
            title = { Text(tr("feeds.actions.confirmDelete")) },
            text = { Text(tr("feeds.deleteHint")) },
            confirmButton = {
                TextButton(
                    onClick = {
                        confirmFeedDelete = false
                        onArchive()
                    },
                ) {
                    Text(tr("buttons.delete"), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { confirmFeedDelete = false }) { Text(tr("buttons.cancel")) }
            },
        )
    }

    fun runToolbarAction(action: ConversationToolbarAction) {
        when (action) {
            ConversationToolbarAction.Archive -> {
                if (isRss) confirmFeedDelete = true else onArchive()
            }

            ConversationToolbarAction.Spam -> {
                onMarkAsSpam?.invoke()
            }

            ConversationToolbarAction.Delete -> {
                if (deletesForever) confirmDelete = true else onDelete()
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
                searchOpen = !searchOpen
            }

            ConversationToolbarAction.MoveTo -> {
                loadTransferFolders()
                moveDialogOpen = true
            }

            ConversationToolbarAction.CopyTo -> {
                loadTransferFolders()
                copyDialogOpen = true
            }

            ConversationToolbarAction.Print -> {
                if (printing || thread == null) return
                printing = true
                val subject = thread.subject
                printScope.launch {
                    try {
                        printThread(subject, loadPrintMessages())
                    } catch (error: kotlinx.coroutines.CancellationException) {
                        throw error
                    } catch (_: Exception) {
                        onPrintError(printError)
                    } finally {
                        printing = false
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
    val barReserved = (4 + 4 + 48) * 2 + 8 + (if (printing) 32 else 0)
    val barActionRoom = ((barWidth - barReserved.dp) / 48.dp).toInt().coerceAtLeast(0)
    val pinnedActions = toolbar.filter(::toolbarActionAvailable).take(barActionRoom)

    fun inMenu(action: ConversationToolbarAction) = action !in pinnedActions && toolbarActionAvailable(action)

    fun menuAction(action: ConversationToolbarAction) {
        overflowOpen = false
        runToolbarAction(action)
    }

    // A menu row for an action that needs nothing beyond its icon and name.
    @Composable
    fun menuItem(action: ConversationToolbarAction) {
        DropdownMenuItem(
            text = { Text(tr(action.labelKey)) },
            leadingIcon = { Icon(action.icon, contentDescription = null) },
            onClick = { menuAction(action) },
        )
    }

    // The pickers list recent destinations, opened from the menu or the bar.
    LaunchedEffect(overflowOpen || moveDialogOpen || copyDialogOpen, thread?.accountId) {
        if (overflowOpen || moveDialogOpen || copyDialogOpen) loadRecentTransferFolders()
    }
    val closeSearch = {
        threadSearch = ""
        searchOpen = false
    }
    val normalizedSearch = threadSearch.trim().lowercase()
    val currentThreadAccountId = thread?.accountId.orEmpty()
    val currentThreadFolder = thread?.folder.orEmpty()
    // The gallery and the shared-media panel follow the same policy the bodies
    // do, so a blocked image has no tile to open and no slide to land on.
    val remoteAllowed: (MessageBody) -> Boolean = { message ->
        message.crypto?.encrypted != true &&
            (remoteContentPolicy.allows(message.fromAddr.ifBlank { message.from }) || message.id in revealedRemote)
    }
    val galleryImages =
        remember(messages, remoteContentPolicy, revealedRemote) { buildThreadGalleryImages(messages, remoteAllowed) }
    val displayedGalleryImages = galleryImages + listOfNotNull(htmlGalleryImage)
    val mediaItems =
        remember(messages, remoteContentPolicy, revealedRemote) { buildThreadMediaItems(messages, remoteAllowed) }
    val targetMoveFolders =
        remember(currentThreadAccountId, currentThreadFolder, moveFolders) {
            moveFolders.filterNot { folder ->
                folder.accountId.ifBlank { currentThreadAccountId } == currentThreadAccountId && folder.name.equals(currentThreadFolder, ignoreCase = true)
            }
        }
    val targetCopyFolders =
        remember(currentThreadAccountId, currentThreadFolder, copyFolders) {
            copyFolders.filterNot { folder ->
                folder.accountId == currentThreadAccountId && folder.name.equals(currentThreadFolder, ignoreCase = true)
            }
        }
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
    val activeSearchId = searchMatches.getOrNull(activeSearchIndex).orEmpty()
    // Traditional layout only: message ids the user has explicitly expanded or
    // collapsed, overriding the default below. Reset when the thread changes.
    var expandOverrides by remember(thread?.id) { mutableStateOf(emptyMap<String, Boolean>()) }
    // The reader's last expand-all or collapse-all from the menu, null until
    // used. Every message without a toggle of its own follows it, earlier ones
    // loaded afterwards included.
    var expandAll by remember(thread?.id) { mutableStateOf<Boolean?>(null) }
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
        return expandOverrides[message.id]
            // Collapsing all still leaves the newest open: a thread of nothing
            // but summary lines has nothing to read, and it is the one a reply
            // answers.
            ?: expandAll?.let { it || message.id in wasNewest }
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
    val replyOverlayPx by rememberUpdatedState(if (showFooter) replyBarHeightPx else 0)
    var endFollowRequest by remember(thread?.id) { mutableStateOf(0) }
    var followNextLocalSend by remember(thread?.id) { mutableStateOf(false) }
    var keyboardAnchor by remember(thread?.id) { mutableStateOf<Pair<String, Int>?>(null) }
    // Expanding or collapsing a card can dispose the view that holds focus (the
    // tapped card, or its web view), and focus then falls to the next focusable
    // thing, the quick reply, which opens the keyboard. Drop focus first, unless
    // the reply is what the reader is typing in.
    val focusManager = LocalFocusManager.current
    val releaseFocusBeforeToggle = { if (keyboardAnchor == null) focusManager.clearFocus() }
    val currentMessages by rememberUpdatedState(messages)
    val currentHeaderItemCount by rememberUpdatedState(threadHeaderItemCount(canLoadOlder || loadingOlder))

    // The one list item the conversation holds at the top of the viewport, and
    // the sole owner of the scroll while it does. Both the open positioning and
    // an expanded message publish their target here rather than driving the
    // list themselves: a single slot means expanding a message during the open
    // settle window supersedes that positioning — cancelling it outright —
    // instead of the two pulling the list in different directions on every
    // layout change. Cleared once the anchor is released.
    var anchorItem by remember(thread?.id) { mutableStateOf<ThreadListAnchor?>(null) }

    fun requestEndFollow() {
        // Following the end takes the list over from whatever message was being
        // held at the top; left running, the two would pull it opposite ways on
        // every layout change.
        anchorItem = null
        endFollowRequest += 1
    }

    LaunchedEffect(endFollowRequest) {
        if (endFollowRequest == 0) return@LaunchedEffect
        // IME resize and asynchronously measured message bodies can both move
        // the end after the first scroll. Follow layout changes briefly, unless
        // the user takes over by dragging the conversation.
        withTimeoutOrNull(1_000) {
            coroutineScope {
                val follower =
                    launch {
                        snapshotFlow {
                            listState.layoutInfo.run { totalItemsCount to visibleItemsInfo.map { Triple(it.index, it.offset, it.size) } }
                        }.distinctUntilChanged()
                            .collect {
                                val last = listState.layoutInfo.totalItemsCount - 1
                                if (last >= 0) listState.scrollToItem(last)
                            }
                    }
                listState.interactionSource.interactions.first { it is DragInteraction.Start }
                follower.cancel()
            }
        }
    }
    // Expand all / collapse all with the reader at the end of the thread. The
    // list holds the item at the top of the screen, which in a short thread is
    // the first summary line, so everything above the newest message opening
    // would carry the reader off to the start. They were reading the newest
    // message, which neither action collapses: hold the end instead, while the
    // bodies settle, unless the reader drags or a message anchor (a summary
    // tapped open) takes the list over.
    var endHoldRequest by remember(thread?.id) { mutableStateOf(0) }
    LaunchedEffect(endHoldRequest) {
        if (endHoldRequest == 0) return@LaunchedEffect
        anchorItem = null
        withTimeoutOrNull(THREAD_OPEN_ANCHOR_WINDOW_MS) {
            coroutineScope {
                val holder =
                    launch {
                        // Null once an anchor is set, which ends the hold.
                        snapshotFlow {
                            if (anchorItem != null) null else listState.layoutInfo.visibleItemsInfo.map { it.index to it.size }
                        }.distinctUntilChanged()
                            .takeWhile { it != null }
                            .collect {
                                if (!listState.canScrollForward) return@collect
                                val last = listState.layoutInfo.totalItemsCount - 1
                                if (last < 0) return@collect
                                // To the newest message's top, then on to the
                                // end: its bottom is what was on screen.
                                listState.scrollToItem(last)
                                val info = listState.layoutInfo
                                val lastSize = info.visibleItemsInfo.lastOrNull()?.size ?: 0
                                listState.scrollBy((lastSize + info.viewportEndOffset).toFloat())
                            }
                    }
                val dragWatch =
                    launch {
                        listState.interactionSource.interactions.first { it is DragInteraction.Start }
                        holder.cancel()
                    }
                holder.join()
                dragWatch.cancel()
            }
        }
    }
    LaunchedEffect(messages.lastOrNull()?.id) {
        if (!followNextLocalSend || messages.lastOrNull()?.id?.startsWith("local-send-") != true) return@LaunchedEffect
        followNextLocalSend = false
        requestEndFollow()
    }
    LaunchedEffect(keyboardAnchor) {
        val (messageId, bottomGapPx) = keyboardAnchor ?: return@LaunchedEffect
        coroutineScope {
            val anchor =
                launch {
                    snapshotFlow {
                        val info = listState.layoutInfo
                        val messageIndex = currentMessages.indexOfFirst { it.id == messageId }
                        Triple(
                            info.viewportStartOffset to info.viewportEndOffset - replyOverlayPx,
                            info.visibleItemsInfo.map { ListItemGeometry(it.index, it.offset, it.size) },
                            messageIndex.takeIf { it >= 0 }?.plus(currentHeaderItemCount),
                        )
                    }.distinctUntilChanged()
                        .collect { (viewport, visible, targetIndex) ->
                            targetIndex ?: return@collect
                            val item = visible.firstOrNull { it.index == targetIndex }
                            if (item == null) {
                                listState.scrollToItem(targetIndex)
                                return@collect
                            }
                            val desiredBottom = viewport.second - bottomGapPx
                            val correction = item.offset + item.size - desiredBottom
                            if (kotlin.math.abs(correction) > 1) listState.scrollBy(correction.toFloat())
                        }
                }
            listState.interactionSource.interactions.first { it is DragInteraction.Start }
            anchor.cancel()
        }
    }
    // Message the reader just expanded by tapping its summary. Expanding in
    // place leaves the body wherever the tap happened to be; bring its header
    // to the top of the viewport so the message reads from its beginning.
    var scrollToExpandedId by remember(thread?.id) { mutableStateOf<String?>(null) }
    LaunchedEffect(anchorItem) {
        val anchorTo = anchorItem ?: return@LaunchedEffect
        // Resolved fresh on every scroll rather than captured once: loading an
        // older page prepends messages and can drop the load-older row, which
        // shifts every list index. A held index would anchor whichever message
        // slid into that slot.

        fun targetIndex(): Int? =
            currentMessages
                .indexOfFirst { it.id == anchorTo.messageId }
                .takeIf { it >= 0 }
                ?.plus(currentHeaderItemCount)
        try {
            val target = targetIndex()
            if (target != null) {
                if (anchorTo.animated) listState.animateScrollToItem(target) else listState.scrollToItem(target)
            }
            // HTML bubbles measure their bodies asynchronously in a WebView, so
            // at this point the list may still be the height it had before and
            // the scroll above silently clamps against its end. Keep
            // re-anchoring while item sizes settle (desktop does the same with
            // a ResizeObserver); stop as soon as the user drags, or after the
            // settle window.
            withTimeoutOrNull(THREAD_OPEN_ANCHOR_WINDOW_MS) {
                coroutineScope {
                    val anchor =
                        launch {
                            snapshotFlow { listState.layoutInfo.visibleItemsInfo.map { it.index to it.size } }
                                .distinctUntilChanged()
                                .collect { targetIndex()?.let { listState.scrollToItem(it) } }
                        }
                    listState.interactionSource.interactions.first { it is DragInteraction.Start }
                    anchor.cancel()
                }
            }
        } finally {
            // In `finally` because a drag arriving mid-animation cancels the
            // scroll with a CancellationException, and an anchor left set with
            // nothing driving it would block the auto-load arming below
            // forever. Only ever releases its own anchor: a newer one cancelled
            // this effect precisely to take the list over.
            if (anchorItem == anchorTo) anchorItem = null
        }
    }
    BackHandler(
        enabled = active && searchOpen && !detailsOpen && readerMessage == null && galleryIndex == null,
        onBack = closeSearch,
    )
    // One-shot positioning when the thread's messages first arrive, mirroring
    // desktop: jump to the first unread message, or the newest when all read.
    var openScrollPositioned by remember(thread?.id) { mutableStateOf(false) }
    var autoLoadOlderArmed by remember(thread?.id) { mutableStateOf(false) }
    LaunchedEffect(thread?.id, messages.isEmpty()) {
        if (openScrollPositioned || messages.isEmpty()) return@LaunchedEffect
        openScrollPositioned = true
        val target = threadOpenScrollIndex(messages, hasLoadOlderRow = canLoadOlder || loadingOlder)
        val targetId = target?.let { messages.getOrNull(it - threadHeaderItemCount(canLoadOlder || loadingOlder))?.id }
        if (targetId == null) {
            autoLoadOlderArmed = true
            return@LaunchedEffect
        }
        anchorItem = ThreadListAnchor(targetId, animated = false)
        // Scrolling near the top is what asks for the older page, so hold that
        // off until the anchoring has finished moving the list — including when
        // an expanded message took the anchor over in the meantime.
        snapshotFlow { anchorItem }.first { it == null }
        autoLoadOlderArmed = true
    }
    val currentOnLoadOlder by rememberUpdatedState(onLoadOlder)
    // Keyed on [active] too: a page positioned while beside the open one starts
    // watching once it is swiped over to.
    LaunchedEffect(thread?.id, active, autoLoadOlderArmed, canLoadOlder, loadingOlder) {
        if (thread == null || !active || !autoLoadOlderArmed || !canLoadOlder || loadingOlder) return@LaunchedEffect
        snapshotFlow { listState.firstVisibleItemIndex }
            .distinctUntilChanged()
            .first { firstVisibleIndex -> firstVisibleIndex <= THREAD_LOAD_OLDER_ITEM_INDEX }
        currentOnLoadOlder()
    }
    // Mark messages read as their bubbles scroll past the top of the viewport,
    // and the whole thread once the view reaches the bottom — desktop's
    // scroll-driven read marking (useConversationScroll.ts) on mobile. Marked
    // ids are remembered per open so each is sent at most once.
    val currentOnMessagesRead by rememberUpdatedState(onMessagesRead)
    val currentOnViewedToBottom by rememberUpdatedState(onViewedToBottom)
    if (thread != null && active) {
        val density = LocalDensity.current
        // Out of sight (app in the background, screen off) nothing is being
        // read: leaving drops any message still waiting out its delay.
        val resumed =
            LocalLifecycleOwner.current.lifecycle
                .currentStateAsState()
                .value
                .isAtLeast(Lifecycle.State.RESUMED)
        val markedReadIds = remember(thread.id) { mutableSetOf<String>() }
        var viewedToBottomSent by remember(thread.id) { mutableStateOf(false) }
        // Messages the reader turned unread by hand, held out of scroll marking
        // until they leave the viewport — otherwise the next layout change
        // (rotation, a body finishing its measurement, older messages loading)
        // marks them read again and the action looks like it did nothing.
        val heldUnreadIds = remember(thread.id) { mutableSetOf<String>() }
        val previousUnread = remember(thread.id) { mutableMapOf<String, Boolean>() }
        for (id in manualUnreadIds(messages, previousUnread)) {
            heldUnreadIds += id
            // Forget that it was ever marked read, so revisiting the thread and
            // reading it again marks it read as usual.
            markedReadIds -= id
        }
        // A message that is no longer unread has nothing left to protect —
        // the reader marked it read again, or the request rolled back. Holding
        // its id would keep the whole-thread marking below switched off for
        // every other message too.
        heldUnreadIds.retainAll { id -> messages.any { it.id == id && it.unread } }
        messages.forEach { previousUnread[it.id] = it.unread }
        LaunchedEffect(thread.id, markAsReadAfter, autoReadActive, resumed) {
            if (!autoReadActive || !resumed || markAsReadAfter < 0) return@LaunchedEffect
            // The delay runs per message from when it becomes readable, and
            // reaching the bottom waits it out too before marking the thread.
            val dwell = ReadDwell(markAsReadAfter * 1_000L)
            val clock = TimeSource.Monotonic.markNow()
            val topSlackPx = with(density) { 24.dp.roundToPx() }
            val bottomSlackPx = with(density) { 160.dp.roundToPx() }
            // The messages are observed with the geometry: one turning unread
            // (or arriving) where the layout does not move still starts its wait.
            snapshotFlow {
                val info = listState.layoutInfo
                Triple(
                    ThreadScrollSnapshot(
                        firstVisibleIndex = listState.firstVisibleItemIndex,
                        visible = info.visibleItemsInfo.map { ListItemGeometry(it.index, it.offset, it.size) },
                        totalItemCount = info.totalItemsCount,
                        viewportEndOffset = info.viewportEndOffset - replyOverlayPx,
                        visibleKeys = info.visibleItemsInfo.map { it.key },
                    ),
                    currentMessages,
                    currentHeaderItemCount,
                )
            }.collectLatest { (snapshot, msgs, headerItemCount) ->
                // A new snapshot cancels the wait below and measures again, so
                // a message that leaves the view before its time is up drops out.
                while (true) {
                    if (msgs.isEmpty()) return@collectLatest
                    // Wait for the layout of this list; its arrival emits again.
                    if (!layoutMatchesMessages(snapshot, headerItemCount, msgs.map { it.id })) return@collectLatest
                    // A held message is released once it is out of view; reading it
                    // again then marks it read like any other.
                    val visibleIndices = snapshot.visible.mapTo(mutableSetOf()) { it.index }
                    heldUnreadIds.removeAll { id ->
                        val messageIndex = msgs.indexOfFirst { it.id == id }
                        messageIndex < 0 || (messageIndex + headerItemCount) !in visibleIndices
                    }
                    val readableIds =
                        readMessageIndices(
                            visible = snapshot.visible,
                            firstVisibleIndex = snapshot.firstVisibleIndex,
                            headerItemCount = headerItemCount,
                            messageCount = msgs.size,
                            topSlackPx = topSlackPx,
                            viewportEndOffset = snapshot.viewportEndOffset,
                        ).mapNotNull { msgs.getOrNull(it) }
                            // A body still loading (or failed) shows only a short
                            // placeholder, which fits on screen without having been
                            // read. It is marked once the body lands and relayouts.
                            .filter { it.unread && !it.bodyMissing }
                            .map { it.id }
                            .filter { it !in heldUnreadIds && it !in markedReadIds }
                    val atBottom =
                        listViewedToBottom(
                            visible = snapshot.visible,
                            totalItemCount = snapshot.totalItemCount,
                            viewportEndOffset = snapshot.viewportEndOffset,
                            bottomSlackPx = bottomSlackPx,
                        )
                    // Reaching the bottom marks the whole thread read — including
                    // messages on older pages that are not loaded — so it has to
                    // stand down while a hand-unread message is on screen, or it
                    // undoes the action the held set just protected. It resumes as
                    // soon as that message scrolls out of view.
                    // It also waits for placeholder bodies, for the same reason.
                    val bottomReadable =
                        atBottom &&
                            heldUnreadIds.isEmpty() &&
                            msgs.none { it.unread && it.bodyMissing } &&
                            (!viewedToBottomSent || msgs.any { it.unread })
                    // Keyed by the oldest and newest loaded message, so mail
                    // arriving, or an older page loading, while the view sits at
                    // the bottom waits out the delay afresh.
                    val bottomKey = VIEWED_TO_BOTTOM_KEY + msgs.first().id + "\u0000" + msgs.last().id
                    val now = clock.elapsedNow().inWholeMilliseconds
                    val due = dwell.update(if (bottomReadable) readableIds + bottomKey else readableIds, now)
                    val readIds = due.filter { it != bottomKey && markedReadIds.add(it) }
                    if (readIds.isNotEmpty()) currentOnMessagesRead(readIds)
                    if (bottomKey in due) {
                        viewedToBottomSent = true
                        currentOnViewedToBottom()
                    }
                    delay(dwell.nextDueInMs(now) ?: return@collectLatest)
                }
            }
        }
    }
    LaunchedEffect(normalizedSearch) {
        activeSearchIndex = 0
    }
    LaunchedEffect(searchMatches.size, activeSearchIndex) {
        if (activeSearchIndex >= searchMatches.size) activeSearchIndex = 0
    }
    LaunchedEffect(scrollToExpandedId, canLoadOlder, loadingOlder) {
        val id = scrollToExpandedId ?: return@LaunchedEffect
        scrollToExpandedId = null
        // The body the tap just revealed has not been measured yet, so the
        // anchor above — not a one-off scroll here — is what gets the header to
        // the top and keeps it there while the body grows into place.
        anchorItem = ThreadListAnchor(id, animated = true)
    }
    LaunchedEffect(activeSearchId, canLoadOlder, loadingOlder) {
        if (activeSearchId.isBlank()) return@LaunchedEffect
        val messageIndex = messages.indexOfFirst { it.id == activeSearchId }
        if (messageIndex >= 0) {
            listState.animateScrollToItem(messageIndex + threadHeaderItemCount(canLoadOlder || loadingOlder))
        }
    }

    fun goToSearchMatch(delta: Int) {
        if (searchMatches.isEmpty()) return
        val next = activeSearchIndex + delta
        activeSearchIndex =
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
            onReveal = { revealedRemote = revealedRemote + message.id },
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
        galleryIndexForAttachment(attachment)?.let { galleryIndex = it } ?: onOpenAttachment(attachment)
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
            galleryIndex = idx
        } else if (boundedRemoteImageActions && (normalized.startsWith("https://") || normalized.startsWith("http://"))) {
            // HTML-only feed pictures need not appear in the attachment list.
            val attachment = remoteHtmlImageAttachment(normalized)
            htmlGalleryImage =
                jp.nonbili.meron.shared
                    .ThreadGalleryImage(attachment, normalized, attachment.filename, "")
            galleryIndex = galleryImages.size
        } else {
            services.openUrl(normalized)
        }
    }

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
                        if (searchOpen) {
                            ConversationSearchChip(
                                query = threadSearch,
                                onQueryChange = { threadSearch = it },
                                matchLabel = if (normalizedSearch.isBlank()) "" else "${if (searchMatches.isEmpty()) 0 else activeSearchIndex + 1}/${searchMatches.size}",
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
                            if (searchOpen) {
                                IconButton(onClick = closeSearch) {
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
                        if (!searchOpen) {
                            FloatingBarChip(RoundedCornerShape(50), Modifier.padding(end = 4.dp)) {
                                if (printing) CircularProgressIndicator(Modifier.padding(start = 12.dp).size(20.dp))
                                // The actions pinned in Settings, in their order.
                                pinnedActions.forEach { action ->
                                    IconButton(
                                        onClick = { runToolbarAction(action) },
                                        enabled = action != ConversationToolbarAction.Print || (!printing && thread != null),
                                    ) {
                                        when (action) {
                                            ConversationToolbarAction.Star -> {
                                                Icon(
                                                    if (thread?.starred == true) Icons.Filled.Star else Icons.Filled.StarBorder,
                                                    contentDescription = tr("chat.star"),
                                                    tint = if (thread?.starred == true) chat.star else MaterialTheme.colorScheme.onSurfaceVariant,
                                                )
                                            }

                                            ConversationToolbarAction.Archive -> {
                                                Icon(
                                                    if (isRss) Icons.Filled.Delete else Icons.Filled.Archive,
                                                    contentDescription = if (isRss) tr("feeds.actions.deleteFeed") else tr("threads.actions.archiveThread"),
                                                )
                                            }

                                            ConversationToolbarAction.Delete -> {
                                                Icon(action.icon, contentDescription = deleteLabel)
                                            }

                                            else -> {
                                                Icon(action.icon, contentDescription = tr(action.labelKey))
                                            }
                                        }
                                    }
                                }
                                Box {
                                    IconButton(onClick = { overflowOpen = true }) {
                                        Icon(Icons.Filled.MoreVert, contentDescription = tr("chat.moreActions"))
                                    }
                                    MeronDropdownMenu(expanded = overflowOpen, onDismissRequest = { overflowOpen = false }) {
                                        // Whatever is not pinned to the bar stays here.
                                        if (inMenu(ConversationToolbarAction.Star)) {
                                            DropdownMenuItem(
                                                text = { Text(if (thread?.starred == true) tr("chat.unstar") else tr("chat.star")) },
                                                leadingIcon = {
                                                    Icon(
                                                        if (thread?.starred == true) Icons.Filled.Star else Icons.Filled.StarBorder,
                                                        contentDescription = null,
                                                        tint = if (thread?.starred == true) chat.star else LocalContentColor.current,
                                                    )
                                                },
                                                onClick = { menuAction(ConversationToolbarAction.Star) },
                                            )
                                        }
                                        if (inMenu(ConversationToolbarAction.Tags)) {
                                            menuItem(ConversationToolbarAction.Tags)
                                        }
                                        if (inMenu(ConversationToolbarAction.Tasks)) {
                                            menuItem(ConversationToolbarAction.Tasks)
                                        }
                                        if (inMenu(ConversationToolbarAction.Archive)) {
                                            DropdownMenuItem(
                                                text = { Text(if (isRss) tr("feeds.actions.deleteFeed") else tr("threads.actions.archiveThread")) },
                                                leadingIcon = { Icon(if (isRss) Icons.Filled.Delete else Icons.Filled.Archive, contentDescription = null) },
                                                onClick = { menuAction(ConversationToolbarAction.Archive) },
                                            )
                                        }
                                        if (inMenu(ConversationToolbarAction.Spam)) {
                                            MarkAsSpamMenuItem { menuAction(ConversationToolbarAction.Spam) }
                                        }
                                        if (isRss && onRenameFeed != null && thread != null) {
                                            DropdownMenuItem(
                                                text = { Text(tr("mobile.actions.renameFeed")) },
                                                leadingIcon = { Icon(Icons.Filled.Edit, contentDescription = null) },
                                                onClick = {
                                                    overflowOpen = false
                                                    feedName = thread.subject
                                                },
                                            )
                                        }
                                        FeedMoveMenuItem(feedMove) {
                                            overflowOpen = false
                                            onRequestFeedMoveTargets()
                                        }
                                        if (isRss && onSetFeedFolder != null && thread != null) {
                                            DropdownMenuItem(
                                                text = { Text(tr("feeds.folder")) },
                                                leadingIcon = { Icon(Icons.Filled.Folder, contentDescription = null) },
                                                onClick = {
                                                    overflowOpen = false
                                                    onRequestFeedMoveTargets()
                                                    feedFolder = filedIn
                                                },
                                            )
                                        }
                                        if (inMenu(ConversationToolbarAction.Search)) {
                                            menuItem(ConversationToolbarAction.Search)
                                        }
                                        DropdownMenuItem(
                                            text = { Text(if (isRss) tr("chat.feedDetails") else tr("chat.conversationDetails")) },
                                            leadingIcon = { Icon(Icons.Filled.Info, contentDescription = null) },
                                            onClick = {
                                                overflowOpen = false
                                                detailsOpen = true
                                            },
                                        )
                                        expandAllAction?.let { expand ->
                                            DropdownMenuItem(
                                                text = { Text(if (expand) tr("chat.expandAll") else tr("chat.collapseAll")) },
                                                leadingIcon = {
                                                    Icon(
                                                        if (expand) Icons.Filled.UnfoldMore else Icons.Filled.UnfoldLess,
                                                        contentDescription = null,
                                                    )
                                                },
                                                onClick = {
                                                    overflowOpen = false
                                                    releaseFocusBeforeToggle()
                                                    // The list keeps the message at the top of
                                                    // the screen where it is as the rows
                                                    // around it change height — or, for a
                                                    // reader at the end, the end.
                                                    if (!listState.canScrollForward) endHoldRequest += 1
                                                    expandOverrides = emptyMap()
                                                    wasNewest.clear()
                                                    expandAll = expand
                                                },
                                            )
                                        }
                                        if (!isRss) {
                                            if (inMenu(ConversationToolbarAction.Print)) {
                                                DropdownMenuItem(
                                                    text = { Text(tr("chat.actions.printThread")) },
                                                    leadingIcon = { Icon(Icons.Filled.Print, contentDescription = null) },
                                                    trailingIcon = { if (printing) CircularProgressIndicator(Modifier.size(16.dp)) },
                                                    enabled = !printing && thread != null,
                                                    onClick = { menuAction(ConversationToolbarAction.Print) },
                                                )
                                            }
                                            // Without the reply bar (the conversation-footer
                                            // setting), the plain reply needs a home too: the
                                            // traditional layout's rows don't open the reader.
                                            if (conversationFooter != ConversationFooter.Reply && conversationReplyTarget != null) {
                                                DropdownMenuItem(
                                                    text = { Text(tr("chat.actions.reply")) },
                                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.Reply, contentDescription = null) },
                                                    onClick = {
                                                        overflowOpen = false
                                                        onReplyToMessage(conversationReplyTarget)
                                                    },
                                                )
                                            }
                                            // Hidden when the reply target has no other
                                            // recipients: a reply-all identical to the
                                            // reply is a second name for the same action.
                                            if (canReplyAllToThread) {
                                                DropdownMenuItem(
                                                    text = { Text(tr("chat.actions.replyAll")) },
                                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.ReplyAll, contentDescription = null) },
                                                    onClick = {
                                                        overflowOpen = false
                                                        onReplyAll()
                                                    },
                                                )
                                            }
                                            DropdownMenuItem(
                                                text = { Text(if (preferHtml) tr("chat.viewAsPlainText") else tr("chat.viewAsHtml")) },
                                                leadingIcon = { Icon(Icons.Filled.Code, contentDescription = null) },
                                                onClick = {
                                                    overflowOpen = false
                                                    onPreferHtmlChange(!preferHtml)
                                                },
                                            )
                                            if (inMenu(ConversationToolbarAction.MoveTo)) {
                                                menuItem(ConversationToolbarAction.MoveTo)
                                            }
                                            if (inMenu(ConversationToolbarAction.CopyTo)) {
                                                menuItem(ConversationToolbarAction.CopyTo)
                                            }
                                            if (inMenu(ConversationToolbarAction.Delete)) {
                                                DropdownMenuItem(
                                                    text = { Text(deleteLabel, color = MaterialTheme.colorScheme.error) },
                                                    leadingIcon = { Icon(Icons.Filled.Delete, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
                                                    onClick = { menuAction(ConversationToolbarAction.Delete) },
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    },
                    // See-through: the conversation scrolls on under the bar,
                    // between its floating chips, and under the status bar.
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent, scrolledContainerColor = Color.Transparent),
                )
            },
            snackbarHost = { SnackbarHost(snackbarHost) },
        ) { innerPadding ->
            val layoutDirection = LocalLayoutDirection.current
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
            if (moveDialogOpen && thread != null) {
                MoveThreadDialog(
                    threads = listOf(thread),
                    folders = targetMoveFolders,
                    accounts = transferAccounts,
                    recentTransfers = recentTransfers,
                    onMove = { folder ->
                        moveDialogOpen = false
                        onMoveToFolder(folder)
                    },
                    onCreateAndMove = { name ->
                        moveDialogOpen = false
                        onCreateFolderAndMove(name)
                    },
                    onDismiss = { moveDialogOpen = false },
                )
            }
            if (copyDialogOpen && thread != null) {
                CopyThreadDialog(
                    threads = listOf(thread),
                    folders = targetCopyFolders,
                    accounts = transferAccounts,
                    recentTransfers = recentTransfers,
                    onCopy = { folder ->
                        copyDialogOpen = false
                        onCopyToFolder(folder)
                    },
                    onDismiss = { copyDialogOpen = false },
                )
            }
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
                val swipeOpen = !searchOpen && !detailsOpen && readerMessage == null && galleryIndex == null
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
                        val traditional = conversationLayout == ConversationLayout.Traditional
                        val sidePadding = if (traditional) 8.dp else 12.dp
                        val edgePadding = if (traditional) 8.dp else 16.dp
                        // The last message scrolls clear of the reply card,
                        // whose own top margin is the gap between the two.
                        val replyBarHeight = with(LocalDensity.current) { replyOverlayPx.toDp() }
                        LazyColumn(
                            Modifier
                                .fillMaxSize()
                                .readerHazeSource(hazeState, zIndex = 1f)
                                .appScrollbar(listState),
                            state = listState,
                            contentPadding =
                                PaddingValues(
                                    start = sidePadding,
                                    end = sidePadding,
                                    top = underBar + edgePadding,
                                    // The reply card's measured height takes in the navigation bar.
                                    bottom = if (replyOverlayPx > 0) replyBarHeight else navBarHeight + edgePadding,
                                ),
                            verticalArrangement = Arrangement.spacedBy(if (traditional) 6.dp else 10.dp),
                        ) {
                            // The subject, in full, at the top of the list. It
                            // scrolls away with the messages.
                            item {
                                Text(
                                    (thread?.subject ?: "").ifBlank { tr("threads.noSubject") },
                                    modifier = Modifier.fillMaxWidth().padding(bottom = 4.dp),
                                    fontWeight = FontWeight.Medium,
                                    style = MaterialTheme.typography.titleLarge.copy(fontSize = 18.sp, lineHeight = 24.sp),
                                )
                            }
                            if (canLoadOlder || loadingOlder) {
                                item {
                                    Box(Modifier.fillMaxWidth().padding(bottom = 4.dp), contentAlignment = Alignment.Center) {
                                        if (loadingOlder) {
                                            CircularProgressIndicator(Modifier.size(24.dp))
                                        } else {
                                            OutlinedButton(onClick = onLoadOlder) {
                                                Text(tr("threads.actions.loadMore"))
                                            }
                                        }
                                    }
                                }
                            }
                            items(messages, key = { it.id }) { message ->
                                val outgoing = isOutgoing(message, accountEmail)
                                if (conversationLayout == ConversationLayout.Traditional) {
                                    val expanded = isMessageExpanded(message)
                                    MessageRow(
                                        message = message,
                                        outgoing = outgoing,
                                        preferHtml = preferHtml,
                                        searchQuery = normalizedSearch,
                                        activeSearchMatch = message.id == activeSearchId,
                                        expanded = expanded,
                                        onToggleExpanded = {
                                            releaseFocusBeforeToggle()
                                            expandOverrides = expandOverrides + (message.id to !expanded)
                                            if (!expanded) scrollToExpandedId = message.id
                                        },
                                        actionsEnabled = !isRss,
                                        itemActionsEnabled = true,
                                        showSubject = isRss,
                                        isRss = isRss,
                                        remoteContent = remoteContentFor(message),
                                        onForward = onForward,
                                        onReplyAllToMessage = onReplyAllToMessage,
                                        canReplyAllToMessage = canReplyAllToMessage,
                                        onEditAsNew = onEditAsNew,
                                        onOpenDraft = onOpenDraft,
                                        onToggleRead = onToggleMessageRead,
                                        onToggleStarred = onToggleMessageStarred,
                                        onDelete = onDeleteMessage,
                                        onOpenAttachment = onOpenAttachment,
                                        onSaveAttachment = onSaveAttachment,
                                        loadImageAttachment = loadImageAttachment,
                                        onOpenImageAttachment = ::openGalleryForAttachment,
                                        onOpenHtmlImage = { openGalleryForHtmlSrc(it, message) },
                                        onCopyMessageText = onCopyMessageText,
                                        onComposeTo = onComposeTo,
                                        onOpenUrl = services::openUrl,
                                        onRetryLoad = onRetryLoadMessages,
                                        onRespondToInvite = onRespondToInvite,
                                        onRemoveInviteEvent = onRemoveInviteEvent,
                                        onAddInviteToCalendar = onAddInviteToCalendar,
                                    )
                                } else {
                                    MessageBubble(
                                        message = message,
                                        outgoing = outgoing,
                                        chat = chat,
                                        preferHtml = preferHtml,
                                        searchQuery = normalizedSearch,
                                        activeSearchMatch = message.id == activeSearchId,
                                        actionsEnabled = !isRss,
                                        itemActionsEnabled = true,
                                        showSubject = isRss,
                                        isRss = isRss,
                                        remoteContent = remoteContentFor(message),
                                        onForward = onForward,
                                        onReplyAllToMessage = onReplyAllToMessage,
                                        canReplyAllToMessage = canReplyAllToMessage,
                                        onEditAsNew = onEditAsNew,
                                        onOpenDraft = onOpenDraft,
                                        onToggleRead = onToggleMessageRead,
                                        onToggleStarred = onToggleMessageStarred,
                                        onDelete = onDeleteMessage,
                                        onOpenAttachment = onOpenAttachment,
                                        onSaveAttachment = onSaveAttachment,
                                        loadImageAttachment = loadImageAttachment,
                                        onOpenImageAttachment = ::openGalleryForAttachment,
                                        onOpenHtmlImage = { openGalleryForHtmlSrc(it, message) },
                                        onCopyMessageText = onCopyMessageText,
                                        onComposeTo = onComposeTo,
                                        onOpenMessage = { readerMessage = it },
                                        onOpenUrl = services::openUrl,
                                        onRetryLoad = onRetryLoadMessages,
                                        onRespondToInvite = onRespondToInvite,
                                        onRemoveInviteEvent = onRemoveInviteEvent,
                                        onAddInviteToCalendar = onAddInviteToCalendar,
                                    )
                                }
                            }
                            item(key = "conversation-end") {
                                Spacer(Modifier.height(1.dp))
                            }
                        }
                        // What scrolls on under the status bar and the app bar,
                        // down to the middle of the pinned header while there
                        // is one, is frosted; so is what shows around the reply
                        // card and under the navigation bar, from a line the
                        // card itself covers: below its top margin and the
                        // curve of its corners. Over the list, under the pinned
                        // header and the card.
                        val fadePx = with(LocalDensity.current) { 16.dp.toPx() }
                        val topBandPx =
                            when {
                                // Its measured height takes in the bar it sits below.
                                pinnedHeaderHeightPx > 0 -> underBarPx + (pinnedHeaderHeightPx - underBarPx) / 2

                                else -> underBarPx
                            }
                        val bottomBandPx =
                            if (replyOverlayPx > 0) {
                                with(LocalDensity.current) { replyOverlayPx - (REPLY_CARD_TOP_MARGIN + REPLY_CARD_RADIUS).roundToPx() }
                            } else {
                                with(LocalDensity.current) { navBarHeight.roundToPx() }
                            }
                        FrostedBand(
                            hazeState,
                            heightPx = topBandPx,
                            // Soft where it ends in the open; the pinned header covers its end otherwise.
                            fadeAtBottomPx = if (pinnedHeaderHeightPx > 0) 0f else fadePx,
                            // A little heavier: the status bar's icons sit on it.
                            tintAlpha = 0.4f,
                            modifier = Modifier.align(Alignment.TopCenter),
                        )
                        FrostedBand(
                            hazeState,
                            heightPx = bottomBandPx,
                            fadeAtTopPx = fadePx,
                            modifier = Modifier.align(Alignment.BottomCenter),
                        )
                        // Reading a message taller than the screen scrolls its
                        // header away, and with it the tap target that collapses
                        // the message again. Float a copy of that header at the
                        // top for as long as the message is the one being read.
                        if (traditional) {
                            val density = LocalDensity.current
                            val minRemainingPx = with(density) { 72.dp.roundToPx() }
                            val headerItemCount = threadHeaderItemCount(canLoadOlder || loadingOlder)
                            // Recomputed on every recomposition so the derived
                            // state below never reads a stale expansion map.
                            val expandedFlags by rememberUpdatedState(messages.map(::isMessageExpanded))
                            val pinnedIndex by remember(headerItemCount, messages.size, underBarPx) {
                                derivedStateOf {
                                    val info = listState.layoutInfo
                                    pinnedHeaderMessageIndex(
                                        visible = info.visibleItemsInfo.map { ListItemGeometry(it.index, it.offset, it.size) },
                                        headerItemCount = headerItemCount,
                                        messageCount = expandedFlags.size,
                                        // The bottom of the app bar, not the top of the screen.
                                        viewportStartOffset = info.viewportStartOffset + underBarPx,
                                        minRemainingPx = minRemainingPx,
                                        expanded = { index -> expandedFlags.getOrElse(index) { false } },
                                    )
                                }
                            }
                            val pinnedMessage = pinnedIndex?.let { messages.getOrNull(it) }
                            pinnedMessage?.let { message ->
                                val outgoing = isOutgoing(message, accountEmail)
                                val textColor = MaterialTheme.colorScheme.onSurface
                                DisposableEffect(Unit) { onDispose { pinnedHeaderHeightPx = 0 } }
                                // A card floating on the conversation, drawn
                                // like the reply card at the other end of it.
                                Surface(
                                    color = MaterialTheme.colorScheme.surface,
                                    shape = RoundedCornerShape(16.dp),
                                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f)),
                                    shadowElevation = FLOATING_CARD_ELEVATION,
                                    modifier =
                                        Modifier
                                            .fillMaxWidth()
                                            .onSizeChanged { pinnedHeaderHeightPx = it.height }
                                            .padding(start = 8.dp, end = 8.dp, top = underBar + 6.dp),
                                ) {
                                    Column(Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) {
                                        MessageRowHeader(
                                            compact = true,
                                            message = message,
                                            senderLabel = messageSenderLabel(message, outgoing),
                                            outgoing = outgoing,
                                            isDraft = folderIsDrafts(message.folderId),
                                            isRss = isRss,
                                            textColor = textColor,
                                            mutedColor = textColor.copy(alpha = 0.6f),
                                            remoteContent = remoteContentFor(message),
                                            preferHtml = preferHtml,
                                            searchQuery = normalizedSearch,
                                            actionsEnabled = !isRss,
                                            itemActionsEnabled = true,
                                            onToggleExpanded = {
                                                releaseFocusBeforeToggle()
                                                expandOverrides = expandOverrides + (message.id to false)
                                            },
                                            onForward = onForward,
                                            onReplyAllToMessage = onReplyAllToMessage,
                                            canReplyAllToMessage = canReplyAllToMessage,
                                            onEditAsNew = onEditAsNew,
                                            onOpenDraft = onOpenDraft,
                                            onToggleRead = onToggleMessageRead,
                                            onToggleStarred = onToggleMessageStarred,
                                            onDelete = onDeleteMessage,
                                            onCopyMessageText = onCopyMessageText,
                                            onOpenUrl = services::openUrl,
                                            onComposeTo = onComposeTo,
                                        )
                                    }
                                }
                            }
                        }
                    }
                    // Over the list rather than under it: messages scroll on
                    // behind the card, like desktop's composer.
                    if (showFooter && !showReplyBar) {
                        Box(
                            Modifier
                                .align(Alignment.BottomCenter)
                                .onSizeChanged { replyBarHeightPx = it.height }
                                .padding(bottom = navBarHeight),
                        ) {
                            // Reply and forward open the full editor on the message
                            // the reply bar would answer; delete takes the whole
                            // conversation, as the top bar's does.
                            MessageActionsCard(
                                message = conversationReplyTarget,
                                canReplyAll = conversationReplyTarget?.let(canReplyAllToMessage) ?: false,
                                canForward = conversationReplyTarget?.bodyMissing == false,
                                onReply = { conversationReplyTarget?.let(onReplyToMessage) },
                                onReplyAll = { conversationReplyTarget?.let(onReplyAllToMessage) },
                                onForward = { conversationReplyTarget?.let(onForward) },
                                // Named as the top bar's delete is, except that moving
                                // to Trash is plain "Delete": the icon says where it
                                // goes, and the long wording ("Placer dans la
                                // corbeille") wraps and makes the card taller. One
                                // that can't be undone (Trash, Drafts) keeps its
                                // warning name and asks first.
                                deleteLabel =
                                    if (thread == null || threadDeleteActionKey(thread.folderRole) == "threads.actions.moveToTrash") {
                                        tr("buttons.delete")
                                    } else {
                                        deleteLabel
                                    },
                                onDelete = { runToolbarAction(ConversationToolbarAction.Delete) },
                                modifier = Modifier.padding(start = 12.dp, end = 12.dp, top = REPLY_CARD_TOP_MARGIN, bottom = 12.dp),
                            )
                        }
                    }
                    if (showReplyBar) {
                        // With the keyboard up, the list already stops the
                        // navigation bar's height into it, so the same padding
                        // puts the card right on top of the keyboard.
                        Box(
                            Modifier
                                .align(Alignment.BottomCenter)
                                .onSizeChanged { replyBarHeightPx = it.height }
                                .padding(bottom = navBarHeight),
                        ) {
                            ReplyBar(
                                value = quickReplyBody,
                                onChange = onQuickReplyChange,
                                attachments = quickReplyAttachments,
                                failureMessage = quickReplyFailure,
                                sendShortcutMode = sendShortcutMode,
                                onAttach = onQuickReplyAttach,
                                onRemoveAttachment = onRemoveQuickReplyAttachment,
                                onOpenFullEditor = onOpenFullReply,
                                onFocusChange = { focused ->
                                    keyboardAnchor =
                                        if (focused) {
                                            val info = listState.layoutInfo
                                            bottomVisibleMessageAnchor(
                                                visible = info.visibleItemsInfo.map { ListItemGeometry(it.index, it.offset, it.size) },
                                                headerItemCount = currentHeaderItemCount,
                                                messageCount = messages.size,
                                                viewportStartOffset = info.viewportStartOffset + underBarPx,
                                                viewportEndOffset = info.viewportEndOffset - replyOverlayPx,
                                            )?.let { anchor -> messages.getOrNull(anchor.messageIndex)?.id?.let { it to anchor.bottomGapPx } }
                                        } else {
                                            null
                                        }
                                },
                                onSend = {
                                    keyboardAnchor = null
                                    // The reader's own reply is followed from wherever
                                    // they had scrolled to, unlike mail that arrives.
                                    followNextLocalSend = true
                                    onSendReply()
                                },
                                onRetry = onRetryReply,
                                hasContent = quickReplyHasContent,
                                sending = quickReplySending,
                                fromIdentities = quickReplyFromIdentities,
                                recipients = quickReplyRecipients,
                                selectedFrom = quickReplySelectedFrom,
                                onSelectFrom = onSelectQuickReplyFrom,
                            )
                        }
                    }
                }
            }
        }

        if (detailsOpen) {
            ConversationDetailsScreen(
                subject = thread?.subject?.takeIf { it.isNotBlank() } ?: tr("threads.noSubject"),
                messages = messages,
                mediaItems = mediaItems,
                loadImageAttachment = loadImageAttachment,
                isRss = isRss,
                feedUrl = thread?.feedUrl.orEmpty(),
                ownEmail = accountEmail,
                onBack = { detailsOpen = false },
                onComposeTo = { email ->
                    detailsOpen = false
                    onComposeTo(email)
                },
                onCopy = { label, value ->
                    services.copyText(label, value)
                },
                onOpenAttachment = onOpenAttachment,
                onSaveAttachment = onSaveAttachment,
                onOpenGalleryIndex = { index -> galleryIndex = index },
                onOpenUrl = services::openUrl,
            )
        }

        // Overlay the full-screen message reader when open
        readerMessage?.let { opened ->
            // The thread's own copy while it has one: a body fetched after the
            // reader opened (Forward waits for it) shows up here.
            val reader = messages.firstOrNull { it.id == opened.id } ?: opened
            // The reader answers its message in the full composer, not the reply bar
            // behind it, and closes on the way there as its other replies do.
            val quoter = LocalSelectionQuoter.current
            CompositionLocalProvider(
                LocalInMessageReader provides true,
                LocalSelectionQuoter provides
                    quoter?.let {
                        SelectionQuoter { message, selection, fromReader ->
                            readerMessage = null
                            it.quote(message, selection, fromReader)
                        }
                    },
            ) {
                ProvideQuoteSelection(reader, isRss) {
                    MessageReaderScreen(
                        message = reader,
                        preferHtml = preferHtml,
                        isRss = isRss,
                        actionsEnabled = !isRss,
                        remoteContent = remoteContentFor(reader),
                        onBack = { readerMessage = null },
                        onCopy = { label, value -> services.copyText(label, value) },
                        onComposeTo = { email ->
                            readerMessage = null
                            onComposeTo(email)
                        },
                        onReplyToMessage = { message ->
                            readerMessage = null
                            onReplyToMessage(message)
                        },
                        canReplyAllToMessage = canReplyAllToMessage,
                        onReplyAllToMessage = { message ->
                            readerMessage = null
                            onReplyAllToMessage(message)
                        },
                        onForward = { message ->
                            readerMessage = null
                            onForward(message)
                        },
                        onEditAsNew = { message ->
                            readerMessage = null
                            onEditAsNew(message)
                        },
                        onDelete = { message ->
                            readerMessage = null
                            onDeleteMessage(message)
                        },
                        onOpenAttachment = onOpenAttachment,
                        onSaveAttachment = onSaveAttachment,
                        loadImageAttachment = loadImageAttachment,
                        onOpenImageAttachment = ::openGalleryForAttachment,
                        onOpenHtmlImage = { openGalleryForHtmlSrc(it, reader) },
                        onOpenUrl = services::openUrl,
                    )
                }
            }
        }
        galleryIndex?.let { index ->
            if (displayedGalleryImages.getOrNull(index) != null) {
                ThreadImageGallery(
                    images = displayedGalleryImages,
                    index = index,
                    onIndexChange = { galleryIndex = it },
                    onClose = {
                        galleryIndex = null
                        htmlGalleryImage = null
                    },
                    onSave = onSaveAttachment,
                    onShare = onShareImageAttachment,
                    onCopy = onCopyImageAttachment,
                    loadImageAttachment = loadImageAttachment,
                )
            }
        }
    }
}

/** The folders a feed can be filed in: the one it is in shows even before
 *  the account's list loads. */
private fun feedFolderChoices(
    filedIn: String,
    folders: List<String>,
): List<String> = if (filedIn.isNotEmpty() && filedIn !in folders) listOf(filedIn) + folders else folders

/** A feed's "Move to" item, where it has anywhere to go; [onClick] closes the menu. */
@Composable
private fun FeedMoveMenuItem(
    move: FeedMove?,
    onClick: () -> Unit,
) {
    if (move == null || move.targets.isEmpty()) return
    DropdownMenuItem(
        text = { Text(tr("threads.actions.moveTo")) },
        leadingIcon = { Icon(Icons.AutoMirrored.Filled.DriveFileMove, contentDescription = null) },
        onClick = {
            onClick()
            move.setOpen(true)
        },
    )
}
