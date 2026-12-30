package jp.nonbili.meron.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.interaction.DragInteraction
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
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
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.DriveFileMove
import androidx.compose.material.icons.automirrored.filled.PlaylistAddCheck
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.ReplyAll
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Print
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.filled.Tune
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
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import dev.chrisbanes.haze.HazeState
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.folderIsDrafts
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.takeWhile
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.time.TimeSource

/**
 * The conversation screen's own state, reset when another thread opens.
 * Kept out of [ThreadScreen]'s locals: the Kotlin compiler analyses a function
 * and every lambda in it as one, at a cost that grows faster than the function,
 * and ThreadScreen once grew past what it could afford.
 */
@Stable
internal class ThreadScreenUi {
    var searchOpen by mutableStateOf(false)
    var threadSearch by mutableStateOf("")
    var activeSearchIndex by mutableStateOf(0)
    var detailsOpen by mutableStateOf(false)
    var readerMessage by mutableStateOf<MessageBody?>(null)

    // Messages whose remote content the reader revealed by hand. Scoped to the
    // open thread: a reveal is for this reading of this message, where trusting
    // the sender is the decision that outlives it.
    var revealedRemote by mutableStateOf(emptySet<String>())
    var galleryIndex by mutableStateOf<Int?>(null)
    var htmlGalleryImage by mutableStateOf<jp.nonbili.meron.shared.ThreadGalleryImage?>(null)
    var moveDialogOpen by mutableStateOf(false)
    var copyDialogOpen by mutableStateOf(false)
    var printing by mutableStateOf(false)
    var overflowOpen by mutableStateOf(false)

    // The feed's name while it is being edited; null while the dialog is closed.
    var feedName by mutableStateOf<String?>(null)
    var feedSettingsOpen by mutableStateOf(false)

    // The feed's folder while it is being picked; null while the dialog is closed.
    var feedFolder by mutableStateOf<String?>(null)

    // Deleting from Trash or Drafts, or deleting a feed (a feed's archive),
    // can't be undone: those ask first, from the bar, the ⋯ menu and the footer
    // alike. Archive and move to Trash stay one tap.
    var confirmDelete by mutableStateOf(false)
    var confirmFeedDelete by mutableStateOf(false)

    // Traditional layout only: message ids the user has explicitly expanded or
    // collapsed, overriding the default. Reset when the thread changes.
    var expandOverrides by mutableStateOf(emptyMap<String, Boolean>())

    // The reader's last expand-all or collapse-all from the menu, null until
    // used. Every message without a toggle of its own follows it, earlier ones
    // loaded afterwards included.
    var expandAll by mutableStateOf<Boolean?>(null)

    var endFollowRequest by mutableStateOf(0)
    var followNextLocalSend by mutableStateOf(false)
    var keyboardAnchor by mutableStateOf<Pair<String, Int>?>(null)

    // The one list item the conversation holds at the top of the viewport, and
    // the sole owner of the scroll while it does. Both the open positioning and
    // an expanded message publish their target here rather than driving the
    // list themselves: a single slot means expanding a message during the open
    // settle window supersedes that positioning — cancelling it outright —
    // instead of the two pulling the list in different directions on every
    // layout change. Cleared once the anchor is released.
    var anchorItem by mutableStateOf<ThreadListAnchor?>(null)

    // Expand all / collapse all, or a new reaction, with the reader at the end: see
    // the effect it drives in ThreadScrollEffects.
    var endHoldRequest by mutableStateOf(0)

    // The newest message and how many reactions it last showed, to tell when it
    // gets another.
    var newestReactions: Pair<String?, Int>? = null

    // Message the reader just expanded by tapping its summary. Expanding in
    // place leaves the body wherever the tap happened to be; bring its header
    // to the top of the viewport so the message reads from its beginning.
    var scrollToExpandedId by mutableStateOf<String?>(null)

    // One-shot positioning when the thread's messages first arrive, mirroring
    // desktop: jump to the first unread message, or the newest when all read.
    var openScrollPositioned by mutableStateOf(false)
    var autoLoadOlderArmed by mutableStateOf(false)

    // The quick reply floats over the end of the list, whose viewport runs on
    // underneath it. What the reader can see ends at the card's top, so
    // everything that asks where the viewport ends — read marking, the
    // keyboard anchor — takes the card's height off first.
    var replyBarHeightPx by mutableIntStateOf(0)

    // The header pinned over a long message, its top gap included; zero while
    // nothing is pinned.
    var pinnedHeaderHeightPx by mutableIntStateOf(0)

    // Which messages were unread when they first appeared. Scroll-driven read
    // marking clears `unread` while the user reads, so a default derived from
    // the live flag would collapse an open message out from under them — and
    // reaching the bottom, which marks the whole thread read, would collapse
    // every one of them at once.
    private val unreadOnArrival = mutableSetOf<String>()

    // The oldest message when the thread first showed. Unread messages before
    // it came with a page loaded by scrolling up: history the reader is
    // skimming, so they arrive collapsed like the rest of it. Its date stands
    // in should the message itself leave the thread.
    private var oldestShown: MessageBody? = null

    // Messages that have been the newest while the thread was showing. A reply
    // arriving must not collapse the one it displaced, which the reader may be
    // in the middle of. Emptied by an expand-all or collapse-all, which starts
    // over from the newest.
    private val wasNewest = mutableSetOf<String>()

    /** Notes which of [messages] arrived unread, and which is the newest. */
    fun noteMessages(messages: List<MessageBody>) {
        // Oldest first: the first messages ever shown set it. Placed by
        // position, not date: a page can end inside a run of messages that
        // share one timestamp.
        val oldest = oldestShown ?: messages.firstOrNull()?.also { oldestShown = it } ?: return
        val oldestIndex = messages.indexOfFirst { it.id == oldest.id }
        messages.forEachIndexed { index, message ->
            val olderPage = if (oldestIndex >= 0) index < oldestIndex else message.dateEpochSeconds < oldest.dateEpochSeconds
            if (message.unread && !olderPage) unreadOnArrival += message.id
        }
        val lastMessageId = messages.lastOrNull()?.id.orEmpty()
        if (lastMessageId.isNotEmpty()) wasNewest += lastMessageId
    }

    // Mail-client default: the newest message is open, along with anything
    // unread or matched by the in-thread search; everything older collapses to
    // a summary line until the user taps it.
    fun isExpanded(
        message: MessageBody,
        activeSearchId: String,
        searchMatches: List<String>,
    ): Boolean {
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

    /** Expands or collapses every message; [atEnd] when the reader is at the end of the list. */
    fun expandAllMessages(
        expand: Boolean,
        atEnd: Boolean,
    ) {
        // The list keeps the message at the top of the screen where it is as
        // the rows around it change height — or, for a reader at the end, the
        // end.
        if (atEnd) endHoldRequest += 1
        expandOverrides = emptyMap()
        wasNewest.clear()
        expandAll = expand
    }

    fun toggleExpanded(
        message: MessageBody,
        expanded: Boolean,
    ) {
        expandOverrides = expandOverrides + (message.id to !expanded)
        if (!expanded) scrollToExpandedId = message.id
    }

    fun goToSearchMatch(
        delta: Int,
        matchCount: Int,
    ) {
        if (matchCount == 0) return
        val next = activeSearchIndex + delta
        activeSearchIndex =
            when {
                next < 0 -> matchCount - 1
                next > matchCount - 1 -> 0
                else -> next
            }
    }

    fun closeSearch() {
        threadSearch = ""
        searchOpen = false
    }

    /** Whether the next end follow lasts until the reader's own reply has
     *  settled: sent, and swapped for its stored copy. */
    var endFollowUntilSendSettles = false

    fun requestEndFollow(untilSendSettles: Boolean = false) {
        // Following the end takes the list over from whatever message was being
        // held at the top; left running, the two would pull it opposite ways on
        // every layout change.
        anchorItem = null
        endFollowUntilSendSettles = untilSendSettles
        endFollowRequest += 1
    }
}

/** The conversation's dialogs: a feed's name, folder and move, the delete
 *  confirmations, and moving or copying the thread. */
@Composable
internal fun ThreadDialogs(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    deleteLabel: String,
    filedIn: String,
    feed: ThreadFeedActions?,
    toolbarCallbacks: ThreadToolbarCallbacks,
    transfers: ThreadTransfers,
) {
    FeedMoveDialog(feed?.move)
    if (ui.feedSettingsOpen && thread != null && feed != null) {
        EditFeedSettingsDialog(
            threadId = thread.id,
            load = feed.loadSettings,
            save = feed.saveSettings,
            onDismiss = { ui.feedSettingsOpen = false },
            accountRetention = feed.accountRetention,
        )
    }
    ui.feedFolder?.let { folder ->
        FeedFolderDialog(
            folder = folder,
            folders = feedFolderChoices(filedIn, feed?.folders.orEmpty()),
            onFolderChange = { ui.feedFolder = it },
            onSave = {
                ui.feedFolder = null
                if (folder.trim() != filedIn) feed?.onSetFolder?.invoke(folder.trim())
            },
            onDismiss = { ui.feedFolder = null },
        )
    }
    ui.feedName?.let { name ->
        RenameFeedDialog(
            name = name,
            onNameChange = { ui.feedName = it },
            onSave = {
                ui.feedName = null
                // Saving the name it already has is a no-op, not a rename.
                if (name.trim() != thread?.subject?.trim()) feed?.onRename?.invoke(name.trim())
            },
            onDismiss = { ui.feedName = null },
        )
    }
    if (ui.confirmDelete) {
        MeronAlertDialog(
            onDismissRequest = { ui.confirmDelete = false },
            title = { Text(deleteLabel) },
            text = { Text(tr("chat.deleteConversationForeverText")) },
            confirmButton = {
                TextButton(
                    onClick = {
                        ui.confirmDelete = false
                        toolbarCallbacks.onDelete()
                    },
                ) {
                    Text(deleteLabel, color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { ui.confirmDelete = false }) { Text(tr("buttons.cancel")) }
            },
        )
    }
    if (ui.confirmFeedDelete) {
        MeronAlertDialog(
            onDismissRequest = { ui.confirmFeedDelete = false },
            title = { Text(tr("feeds.actions.confirmDelete")) },
            text = { Text(tr("feeds.deleteHint")) },
            confirmButton = {
                TextButton(
                    onClick = {
                        ui.confirmFeedDelete = false
                        toolbarCallbacks.onArchive()
                    },
                ) {
                    Text(tr("buttons.delete"), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { ui.confirmFeedDelete = false }) { Text(tr("buttons.cancel")) }
            },
        )
    }
    val currentThreadAccountId = thread?.accountId.orEmpty()
    val currentThreadFolder = thread?.folder.orEmpty()
    val targetMoveFolders =
        remember(currentThreadAccountId, currentThreadFolder, transfers.moveFolders) {
            transfers.moveFolders.filterNot { folder ->
                folder.accountId.ifBlank { currentThreadAccountId } == currentThreadAccountId && folder.name.equals(currentThreadFolder, ignoreCase = true)
            }
        }
    val targetCopyFolders =
        remember(currentThreadAccountId, currentThreadFolder, transfers.copyFolders) {
            transfers.copyFolders.filterNot { folder ->
                folder.accountId == currentThreadAccountId && folder.name.equals(currentThreadFolder, ignoreCase = true)
            }
        }
    if (ui.moveDialogOpen && thread != null) {
        MoveThreadDialog(
            threads = listOf(thread),
            folders = targetMoveFolders,
            accounts = transfers.accounts,
            recentTransfers = transfers.recent,
            onMove = { folder ->
                ui.moveDialogOpen = false
                transfers.onMove(folder)
            },
            onNewFolder = { accountId ->
                ui.moveDialogOpen = false
                transfers.onMoveToNewFolder(accountId)
            },
            onDismiss = { ui.moveDialogOpen = false },
        )
    }
    if (ui.copyDialogOpen && thread != null) {
        CopyThreadDialog(
            threads = listOf(thread),
            folders = targetCopyFolders,
            accounts = transfers.accounts,
            recentTransfers = transfers.recent,
            onCopy = { folder ->
                ui.copyDialogOpen = false
                transfers.onCopy(folder)
            },
            onNewFolder = { accountId ->
                ui.copyDialogOpen = false
                transfers.onCopyToNewFolder(accountId)
            },
            onDismiss = { ui.copyDialogOpen = false },
        )
    }
}

/** The top bar's actions: those pinned to it, then ⋯ with the rest. */
@Composable
internal fun ThreadBarActions(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    toolbar: ThreadToolbar,
    feed: ThreadFeedActions?,
    filedIn: String,
    expandAllAction: Boolean?,
    onExpandAll: (Boolean) -> Unit,
    conversationFooter: ConversationFooter,
    conversationReplyTarget: MessageBody?,
    onReplyToMessage: (MessageBody) -> Unit,
    quickReply: QuickReplyBar,
    preferHtml: Boolean,
    onPreferHtmlChange: (Boolean) -> Unit,
) {
    val chat = LocalChatColors.current
    val isRss = toolbar.isRss
    val deleteLabel = toolbar.deleteLabel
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
    val pinnedActions = toolbar.pinned.filter(toolbar::available).take(barActionRoom)

    fun inMenu(action: ConversationToolbarAction) = action !in pinnedActions && toolbar.available(action)

    FloatingBarChip(RoundedCornerShape(50), Modifier.padding(end = 4.dp)) {
        if (ui.printing) CircularProgressIndicator(Modifier.padding(start = 12.dp).size(20.dp))
        // The actions pinned in Settings, in their order.
        pinnedActions.forEach { action ->
            // Keyed, and without an early return, so a change of actions cannot
            // shift what the later ones remember.
            key(action) {
                if (action == ConversationToolbarAction.Tasks) {
                    TasksBarButton(toolbar)
                } else {
                    IconButton(
                        onClick = { toolbar.run(action) },
                        enabled = action != ConversationToolbarAction.Print || (!ui.printing && thread != null),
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

                            ConversationToolbarAction.Mute -> {
                                Icon(muteActionIcon(thread), contentDescription = tr(muteActionLabelKey(thread)))
                            }

                            else -> {
                                Icon(action.icon, contentDescription = tr(action.labelKey))
                            }
                        }
                    }
                }
            }
        }
        Box {
            IconButton(onClick = { ui.overflowOpen = true }) {
                Icon(Icons.Filled.MoreVert, contentDescription = tr("chat.moreActions"))
            }
            MeronDropdownMenu(expanded = ui.overflowOpen, onDismissRequest = { ui.overflowOpen = false }) {
                ThreadOverflowMenuItems(
                    ui = ui,
                    thread = thread,
                    toolbar = toolbar,
                    isRss = isRss,
                    deleteLabel = deleteLabel,
                    inMenu = ::inMenu,
                    runToolbarAction = toolbar::runFromMenu,
                    feed = feed,
                    filedIn = filedIn,
                    expandAllAction = expandAllAction,
                    onExpandAll = onExpandAll,
                    conversationFooter = conversationFooter,
                    conversationReplyTarget = conversationReplyTarget,
                    onReplyToMessage = onReplyToMessage,
                    canReplyAllToThread = quickReply.canReplyAll,
                    onReplyAll = quickReply.onReplyAll,
                    preferHtml = preferHtml,
                    onPreferHtmlChange = onPreferHtmlChange,
                )
            }
        }
    }
}

/** The ⋯ menu's items: the actions not pinned to the bar, and the
 *  conversation's own. */
@Composable
private fun ThreadOverflowMenuItems(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    toolbar: ThreadToolbar,
    isRss: Boolean,
    deleteLabel: String,
    inMenu: (ConversationToolbarAction) -> Boolean,
    runToolbarAction: (ConversationToolbarAction) -> Unit,
    feed: ThreadFeedActions?,
    filedIn: String,
    expandAllAction: Boolean?,
    onExpandAll: (Boolean) -> Unit,
    conversationFooter: ConversationFooter,
    conversationReplyTarget: MessageBody?,
    onReplyToMessage: (MessageBody) -> Unit,
    canReplyAllToThread: Boolean,
    onReplyAll: () -> Unit,
    preferHtml: Boolean,
    onPreferHtmlChange: (Boolean) -> Unit,
) {
    val chat = LocalChatColors.current

    fun menuAction(action: ConversationToolbarAction) {
        ui.overflowOpen = false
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
        DropdownMenuItem(
            text = { Text(tr(tasksActionLabelKey(toolbar))) },
            leadingIcon = { TasksActionIcon(toolbar, null) },
            onClick = { menuAction(ConversationToolbarAction.Tasks) },
        )
    }
    if (inMenu(ConversationToolbarAction.Mute)) {
        DropdownMenuItem(
            text = { Text(tr(muteActionLabelKey(thread))) },
            leadingIcon = { Icon(muteActionIcon(thread), contentDescription = null) },
            onClick = { menuAction(ConversationToolbarAction.Mute) },
        )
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
    if (isRss && feed != null && thread != null) {
        FeedMenuItems(ui, thread, feed, filedIn)
    }
    if (inMenu(ConversationToolbarAction.Search)) {
        menuItem(ConversationToolbarAction.Search)
    }
    DropdownMenuItem(
        text = { Text(if (isRss) tr("chat.feedDetails") else tr("chat.conversationDetails")) },
        leadingIcon = { Icon(Icons.Filled.Info, contentDescription = null) },
        onClick = {
            ui.overflowOpen = false
            ui.detailsOpen = true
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
                ui.overflowOpen = false
                onExpandAll(expand)
            },
        )
    }
    if (!isRss) {
        if (inMenu(ConversationToolbarAction.Print)) {
            DropdownMenuItem(
                text = { Text(tr("chat.actions.printThread")) },
                leadingIcon = { Icon(Icons.Filled.Print, contentDescription = null) },
                trailingIcon = { if (ui.printing) CircularProgressIndicator(Modifier.size(16.dp)) },
                enabled = !ui.printing && thread != null,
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
                    ui.overflowOpen = false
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
                    ui.overflowOpen = false
                    onReplyAll()
                },
            )
        }
        DropdownMenuItem(
            text = { Text(if (preferHtml) tr("chat.viewAsPlainText") else tr("chat.viewAsHtml")) },
            leadingIcon = { Icon(Icons.Filled.Code, contentDescription = null) },
            onClick = {
                ui.overflowOpen = false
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

/** What moves the conversation's list by itself: following the end, holding
 *  an anchor, opening at the first unread, loading older mail near the top,
 *  and landing on a search match. */
@Composable
internal fun ThreadScrollEffects(
    ui: ThreadScreenUi,
    threadId: String?,
    active: Boolean,
    listState: LazyListState,
    messages: List<MessageBody>,
    canLoadOlder: Boolean,
    loadingOlder: Boolean,
    onLoadOlder: () -> Unit,
    replyOverlayPx: Int,
    normalizedSearch: String,
    searchMatchCount: Int,
    activeSearchId: String,
) {
    val currentMessages by rememberUpdatedState(messages)
    val currentHeaderItemCount by rememberUpdatedState(threadHeaderItemCount(canLoadOlder || loadingOlder))
    val currentReplyOverlayPx by rememberUpdatedState(replyOverlayPx)
    val currentActiveSearchId by rememberUpdatedState(activeSearchId)
    LaunchedEffect(ui.endFollowRequest) {
        if (ui.endFollowRequest == 0) return@LaunchedEffect
        val untilSendSettles = ui.endFollowUntilSendSettles
        ui.endFollowUntilSendSettles = false
        followEnd(listState, ui, untilSendSettles, { currentMessages }, { currentActiveSearchId })
    }
    // Expand all / collapse all with the reader at the end of the thread. The
    // list holds the item at the top of the screen, which in a short thread is
    // the first summary line, so everything above the newest message opening
    // would carry the reader off to the start. They were reading the newest
    // message, which neither action collapses: hold the end instead, while the
    // bodies settle, unless the reader drags or a message anchor (a summary
    // tapped open) takes the list over.
    LaunchedEffect(ui.endHoldRequest) {
        if (ui.endHoldRequest == 0) return@LaunchedEffect
        ui.anchorItem = null
        withTimeoutOrNull(THREAD_OPEN_ANCHOR_WINDOW_MS) {
            coroutineScope {
                val holder =
                    launch {
                        // Null once an anchor is set, which ends the hold.
                        snapshotFlow {
                            if (ui.anchorItem != null) null else listState.layoutInfo.visibleItemsInfo.map { it.index to it.size }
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
    HoldEndOnReaction(ui, listState, messages.lastOrNull(), replyOverlayPx)
    LaunchedEffect(messages.lastOrNull()?.id) {
        if (!ui.followNextLocalSend || messages.lastOrNull()?.id?.startsWith("local-send-") != true) return@LaunchedEffect
        ui.followNextLocalSend = false
        ui.requestEndFollow(untilSendSettles = true)
    }
    LaunchedEffect(ui.keyboardAnchor) {
        val (messageId, bottomGapPx) = ui.keyboardAnchor ?: return@LaunchedEffect
        coroutineScope {
            val anchor =
                launch {
                    snapshotFlow {
                        val info = listState.layoutInfo
                        val messageIndex = currentMessages.indexOfFirst { it.id == messageId }
                        Triple(
                            info.viewportStartOffset to info.viewportEndOffset - currentReplyOverlayPx,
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
    LaunchedEffect(ui.anchorItem) {
        val anchorTo = ui.anchorItem ?: return@LaunchedEffect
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
            if (ui.anchorItem == anchorTo) ui.anchorItem = null
        }
    }
    LaunchedEffect(threadId, messages.isEmpty()) {
        if (ui.openScrollPositioned || messages.isEmpty()) return@LaunchedEffect
        ui.openScrollPositioned = true
        val target = threadOpenScrollIndex(messages, hasLoadOlderRow = canLoadOlder || loadingOlder)
        val targetId = target?.let { messages.getOrNull(it - threadHeaderItemCount(canLoadOlder || loadingOlder))?.id }
        if (targetId == null) {
            ui.autoLoadOlderArmed = true
            return@LaunchedEffect
        }
        ui.anchorItem = ThreadListAnchor(targetId, animated = false)
        // Scrolling near the top is what asks for the older page, so hold that
        // off until the anchoring has finished moving the list — including when
        // an expanded message took the anchor over in the meantime.
        snapshotFlow { ui.anchorItem }.first { it == null }
        ui.autoLoadOlderArmed = true
    }
    val currentOnLoadOlder by rememberUpdatedState(onLoadOlder)
    // Keyed on [active] too: a page positioned while beside the open one starts
    // watching once it is swiped over to.
    LaunchedEffect(threadId, active, ui.autoLoadOlderArmed, canLoadOlder, loadingOlder) {
        if (threadId == null || !active || !ui.autoLoadOlderArmed || !canLoadOlder || loadingOlder) return@LaunchedEffect
        snapshotFlow { listState.firstVisibleItemIndex }
            .distinctUntilChanged()
            .first { firstVisibleIndex -> firstVisibleIndex <= THREAD_LOAD_OLDER_ITEM_INDEX }
        currentOnLoadOlder()
    }
    LaunchedEffect(normalizedSearch) {
        ui.activeSearchIndex = 0
    }
    LaunchedEffect(searchMatchCount, ui.activeSearchIndex) {
        if (ui.activeSearchIndex >= searchMatchCount) ui.activeSearchIndex = 0
    }
    LaunchedEffect(ui.scrollToExpandedId, canLoadOlder, loadingOlder) {
        val id = ui.scrollToExpandedId ?: return@LaunchedEffect
        ui.scrollToExpandedId = null
        // The body the tap just revealed has not been measured yet, so the
        // anchor above — not a one-off scroll here — is what gets the header to
        // the top and keeps it there while the body grows into place.
        ui.anchorItem = ThreadListAnchor(id, animated = true)
    }
    LaunchedEffect(activeSearchId, canLoadOlder, loadingOlder) {
        if (activeSearchId.isBlank()) return@LaunchedEffect
        val messageIndex = messages.indexOfFirst { it.id == activeSearchId }
        if (messageIndex >= 0) {
            listState.animateScrollToItem(messageIndex + threadHeaderItemCount(canLoadOlder || loadingOlder))
        }
    }
}

/** A reaction makes the newest message taller, and the list, holding its top,
 *  would grow it down behind the reply card. A reader at the end stays there. */
@Composable
private fun HoldEndOnReaction(
    ui: ThreadScreenUi,
    listState: LazyListState,
    newest: MessageBody?,
    replyOverlayPx: Int,
) {
    val newestId = newest?.id
    val newestReactions = newest?.let { shownReactions(it, LocalOwnReactions.current).size } ?: 0
    val endSlackPx = with(LocalDensity.current) { 24.dp.roundToPx() }
    // Read while composing, when the layout is still the one without the reaction.
    val atEndBeforeReaction =
        remember(newestId, newestReactions) {
            Snapshot.withoutReadObservation {
                val info = listState.layoutInfo
                listViewedToBottom(
                    visible = info.visibleItemsInfo.map { ListItemGeometry(it.index, it.offset, it.size) },
                    totalItemCount = info.totalItemsCount,
                    viewportEndOffset = info.viewportEndOffset - replyOverlayPx,
                    bottomSlackPx = endSlackPx,
                )
            }
        }
    LaunchedEffect(newestId, newestReactions) {
        val before = ui.newestReactions
        ui.newestReactions = newestId to newestReactions
        if (atEndBeforeReaction && before?.first == newestId && newestReactions > (before?.second ?: 0)) ui.endHoldRequest += 1
    }
}

/** Follows the end of the conversation while its layout settles: briefly,
 *  or [untilSendSettles] until the reader's own reply has been sent and
 *  swapped for its stored copy, up to a bound. */
private suspend fun followEnd(
    listState: LazyListState,
    ui: ThreadScreenUi,
    untilSendSettles: Boolean,
    currentMessages: () -> List<MessageBody>,
    currentActiveSearchId: () -> String,
) {
    // IME resize and asynchronously measured message bodies can both move
    // the end after the first scroll. Follow layout changes briefly, unless
    // the user takes over by dragging the conversation. The reader's own
    // reply moves it again once sent, seconds later through a server: its
    // bubble is swapped for the stored copy, drawn with its quote. That is
    // followed too, up to a bound.
    withTimeoutOrNull(if (untilSendSettles) SEND_FOLLOW_MAX_MS else 1_000) {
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
            val dragWatch =
                launch {
                    listState.interactionSource.interactions.first { it is DragInteraction.Start }
                    follower.cancel()
                }
            // Nor against the reader going elsewhere without a drag: a
            // message tapped open (held by an anchor), or a search match.
            val searchAtStart = currentActiveSearchId()
            val navigationWatch =
                launch {
                    snapshotFlow {
                        ui.anchorItem != null ||
                            ui.scrollToExpandedId != null ||
                            (currentActiveSearchId().isNotBlank() && currentActiveSearchId() != searchAtStart)
                    }.first { it }
                    follower.cancel()
                }
            if (untilSendSettles) {
                // Settled: no bubble still sending, nor one waiting for
                // its stored copy (a failed one stays as it is).
                snapshotFlow {
                    currentMessages().any {
                        it.sendStatus == SendStatus.Sending ||
                            (it.id.startsWith("local-send-") && it.sendStatus != SendStatus.Failed)
                    }
                }.first { !it }
            }
            // Bodies measured after the last change still move the end.
            delay(1_000)
            follower.cancel()
            dragWatch.cancel()
            navigationWatch.cancel()
        }
    }
}

/**
 * Mark messages read as their bubbles scroll past the top of the viewport,
 * and the whole thread once the view reaches the bottom — desktop's
 * scroll-driven read marking (useConversationScroll.ts) on mobile. Marked
 * ids are remembered per open so each is sent at most once.
 */
@Composable
internal fun MarkReadOnScroll(
    threadId: String,
    messages: List<MessageBody>,
    listState: LazyListState,
    headerItemCount: Int,
    replyOverlayPx: Int,
    markAsReadAfter: Int,
    autoReadActive: Boolean,
    onMessagesRead: (List<String>) -> Unit,
    onViewedToBottom: () -> Unit,
) {
    val currentMessages by rememberUpdatedState(messages)
    val currentHeaderItemCount by rememberUpdatedState(headerItemCount)
    val currentReplyOverlayPx by rememberUpdatedState(replyOverlayPx)
    val currentOnMessagesRead by rememberUpdatedState(onMessagesRead)
    val currentOnViewedToBottom by rememberUpdatedState(onViewedToBottom)
    val density = LocalDensity.current
    // Out of sight (app in the background, screen off) nothing is being
    // read: leaving drops any message still waiting out its delay.
    val resumed =
        LocalLifecycleOwner.current.lifecycle
            .currentStateAsState()
            .value
            .isAtLeast(Lifecycle.State.RESUMED)
    val markedReadIds = remember(threadId) { mutableSetOf<String>() }
    var viewedToBottomSent by remember(threadId) { mutableStateOf(false) }
    // Messages the reader turned unread by hand, held out of scroll marking
    // until they leave the viewport — otherwise the next layout change
    // (rotation, a body finishing its measurement, older messages loading)
    // marks them read again and the action looks like it did nothing.
    val heldUnreadIds = remember(threadId) { mutableSetOf<String>() }
    val previousUnread = remember(threadId) { mutableMapOf<String, Boolean>() }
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
    LaunchedEffect(threadId, markAsReadAfter, autoReadActive, resumed) {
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
                    viewportEndOffset = info.viewportEndOffset - currentReplyOverlayPx,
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

/** The conversation itself: the subject, load-older, the messages, the
 *  frosted bands at either end, and a long message's pinned header. */
@Composable
internal fun BoxScope.ThreadMessageList(
    ui: ThreadScreenUi,
    subject: String,
    messages: List<MessageBody>,
    accountEmail: String,
    preferHtml: Boolean,
    isRss: Boolean,
    conversationLayout: ConversationLayout,
    canLoadOlder: Boolean,
    loadingOlder: Boolean,
    onLoadOlder: () -> Unit,
    listState: LazyListState,
    hazeState: HazeState,
    underBar: Dp,
    underBarPx: Int,
    navBarHeight: Dp,
    replyOverlayPx: Int,
    pinnedHeaderHeightPx: Int,
    onPinnedHeaderHeightChange: (Int) -> Unit,
    normalizedSearch: String,
    activeSearchId: String,
    isMessageExpanded: (MessageBody) -> Boolean,
    onToggleExpanded: (message: MessageBody, expanded: Boolean) -> Unit,
    actions: ThreadMessageActions,
) {
    val chat = LocalChatColors.current
    val services = LocalPlatformServices.current
    val traditional = conversationLayout == ConversationLayout.Traditional
    val gutters =
        remember(messages, accountEmail, traditional, isRss) {
            // A feed's items all come from the feed.
            if (traditional || isRss) emptyMap() else senderGutters(messages, accountEmail)
        }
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
                subject,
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
            val replyFromBar = LocalReplyFromBar.current?.takeIf { LocalSwipeMessageToReply.current && canReplyFromBar(message) }
            SwipeToReply(onReply = replyFromBar?.let { reply -> { reply(message) } }) {
                if (traditional) {
                    val expanded = isMessageExpanded(message)
                    MessageRow(
                        message = message,
                        outgoing = outgoing,
                        preferHtml = preferHtml,
                        searchQuery = normalizedSearch,
                        activeSearchMatch = message.id == activeSearchId,
                        expanded = expanded,
                        onToggleExpanded = { onToggleExpanded(message, expanded) },
                        actionsEnabled = !isRss,
                        itemActionsEnabled = true,
                        showSubject = isRss,
                        isRss = isRss,
                        remoteContent = actions.remoteContentFor(message),
                        onForward = actions.onForward,
                        onReplyAllToMessage = actions.onReplyAllToMessage,
                        canReplyAllToMessage = actions.canReplyAllToMessage,
                        onEditAsNew = actions.onEditAsNew,
                        onOpenDraft = actions.onOpenDraft,
                        onToggleRead = actions.onToggleRead,
                        onToggleStarred = actions.onToggleStarred,
                        onDelete = actions.onDelete,
                        onOpenAttachment = actions.onOpenAttachment,
                        onSaveAttachment = actions.onSaveAttachment,
                        loadImageAttachment = actions.loadImageAttachment,
                        onOpenImageAttachment = actions.onOpenImageAttachment,
                        onOpenHtmlImage = { actions.onOpenHtmlImage(it, message) },
                        onCopyMessageText = actions.onCopyMessageText,
                        onComposeTo = actions.onComposeTo,
                        onOpenUrl = services::openUrl,
                        onRetryLoad = actions.onRetryLoad,
                        onRespondToInvite = actions.onRespondToInvite,
                        onRemoveInviteEvent = actions.onRemoveInviteEvent,
                        onAddInviteToCalendar = actions.onAddInviteToCalendar,
                    )
                } else {
                    MessageBubble(
                        message = message,
                        outgoing = outgoing,
                        senderGutter = gutters[message.id],
                        chat = chat,
                        preferHtml = preferHtml,
                        searchQuery = normalizedSearch,
                        activeSearchMatch = message.id == activeSearchId,
                        actionsEnabled = !isRss,
                        itemActionsEnabled = true,
                        showSubject = isRss,
                        isRss = isRss,
                        remoteContent = actions.remoteContentFor(message),
                        onForward = actions.onForward,
                        onReplyAllToMessage = actions.onReplyAllToMessage,
                        canReplyAllToMessage = actions.canReplyAllToMessage,
                        onEditAsNew = actions.onEditAsNew,
                        onOpenDraft = actions.onOpenDraft,
                        onToggleRead = actions.onToggleRead,
                        onToggleStarred = actions.onToggleStarred,
                        onDelete = actions.onDelete,
                        onOpenAttachment = actions.onOpenAttachment,
                        onSaveAttachment = actions.onSaveAttachment,
                        loadImageAttachment = actions.loadImageAttachment,
                        onOpenImageAttachment = actions.onOpenImageAttachment,
                        onOpenHtmlImage = { actions.onOpenHtmlImage(it, message) },
                        onCopyMessageText = actions.onCopyMessageText,
                        onComposeTo = actions.onComposeTo,
                        onOpenMessage = { ui.readerMessage = it },
                        onOpenUrl = services::openUrl,
                        onRetryLoad = actions.onRetryLoad,
                        onRespondToInvite = actions.onRespondToInvite,
                        onRemoveInviteEvent = actions.onRemoveInviteEvent,
                        onAddInviteToCalendar = actions.onAddInviteToCalendar,
                    )
                }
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
        statusBarPx = statusBarHeightPx(),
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
        ThreadPinnedHeader(
            messages = messages,
            accountEmail = accountEmail,
            preferHtml = preferHtml,
            isRss = isRss,
            canLoadOlder = canLoadOlder,
            loadingOlder = loadingOlder,
            listState = listState,
            underBar = underBar,
            underBarPx = underBarPx,
            onHeightChange = onPinnedHeaderHeightChange,
            normalizedSearch = normalizedSearch,
            isMessageExpanded = isMessageExpanded,
            onCollapse = { onToggleExpanded(it, true) },
            actions = actions,
        )
    }
}

/** A copy of the header of the long message being read, floating at the top
 *  of the conversation once its own has scrolled away. */
@Composable
private fun ThreadPinnedHeader(
    messages: List<MessageBody>,
    accountEmail: String,
    preferHtml: Boolean,
    isRss: Boolean,
    canLoadOlder: Boolean,
    loadingOlder: Boolean,
    listState: LazyListState,
    underBar: Dp,
    underBarPx: Int,
    onHeightChange: (Int) -> Unit,
    normalizedSearch: String,
    isMessageExpanded: (MessageBody) -> Boolean,
    onCollapse: (MessageBody) -> Unit,
    actions: ThreadMessageActions,
) {
    val services = LocalPlatformServices.current
    val density = LocalDensity.current
    val minRemainingPx = with(density) { 72.dp.roundToPx() }
    val headerItemCount = threadHeaderItemCount(canLoadOlder || loadingOlder)
    // Recomputed on every recomposition so the derived
    // state below never reads a stale expansion map.
    val expandedFlags by rememberUpdatedState(messages.map(isMessageExpanded))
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
    val message = pinnedIndex?.let { messages.getOrNull(it) } ?: return
    val outgoing = isOutgoing(message, accountEmail)
    val textColor = MaterialTheme.colorScheme.onSurface
    DisposableEffect(Unit) { onDispose { onHeightChange(0) } }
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
                .onSizeChanged { onHeightChange(it.height) }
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
                remoteContent = actions.remoteContentFor(message),
                preferHtml = preferHtml,
                searchQuery = normalizedSearch,
                actionsEnabled = !isRss,
                itemActionsEnabled = true,
                onToggleExpanded = { onCollapse(message) },
                onForward = actions.onForward,
                onReplyAllToMessage = actions.onReplyAllToMessage,
                canReplyAllToMessage = actions.canReplyAllToMessage,
                onEditAsNew = actions.onEditAsNew,
                onOpenDraft = actions.onOpenDraft,
                onToggleRead = actions.onToggleRead,
                onToggleStarred = actions.onToggleStarred,
                onDelete = actions.onDelete,
                onCopyMessageText = actions.onCopyMessageText,
                onOpenUrl = services::openUrl,
                onComposeTo = actions.onComposeTo,
            )
        }
    }
}

/** The quick reply, or the reply, forward and delete card, over the end of
 *  the conversation. */
@Composable
internal fun BoxScope.ThreadFooter(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    showReplyBar: Boolean,
    deleteLabel: String,
    navBarHeight: Dp,
    onHeightChange: (Int) -> Unit,
    conversationReplyTarget: MessageBody?,
    actions: ThreadMessageActions,
    onDelete: () -> Unit,
    messages: List<MessageBody>,
    listState: LazyListState,
    headerItemCount: Int,
    underBarPx: Int,
    replyOverlayPx: Int,
    quickReply: QuickReplyBar,
) {
    // Over the list rather than under it: messages scroll on
    // behind the card, like desktop's composer.
    // With the keyboard up, the list already stops the
    // navigation bar's height into it, so the same padding
    // puts the card right on top of the keyboard.
    Box(
        Modifier
            .align(Alignment.BottomCenter)
            .onSizeChanged { onHeightChange(it.height) }
            .padding(bottom = navBarHeight),
    ) {
        if (!showReplyBar) {
            // Reply and forward open the full editor on the message
            // the reply bar would answer; delete takes the whole
            // conversation, as the top bar's does.
            MessageActionsCard(
                message = conversationReplyTarget,
                canReplyAll = conversationReplyTarget?.let(actions.canReplyAllToMessage) ?: false,
                canForward = conversationReplyTarget?.bodyMissing == false,
                onReply = { conversationReplyTarget?.let(actions.onReplyToMessage) },
                onReplyAll = { conversationReplyTarget?.let(actions.onReplyAllToMessage) },
                onForward = { conversationReplyTarget?.let(actions.onForward) },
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
                onDelete = onDelete,
                modifier = Modifier.padding(start = 12.dp, end = 12.dp, top = REPLY_CARD_TOP_MARGIN, bottom = 12.dp),
            )
        } else {
            ReplyBar(
                value = quickReply.body,
                onChange = quickReply.onChange,
                attachments = quickReply.attachments,
                failureMessage = quickReply.failure,
                replyingTo = quickReply.replyingTo,
                sendShortcutMode = quickReply.sendShortcutMode,
                signature = quickReply.signature,
                onAttach = quickReply.onAttach,
                voiceNote = quickReply.voiceNote,
                onRemoveAttachment = quickReply.onRemoveAttachment,
                onOpenFullEditor = quickReply.onOpenFullEditor,
                onFocusChange = { focused ->
                    ui.keyboardAnchor =
                        if (focused) {
                            val info = listState.layoutInfo
                            bottomVisibleMessageAnchor(
                                visible = info.visibleItemsInfo.map { ListItemGeometry(it.index, it.offset, it.size) },
                                headerItemCount = headerItemCount,
                                messageCount = messages.size,
                                viewportStartOffset = info.viewportStartOffset + underBarPx,
                                viewportEndOffset = info.viewportEndOffset - replyOverlayPx,
                            )?.let { anchor -> messages.getOrNull(anchor.messageIndex)?.id?.let { it to anchor.bottomGapPx } }
                        } else {
                            null
                        }
                },
                onSend = {
                    ui.keyboardAnchor = null
                    // The reader's own reply is followed from wherever
                    // they had scrolled to, unlike mail that arrives.
                    ui.followNextLocalSend = true
                    quickReply.onSend()
                },
                onSchedule = quickReply.onSchedule,
                onRetry = quickReply.onRetry,
                hasContent = quickReply.hasContent,
                sending = quickReply.sending,
                fromIdentities = quickReply.fromIdentities,
                recipients = quickReply.recipients,
                selectedFrom = quickReply.selectedFrom,
                onSelectFrom = quickReply.onSelectFrom,
            )
        }
    }
}

/** The top bar: back, and the actions or, searching, the search in their place. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ThreadTopBar(
    ui: ThreadScreenUi,
    normalizedSearch: String,
    searchMatchCount: Int,
    onBack: () -> Unit,
    actions: @Composable () -> Unit,
) {
    TopAppBar(
        // The subject is at the top of the list instead, in full;
        // the bar keeps only its floating buttons. Searching, the
        // search takes the actions' place as one long chip.
        title = {
            if (ui.searchOpen) {
                ConversationSearchChip(
                    query = ui.threadSearch,
                    onQueryChange = { ui.threadSearch = it },
                    matchLabel = if (normalizedSearch.isBlank()) "" else "${if (searchMatchCount == 0) 0 else ui.activeSearchIndex + 1}/$searchMatchCount",
                    canNavigate = searchMatchCount > 0,
                    onPrevious = { ui.goToSearchMatch(-1, searchMatchCount) },
                    onNext = { ui.goToSearchMatch(1, searchMatchCount) },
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
            if (!ui.searchOpen) actions()
        },
        // See-through: the conversation scrolls on under the bar,
        // between its floating chips, and under the status bar.
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent, scrolledContainerColor = Color.Transparent),
    )
}

/** The conversation under the top bar: the wallpaper, the messages, and the
 *  reply card over their end, paged and pulled away as one. */
@Composable
internal fun ThreadConversation(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    innerPadding: PaddingValues,
    wallpaperPresetId: String,
    wallpaperCustomUrl: String,
    hazeState: HazeState,
    listState: LazyListState,
    active: Boolean,
    swipe: ThreadSwipeState,
    pull: PullToDismissState,
    onSwipeToPrevious: (() -> Unit)?,
    onSwipeToNext: (() -> Unit)?,
    onBack: () -> Unit,
    messages: List<MessageBody>,
    accountEmail: String,
    preferHtml: Boolean,
    isRss: Boolean,
    conversationLayout: ConversationLayout,
    canLoadOlder: Boolean,
    loadingOlder: Boolean,
    onLoadOlder: () -> Unit,
    replyOverlayPx: Int,
    normalizedSearch: String,
    activeSearchId: String,
    isMessageExpanded: (MessageBody) -> Boolean,
    onToggleExpanded: (message: MessageBody, expanded: Boolean) -> Unit,
    actions: ThreadMessageActions,
    showFooter: Boolean,
    showReplyBar: Boolean,
    deleteLabel: String,
    conversationReplyTarget: MessageBody?,
    onDeleteThread: () -> Unit,
    quickReply: QuickReplyBar,
) {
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
                    pinnedHeaderHeightPx = ui.pinnedHeaderHeightPx,
                    onPinnedHeaderHeightChange = { ui.pinnedHeaderHeightPx = it },
                    normalizedSearch = normalizedSearch,
                    activeSearchId = activeSearchId,
                    isMessageExpanded = isMessageExpanded,
                    onToggleExpanded = onToggleExpanded,
                    actions = actions,
                )
            }
            if (showFooter) {
                ThreadFooter(
                    ui = ui,
                    thread = thread,
                    showReplyBar = showReplyBar,
                    deleteLabel = deleteLabel,
                    navBarHeight = navBarHeight,
                    onHeightChange = { ui.replyBarHeightPx = it },
                    conversationReplyTarget = conversationReplyTarget,
                    actions = actions,
                    onDelete = onDeleteThread,
                    messages = messages,
                    listState = listState,
                    headerItemCount = threadHeaderItemCount(canLoadOlder || loadingOlder),
                    underBarPx = underBarPx,
                    replyOverlayPx = replyOverlayPx,
                    quickReply = quickReply,
                )
            }
        }
    }
}

/** What opens over the conversation: its details, a message in the reader,
 *  and the image gallery. */
@Composable
internal fun ThreadOverlays(
    ui: ThreadScreenUi,
    thread: ThreadSummary?,
    messages: List<MessageBody>,
    mediaItems: List<jp.nonbili.meron.shared.ThreadMediaItem>,
    galleryImages: List<jp.nonbili.meron.shared.ThreadGalleryImage>,
    isRss: Boolean,
    accountEmail: String,
    preferHtml: Boolean,
    actions: ThreadMessageActions,
    // Whether the reader answers, forwards and deletes its message.
    mailActions: Boolean = !isRss,
) {
    val services = LocalPlatformServices.current
    if (ui.detailsOpen) {
        ConversationDetailsScreen(
            subject = thread?.subject?.takeIf { it.isNotBlank() } ?: tr("threads.noSubject"),
            messages = messages,
            mediaItems = mediaItems,
            loadImageAttachment = actions.loadImageAttachment,
            isRss = isRss,
            feedUrl = thread?.feedUrl.orEmpty(),
            ownEmail = accountEmail,
            onBack = { ui.detailsOpen = false },
            onComposeTo = { email ->
                ui.detailsOpen = false
                actions.onComposeTo(email)
            },
            onCopy = { label, value ->
                services.copyText(label, value)
            },
            onOpenAttachment = actions.onOpenAttachment,
            onSaveAttachment = actions.onSaveAttachment,
            onOpenGalleryIndex = { index -> ui.galleryIndex = index },
            onOpenUrl = services::openUrl,
        )
    }

    // Overlay the full-screen message reader when open
    ui.readerMessage?.let { opened ->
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
                        ui.readerMessage = null
                        it.quote(message, selection, fromReader)
                    }
                },
        ) {
            ProvideQuoteSelection(reader, isRss) {
                MessageReaderScreen(
                    message = reader,
                    preferHtml = preferHtml,
                    isRss = isRss,
                    actionsEnabled = mailActions,
                    remoteContent = actions.remoteContentFor(reader),
                    onBack = { ui.readerMessage = null },
                    onCopy = { label, value -> services.copyText(label, value) },
                    onComposeTo = { email ->
                        ui.readerMessage = null
                        actions.onComposeTo(email)
                    },
                    onReplyToMessage = { message ->
                        ui.readerMessage = null
                        actions.onReplyToMessage(message)
                    },
                    canReplyAllToMessage = actions.canReplyAllToMessage,
                    onReplyAllToMessage = { message ->
                        ui.readerMessage = null
                        actions.onReplyAllToMessage(message)
                    },
                    onForward = { message ->
                        ui.readerMessage = null
                        actions.onForward(message)
                    },
                    onEditAsNew = { message ->
                        ui.readerMessage = null
                        actions.onEditAsNew(message)
                    },
                    onDelete = { message ->
                        ui.readerMessage = null
                        actions.onDelete(message)
                    },
                    onOpenAttachment = actions.onOpenAttachment,
                    onSaveAttachment = actions.onSaveAttachment,
                    loadImageAttachment = actions.loadImageAttachment,
                    onOpenImageAttachment = actions.onOpenImageAttachment,
                    onOpenHtmlImage = { actions.onOpenHtmlImage(it, reader) },
                    onOpenUrl = services::openUrl,
                )
            }
        }
    }
    ui.galleryIndex?.let { index ->
        if (galleryImages.getOrNull(index) != null) {
            ThreadImageGallery(
                images = galleryImages,
                index = index,
                onIndexChange = { ui.galleryIndex = it },
                onClose = {
                    ui.galleryIndex = null
                    ui.htmlGalleryImage = null
                },
                onSave = actions.onSaveAttachment,
                onShare = actions.onShareImageAttachment,
                onCopy = actions.onCopyImageAttachment,
                loadImageAttachment = actions.loadImageAttachment,
            )
        }
    }
}

/** The folders a feed can be filed in: the one it is in shows even before
 *  the account's list loads. */
private fun feedFolderChoices(
    filedIn: String,
    folders: List<String>,
): List<String> = if (filedIn.isNotEmpty() && filedIn !in folders) listOf(filedIn) + folders else folders

/** The ⋯ menu's rows for managing a feed: its name, settings, and folder. */
@Composable
private fun FeedMenuItems(
    ui: ThreadScreenUi,
    thread: ThreadSummary,
    feed: ThreadFeedActions,
    filedIn: String,
) {
    DropdownMenuItem(
        text = { Text(tr("mobile.actions.renameFeed")) },
        leadingIcon = { Icon(Icons.Filled.Edit, contentDescription = null) },
        onClick = {
            ui.overflowOpen = false
            ui.feedName = thread.subject
        },
    )
    DropdownMenuItem(
        text = { Text(tr("feeds.settings.title")) },
        leadingIcon = { Icon(Icons.Filled.Tune, contentDescription = null) },
        onClick = {
            ui.overflowOpen = false
            ui.feedSettingsOpen = true
        },
    )
    val feedMove = feed.move
    if (feedMove != null && feedMove.targets.isNotEmpty()) {
        DropdownMenuItem(
            text = { Text(tr("threads.actions.moveTo")) },
            leadingIcon = { Icon(Icons.AutoMirrored.Filled.DriveFileMove, contentDescription = null) },
            onClick = {
                ui.overflowOpen = false
                feed.onLoadFolders()
                feedMove.setOpen(true)
            },
        )
    }
    DropdownMenuItem(
        text = { Text(tr("feeds.folder")) },
        leadingIcon = { Icon(Icons.Filled.Folder, contentDescription = null) },
        onClick = {
            ui.overflowOpen = false
            feed.onLoadFolders()
            ui.feedFolder = filedIn
        },
    )
}

private fun muteActionLabelKey(thread: ThreadSummary?): String = if (thread?.muted == true) "chats.unmute" else "chats.mute"

private fun muteActionIcon(thread: ThreadSummary?): ImageVector = if (thread?.muted == true) Icons.Filled.Notifications else ConversationToolbarAction.Mute.icon

/** The tick's green, as on desktop. */
private val TASK_DONE_TINT = Color(0xFF10B981)

/** Tasks in the bar: a tap adds the conversation or completes its task, and a
 *  long press, which an IconButton doesn't take, asks for a list or reminder. */
@Composable
private fun TasksBarButton(toolbar: ThreadToolbar) {
    Box(
        Modifier
            .size(48.dp)
            .clip(CircleShape)
            .combinedClickable(
                role = Role.Button,
                onLongClickLabel = tr("tasks.addOrRemind"),
                onLongClick = toolbar::openTasksMenu,
                onClick = { toolbar.run(ConversationToolbarAction.Tasks) },
            ),
        contentAlignment = Alignment.Center,
    ) {
        TasksActionIcon(toolbar, tr(if (toolbar.taskOpen) "tasks.completeThreadTask" else "tasks.addFromMessage"))
    }
}

/** Tasks in the ⋯ menu completes the conversation's open task, else asks how
 *  to add it. */
private fun tasksActionLabelKey(toolbar: ThreadToolbar): String = if (toolbar.taskOpen) "tasks.completeThreadTask" else ConversationToolbarAction.Tasks.labelKey

/** Tasks' icon: lit while the conversation has an open task, as Star is while
 *  starred, and a tick for a moment once a tap completes it. */
@Composable
private fun TasksActionIcon(
    toolbar: ThreadToolbar,
    contentDescription: String?,
) {
    when {
        toolbar.taskJustDone -> Icon(Icons.Filled.Check, contentDescription, tint = TASK_DONE_TINT)
        toolbar.taskOpen -> Icon(Icons.AutoMirrored.Filled.PlaylistAddCheck, contentDescription, tint = MaterialTheme.colorScheme.primary)
        else -> Icon(ConversationToolbarAction.Tasks.icon, contentDescription)
    }
}
