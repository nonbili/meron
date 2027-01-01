package jp.nonbili.meron.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Surface
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberDrawerState
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountAliasParams
import jp.nonbili.meron.shared.AccountAliasesParams
import jp.nonbili.meron.shared.AccountAvatarParams
import jp.nonbili.meron.shared.AccountChatWallpaperParams
import jp.nonbili.meron.shared.AccountFlagParams
import jp.nonbili.meron.shared.AccountIdParams
import jp.nonbili.meron.shared.AccountMediaFileParams
import jp.nonbili.meron.shared.AccountNameParams
import jp.nonbili.meron.shared.AccountReorderParams
import jp.nonbili.meron.shared.AccountRssSyncIntervalParams
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.AddOAuthAccountParams
import jp.nonbili.meron.shared.AddPasswordAccountParams
import jp.nonbili.meron.shared.AddRssAccountParams
import jp.nonbili.meron.shared.AddRssFeedParams
import jp.nonbili.meron.shared.AttachmentReadParams
import jp.nonbili.meron.shared.AutodiscoverAccountParams
import jp.nonbili.meron.shared.ComposeDraft
import jp.nonbili.meron.shared.ContactSuggestParams
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.CopyThreadParams
import jp.nonbili.meron.shared.DiscardDraftParams
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.ExchangeOAuthCodeParams
import jp.nonbili.meron.shared.ExportOpmlParams
import jp.nonbili.meron.shared.FolderCreateParams
import jp.nonbili.meron.shared.FolderListParams
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ImportOpmlParams
import jp.nonbili.meron.shared.MarkAllReadParams
import jp.nonbili.meron.shared.MarkReadParams
import jp.nonbili.meron.shared.MarkStarredParams
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.MoveRssFeedParams
import jp.nonbili.meron.shared.MoveThreadParams
import jp.nonbili.meron.shared.RemoveRssFeedParams
import jp.nonbili.meron.shared.RssMarkReadParams
import jp.nonbili.meron.shared.RssMarkStarredParams
import jp.nonbili.meron.shared.RssThreadParams
import jp.nonbili.meron.shared.SendIdentity
import jp.nonbili.meron.shared.SharedMobileContract
import jp.nonbili.meron.shared.StarredItemSummary
import jp.nonbili.meron.shared.StorageUsage
import jp.nonbili.meron.shared.SyncMailParams
import jp.nonbili.meron.shared.SyncRssParams
import jp.nonbili.meron.shared.ThreadActionParams
import jp.nonbili.meron.shared.ThreadListParams
import jp.nonbili.meron.shared.ThreadReadParams
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSendIdentities
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.attachmentToDraftAttachment
import jp.nonbili.meron.shared.defaultOAuthRedirectUri
import jp.nonbili.meron.shared.detectReplyFromIdentity
import jp.nonbili.meron.shared.formatContactSuggestion
import jp.nonbili.meron.shared.formatSendIdentity
import jp.nonbili.meron.shared.forwardableAttachments
import jp.nonbili.meron.shared.isOAuthCallbackUrl
import jp.nonbili.meron.shared.isPotentialOAuthCallbackUrl
import jp.nonbili.meron.shared.messageEditAsNewDraft
import jp.nonbili.meron.shared.messageForwardDraft
import jp.nonbili.meron.shared.newDraftMessageId
import jp.nonbili.meron.shared.ownAddressList
import jp.nonbili.meron.shared.parseAccountListResponse
import jp.nonbili.meron.shared.parseAttachmentDataResponse
import jp.nonbili.meron.shared.parseAutodiscoverResponse
import jp.nonbili.meron.shared.parseContactSuggestResponse
import jp.nonbili.meron.shared.parseFolderListResponse
import jp.nonbili.meron.shared.parseMailtoUrl
import jp.nonbili.meron.shared.parseMediaFileUrlResponse
import jp.nonbili.meron.shared.parseOAuthCallbackUrlForRedirect
import jp.nonbili.meron.shared.parseOpmlExportResponse
import jp.nonbili.meron.shared.parseOpmlImportCountResponse
import jp.nonbili.meron.shared.parseStarredItemsResponse
import jp.nonbili.meron.shared.parseStorageUsageResponse
import jp.nonbili.meron.shared.parseThreadListPage
import jp.nonbili.meron.shared.parseThreadListResponse
import jp.nonbili.meron.shared.parseThreadReadPage
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.recipientTail
import jp.nonbili.meron.shared.replaceRecipientTail
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.toReplyMailParams
import jp.nonbili.meron.shared.toSaveDraftParams
import jp.nonbili.meron.shared.toSendMailParams
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.abs

// Rows from the end at which scrolling starts fetching the next page.
private const val THREAD_LIST_PAGINATION_MARGIN = 3

/**
 * Whether the thread list is scrolled close enough to its end to pull the next
 * page. [lastVisibleIndex] is null before anything is laid out — that, and an
 * empty list, are deliberately *not* near the bottom: the plain comparison also
 * holds for a list with no rows (`0 >= 0 - 3`), which fired pagination against a
 * list the user had never seen.
 */
internal fun threadListNearBottom(
    lastVisibleIndex: Int?,
    threadCount: Int,
): Boolean {
    if (lastVisibleIndex == null || threadCount == 0) return false
    return lastVisibleIndex >= threadCount - THREAD_LIST_PAGINATION_MARGIN
}

/**
 * A mailbox's retained thread-list position: the scroll state, and the id of the
 * row that was at the top of the list the last time it was on screen.
 *
 * The id has to outlive composition alongside the scroll state. The mail route
 * is disposed while a conversation is open, so an id remembered inside the list
 * would come back initialized to whatever arrived meanwhile and read as "no new
 * mail", while the retained scroll state re-anchors the arrivals off screen.
 */
internal class MailListPosition(
    val listState: LazyListState = LazyListState(),
) {
    var lastFirstThreadId: String? = null

    /** The last request to scroll to the top that was followed, so that coming
     *  back to the list isn't taken for another. */
    var lastScrollRequest = 0L
}

/**
 * Whether a list that just grew at the top should follow the arrivals up.
 *
 * New mail is prepended, and the keyed [LazyColumn] pins the viewport to the row
 * that was showing — so a list sitting at the top has the new rows pushed off
 * screen above it, with nothing to say they arrived. Only a list that was at the
 * top follows: anyone who has scrolled keeps their place.
 *
 * [previousFirstIndex] is where the old first row sits in the new list, so `> 0`
 * is the test for a prepend. A row that vanished (-1) or stayed put (0) means
 * the list was swapped wholesale (folder change, search) or did not grow at the
 * top, and neither is new mail.
 *
 * "Was at the top" is read from the last laid-out frame rather than the scroll
 * position, because this runs either side of the measure that re-anchors the
 * keyed list and the two regimes report different indices for the same viewport.
 * The layout is unambiguous in both: the old first row sits flush with the top
 * only for a list that was at the top. [firstVisibleKey] is null before anything
 * has been laid out, and then the untouched scroll position is the same answer.
 */
internal fun threadListShouldFollowNewThreads(
    previousFirstId: String,
    previousFirstIndex: Int,
    firstVisibleKey: Any?,
    firstVisibleOffset: Int,
    savedFirstVisibleIndex: Int,
    savedFirstVisibleScrollOffset: Int,
): Boolean {
    if (previousFirstIndex <= 0) return false
    if (firstVisibleKey != null) return firstVisibleKey == previousFirstId && firstVisibleOffset == 0
    return savedFirstVisibleIndex == 0 && savedFirstVisibleScrollOffset == 0
}

/** Scrolls a list to its top when asked to, and along with what arrives there. */
@Composable
internal fun FollowNewRows(
    position: MailListPosition,
    rows: List<MixedRow>,
    scrollToTopRequest: Long,
) {
    val listState = position.listState
    LaunchedEffect(scrollToTopRequest) {
        if (scrollToTopRequest == position.lastScrollRequest) return@LaunchedEffect
        position.lastScrollRequest = scrollToTopRequest
        listState.scrollToItem(0)
    }
    // Ride mail arriving at the top of a list the user is already sitting at the
    // top of. Every refresh other than pull-to-refresh leaves the scroll
    // position alone, so without this the new rows land above the viewport.
    val firstThreadId = rows.firstOrNull()?.key
    LaunchedEffect(position, firstThreadId) {
        val previousId = position.lastFirstThreadId
        position.lastFirstThreadId = firstThreadId
        if (previousId == null || previousId == firstThreadId) return@LaunchedEffect
        val firstVisible = listState.layoutInfo.visibleItemsInfo.firstOrNull()
        if (
            threadListShouldFollowNewThreads(
                previousFirstId = previousId,
                previousFirstIndex = rows.indexOfFirst { it.key == previousId },
                firstVisibleKey = firstVisible?.key,
                firstVisibleOffset = firstVisible?.offset ?: 0,
                savedFirstVisibleIndex = listState.firstVisibleItemIndex,
                savedFirstVisibleScrollOffset = listState.firstVisibleItemScrollOffset,
            )
        ) {
            listState.scrollToItem(0)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MailList(
    threads: List<ThreadSummary>,
    /** The chats a smart folder lists among its mail. */
    chats: List<Chat>,
    chatRow: @Composable (Chat) -> Unit,
    accounts: List<AccountSummary>,
    position: MailListPosition,
    scrollToTopRequest: Long,
    canLoadMore: Boolean,
    loadingMore: Boolean,
    onOpen: (ThreadSummary) -> Unit,
    onToggleStar: (ThreadSummary) -> Unit,
    onArchive: (ThreadSummary) -> Unit,
    onMove: (ThreadSummary) -> Unit,
    onDelete: (ThreadSummary) -> Unit,
    swipeStartToEndAction: SwipeAction,
    swipeEndToStartAction: SwipeAction,
    selectedThreadIds: Set<String>,
    selectionActive: Boolean,
    onToggleSelected: (ThreadSummary) -> Unit,
    onLongPress: (ThreadSummary) -> Unit,
    // Invoked with true when the user tapped the load-more button, false when
    // pagination auto-fired from scrolling near the bottom.
    onLoadMore: (userInitiated: Boolean) -> Unit,
    showSenderImages: Boolean,
    showAccountBadge: Boolean,
    viewedAccountId: String = "",
    viewedFolderId: String = "",
    folders: List<FolderSummary> = emptyList(),
    foldersByAccount: Map<String, List<FolderSummary>> = emptyMap(),
) {
    val listState = position.listState
    val rows = remember(threads, chats, canLoadMore) { mixChats(threads, chats, canLoadMore) }
    FollowNewRows(position, rows, scrollToTopRequest)
    var pendingFeedRemoval by remember { mutableStateOf<ThreadSummary?>(null) }
    val accountsById = remember(accounts) { accounts.associateBy { it.id } }
    val inboxLabel = tr("folders.roles.inbox")
    // Read the list through rememberUpdatedState so the derivation tracks the
    // current page count; a keyless remember would freeze the first list's size
    // into the closure and near-bottom detection would drift after reloads.
    val currentRows by rememberUpdatedState(rows)
    val nearBottom by remember(listState) {
        derivedStateOf {
            threadListNearBottom(
                lastVisibleIndex =
                    listState.layoutInfo.visibleItemsInfo
                        .lastOrNull()
                        ?.index,
                threadCount = currentRows.size,
            )
        }
    }
    LaunchedEffect(nearBottom, canLoadMore, loadingMore) {
        if (nearBottom && canLoadMore && !loadingMore) onLoadMore(false)
    }
    pendingFeedRemoval?.let { thread ->
        MeronAlertDialog(
            onDismissRequest = { pendingFeedRemoval = null },
            title = { Text(tr("feeds.actions.confirmDelete")) },
            text = { Text(tr("feeds.deleteHint")) },
            confirmButton = {
                TextButton(
                    onClick = {
                        pendingFeedRemoval = null
                        onArchive(thread)
                    },
                ) {
                    Text(tr("buttons.delete"), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingFeedRemoval = null }) { Text(tr("buttons.cancel")) }
            },
        )
    }
    LazyColumn(
        Modifier.fillMaxSize().appScrollbar(listState),
        state = listState,
        // Rows are cards on the canvas, a hair apart, the first and last
        // rounding the group off. The list scrolls on under the navigation bar.
        contentPadding =
            PaddingValues(start = ViewCardMargin, end = ViewCardMargin, top = 4.dp, bottom = 88.dp + navigationBarInset()),
        verticalArrangement = Arrangement.spacedBy(GroupedRowGap),
    ) {
        itemsIndexed(rows, key = { _, row -> row.key }) { index, row ->
            if (row is MixedRow.OfChat) {
                Box(Modifier.clip(groupedRowShape(index, rows.size)).background(MaterialTheme.colorScheme.surface)) { chatRow(row.chat) }
            }
            val thread = (row as? MixedRow.Mail)?.thread ?: return@itemsIndexed
            val folderLabel =
                foreignFolderLabel(
                    thread = thread,
                    viewedAccountId = viewedAccountId,
                    viewedFolderId = viewedFolderId,
                    folders = folders,
                    foldersByAccount = foldersByAccount,
                    accounts = accounts,
                    inboxLabel = inboxLabel,
                )
            Box(Modifier.clip(groupedRowShape(index, rows.size))) {
                if (selectionActive) {
                    MailRow(
                        thread = thread,
                        account = accountsById[thread.accountId].takeIf { showAccountBadge },
                        folderLabel = folderLabel,
                        showSenderImages = showSenderImages,
                        selected = thread.id in selectedThreadIds,
                        selectionActive = true,
                        onOpen = { onToggleSelected(thread) },
                        onLongPress = { onLongPress(thread) },
                        onToggleStar = { onToggleStar(thread) },
                    )
                } else {
                    val isRss = threadIdIsRss(thread.id)
                    // An item, or the "All" card: neither is a feed to remove.
                    val isRssItem = isRss && ((thread.threadId.isNotBlank() && thread.threadId != thread.id) || thread.allFeeds)
                    val dismissState = rememberSwipeToDismissBoxState()
                    val rowScope = rememberCoroutineScope()
                    val swipeable: (SwipeAction) -> Boolean = {
                        if (isRss) !isRssItem && it == SwipeAction.Delete else it != SwipeAction.None
                    }
                    val offered = setOf(swipeStartToEndAction, swipeEndToStartAction).filter(swipeable)
                    val runSwipe: (SwipeAction) -> Unit = { action ->
                        when {
                            action == SwipeAction.None -> Unit
                            isRss -> pendingFeedRemoval = thread
                            action == SwipeAction.Archive -> onArchive(thread)
                            action == SwipeAction.Move -> onMove(thread)
                            action == SwipeAction.Delete -> onDelete(thread)
                        }
                    }
                    SwipeToDismissBox(
                        state = dismissState,
                        // A feed is only ever removed, by a Delete swipe, and
                        // after asking; a feed's item (or the "All" card) is not
                        // swiped at all.
                        enableDismissFromStartToEnd = swipeable(swipeStartToEndAction),
                        enableDismissFromEndToStart = swipeable(swipeEndToStartAction),
                        // Called once a swipe is released past the threshold, not
                        // while dragging. An effect keyed on the settled value had
                        // the snap back cancel it before the action ran, so the
                        // first swipe did nothing (#180). The row snaps back
                        // after, so a removal that fails, or a feed removal
                        // cancelled in its dialog, leaves it swipeable again.
                        onDismiss = { direction ->
                            val action =
                                when (direction) {
                                    SwipeToDismissBoxValue.StartToEnd -> swipeStartToEndAction
                                    SwipeToDismissBoxValue.EndToStart -> swipeEndToStartAction
                                    SwipeToDismissBoxValue.Settled -> SwipeAction.None
                                }
                            runSwipe(action)
                            rowScope.launch { dismissState.snapTo(SwipeToDismissBoxValue.Settled) }
                        },
                        backgroundContent = {
                            val direction = dismissState.dismissDirection
                            val fromStart = direction == SwipeToDismissBoxValue.StartToEnd
                            val action = if (fromStart) swipeStartToEndAction else swipeEndToStartAction
                            val deleting = isRss || action == SwipeAction.Delete
                            Box(
                                Modifier
                                    .fillMaxSize()
                                    .background(
                                        if (deleting) {
                                            MaterialTheme.colorScheme.errorContainer
                                        } else {
                                            MaterialTheme.colorScheme.primaryContainer
                                        },
                                    ).padding(horizontal = 24.dp),
                                contentAlignment = if (fromStart) Alignment.CenterStart else Alignment.CenterEnd,
                            ) {
                                Icon(
                                    when {
                                        deleting -> Icons.Filled.Delete
                                        action == SwipeAction.Move -> Icons.Outlined.FolderOpen
                                        else -> Icons.Filled.Archive
                                    },
                                    contentDescription = if (isRss) tr("mobile.actions.removeFeed") else action.label(),
                                    tint =
                                        if (deleting) {
                                            MaterialTheme.colorScheme.onErrorContainer
                                        } else {
                                            MaterialTheme.colorScheme.onPrimaryContainer
                                        },
                                )
                            }
                        },
                    ) {
                        MailRow(
                            thread = thread,
                            account = accountsById[thread.accountId].takeIf { showAccountBadge },
                            folderLabel = folderLabel,
                            showSenderImages = showSenderImages,
                            selected = false,
                            selectionActive = false,
                            onOpen = { onOpen(thread) },
                            onLongPress = { onLongPress(thread) },
                            onToggleStar = { onToggleStar(thread) },
                            modifier = Modifier.swipeAccessibilityActions(offered, isRss, runSwipe),
                        )
                    }
                }
            }
        }
        if (canLoadMore || loadingMore) {
            item {
                Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                    if (loadingMore) {
                        CircularProgressIndicator(Modifier.size(24.dp))
                    } else {
                        OutlinedButton(onClick = { onLoadMore(true) }) {
                            Text(tr("threads.actions.loadMore"))
                        }
                    }
                }
            }
        }
    }
}

/**
 * The search box an app bar opens into, shared by the mail list and the board:
 * a filled pill with the query, search options and a clear button. The bar's
 * back arrow stands beside it, so it carries no search icon of its own and the
 * text gets the width. [leading] goes before the text, such as the column a
 * board search is narrowed to, and [onBackspaceEmpty] is a hardware Backspace
 * in the empty box.
 */
@Composable
internal fun HeaderSearchField(
    search: String,
    placeholder: String,
    onSearchChange: (String) -> Unit,
    onSearchSubmit: () -> Unit,
    onOpenOptions: (() -> Unit)? = null,
    focusRequester: FocusRequester? = null,
    onBackspaceEmpty: (() -> Unit)? = null,
    leading: (@Composable () -> Unit)? = null,
) {
    Surface(
        modifier = Modifier.fillMaxWidth().height(48.dp),
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
    ) {
        Row(
            Modifier.fillMaxWidth().padding(start = if (leading != null) 8.dp else 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            leading?.invoke()
            BasicTextField(
                value = search,
                onValueChange = onSearchChange,
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions =
                    KeyboardActions(
                        onSearch = { onSearchSubmit() },
                        onDone = { onSearchSubmit() },
                    ),
                textStyle = MaterialTheme.typography.bodyMedium.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                modifier =
                    Modifier
                        .weight(1f)
                        .padding(start = if (leading != null) 8.dp else 0.dp)
                        .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                        .onPreviewKeyEvent { event ->
                            if (event.type == KeyEventType.KeyUp && event.key == Key.Enter) {
                                onSearchSubmit()
                                true
                            } else if (
                                onBackspaceEmpty != null &&
                                event.type == KeyEventType.KeyDown &&
                                event.key == Key.Backspace &&
                                search.isEmpty()
                            ) {
                                onBackspaceEmpty()
                                true
                            } else {
                                false
                            }
                        },
                decorationBox = { innerTextField ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (search.isBlank()) {
                            Text(
                                placeholder,
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        innerTextField()
                    }
                },
            )
            if (onOpenOptions != null) {
                IconButton(onClick = onOpenOptions, modifier = Modifier.size(36.dp)) {
                    Icon(Icons.Filled.Tune, contentDescription = tr("search.options"), modifier = Modifier.size(18.dp))
                }
            }
            if (search.isNotBlank()) {
                IconButton(
                    onClick = {
                        onSearchChange("")
                        onSearchSubmit()
                    },
                    modifier = Modifier.size(36.dp),
                ) {
                    Icon(Icons.Filled.Close, contentDescription = tr("common.clearSearch"), modifier = Modifier.size(18.dp))
                }
            }
        }
    }
}

/** What swiping a row does, as actions for a screen reader to offer. */
@Composable
private fun Modifier.swipeAccessibilityActions(
    actions: List<SwipeAction>,
    isRss: Boolean,
    onAction: (SwipeAction) -> Unit,
): Modifier {
    val offered =
        actions.map { action ->
            val label = if (isRss) tr("mobile.actions.removeFeed") else action.label()
            CustomAccessibilityAction(label) {
                onAction(action)
                true
            }
        }
    return semantics { customActions = offered }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun MailRow(
    thread: ThreadSummary,
    account: AccountSummary?,
    folderLabel: String? = null,
    showSenderImages: Boolean,
    selected: Boolean,
    selectionActive: Boolean,
    onOpen: () -> Unit,
    /** Null leaves the long press to [modifier], as a Kanban card's drag does. */
    onLongPress: (() -> Unit)?,
    onToggleStar: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val unread = thread.unread
    val chat = LocalChatColors.current
    val senderLabel = thread.sender.ifBlank { thread.accountId }
    val showAvatar = LocalShowThreadAvatars.current
    val previewLine = LocalThreadPreviewLine.current
    val accountColor = account?.let { accountColorOrNull(it.color) }
    val badgeAccount = account.takeIf { accountColor == null }
    val hasDraft = thread.hasDraft || thread.folderRole == "drafts"
    val draftBadge = tr("chat.draft")
    val noSubject = tr("threads.noSubject")
    val primaryText = if (unread) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant
    // A read subject sits a step darker than its sender, so the line worth
    // scanning still leads once the row has gone quiet.
    val subjectText =
        if (unread) {
            MaterialTheme.colorScheme.onSurface
        } else {
            lerp(MaterialTheme.colorScheme.onSurfaceVariant, MaterialTheme.colorScheme.onSurface, 0.5f)
        }
    val rowSurface = MaterialTheme.colorScheme.surface
    val rowBackground =
        when {
            selected -> {
                MaterialTheme.colorScheme.primaryContainer
                    .copy(alpha = 0.65f)
                    .compositeOver(rowSurface)
            }

            // Every other row keeps the plain card, Gmail-style: unread
            // reads from the type (bold, full-strength) rather than a tint,
            // which would sink the row into the canvas.
            else -> {
                rowSurface
            }
        }
    Row(
        Modifier
            .fillMaxWidth()
            .background(rowBackground)
            .accountColorEdge(accountColor)
            .then(modifier)
            .combinedClickable(onClick = onOpen, onLongClick = onLongPress)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (selectionActive) {
            Box(Modifier.size(38.dp), contentAlignment = Alignment.Center) {
                Icon(
                    Icons.Filled.CheckCircle,
                    contentDescription = tr(if (selected) "common.selected" else "common.notSelected"),
                    tint = if (selected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant,
                    modifier = Modifier.size(24.dp),
                )
            }
        } else if (showAvatar) {
            ThreadAvatarWithAccountBadge(
                senderLabel = senderLabel,
                showSenderImages = showSenderImages,
                account = badgeAccount,
                senderAddr = thread.senderAddr,
                icon = Icons.Filled.RssFeed.takeIf { thread.allFeeds },
            )
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                // The name gives up width before the count does (weight without
                // fill), so the count stays pinned to the end of the sender
                // rather than drifting out to the timestamp.
                Row(
                    Modifier.weight(1f),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (!showAvatar && !selectionActive && badgeAccount != null) InlineAccountBadge(badgeAccount)
                    val me = tr("threads.me")
                    Text(
                        if (thread.senders.size > 1) {
                            val names = thread.senders.map { it.ifBlank { me } }
                            if (thread.sendersTruncated) {
                                names.first() + " .. " + names.drop(1).joinToString(", ")
                            } else {
                                names.joinToString(", ")
                            }
                        } else {
                            senderLabel.substringBefore('@')
                        },
                        fontSize = 13.sp,
                        fontWeight = if (unread) FontWeight.SemiBold else FontWeight.Medium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                        color = primaryText,
                    )
                    // Gmail-style thread size, shown only once a thread has a
                    // reply. It rides beside the sender so it never competes
                    // with the unread dot in the trailing slot.
                    if (thread.messageCount > 1) {
                        Text(
                            thread.messageCount.toString(),
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Normal,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(start = 4.dp),
                        )
                    }
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (!folderLabel.isNullOrBlank()) {
                        Surface(
                            modifier = Modifier.widthIn(max = 96.dp),
                            shape = RoundedCornerShape(4.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                        ) {
                            Text(
                                folderLabel,
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                                fontSize = 10.sp,
                                fontWeight = FontWeight.Medium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    val unreadContentDescription = tr("filters.unread")
                    Text(
                        formatInboxTimestamp(thread.dateEpochSeconds),
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Normal,
                        color = if (unread) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    if (unread) {
                        Box(
                            Modifier
                                .size(8.dp)
                                .clip(CircleShape)
                                .background(MaterialTheme.colorScheme.primary)
                                .semantics { contentDescription = unreadContentDescription },
                        )
                    }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                if (thread.muted) MutedIcon()
                Text(
                    buildAnnotatedString {
                        if (hasDraft) {
                            withStyle(
                                SpanStyle(
                                    color = MaterialTheme.colorScheme.error,
                                    fontWeight = FontWeight.Normal,
                                ),
                            ) {
                                append(draftBadge)
                                append(" ")
                            }
                        }
                        withStyle(
                            SpanStyle(
                                color = subjectText,
                                fontWeight = if (unread) FontWeight.SemiBold else FontWeight.Normal,
                            ),
                        ) {
                            append(thread.subject.ifBlank { noSubject })
                        }
                        if (!previewLine && thread.preview.isNotBlank()) {
                            withStyle(SpanStyle(color = MaterialTheme.colorScheme.onSurfaceVariant)) {
                                append(" — ${thread.preview}")
                            }
                        }
                    },
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                // An RSS account's "All" card has no star: its items are starred one by one.
                if (selectionActive || thread.allFeeds) {
                    Spacer(Modifier.size(30.dp))
                } else {
                    IconButton(onClick = onToggleStar, modifier = Modifier.size(30.dp)) {
                        Icon(
                            if (thread.starred) Icons.Filled.Star else Icons.Filled.StarBorder,
                            contentDescription = tr(if (thread.starred) "chat.unstar" else "chat.star"),
                            tint = if (thread.starred) chat.star else MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(22.dp),
                        )
                    }
                }
            }
            // Gmail-style third line: the preview under the subject, kept clear
            // of the star column like the chips below.
            if (previewLine && thread.preview.isNotBlank()) {
                Text(
                    thread.preview,
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(end = 30.dp),
                )
            }
            MailRowTagChips(thread.tags, Modifier.padding(top = 4.dp))
            if (thread.files.isNotEmpty()) {
                MailRowAttachmentChips(thread.files, Modifier.padding(top = 4.dp))
            }
        }
    }
}

@Composable
private fun MutedIcon() {
    Icon(
        Icons.Filled.NotificationsOff,
        contentDescription = tr("chats.muted"),
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.size(13.dp),
    )
}

/** How many chips a row names before collapsing the rest into "+N". */
private const val MAX_ATTACHMENT_CHIPS = 2

// Gmail-style attachment chips under a mail row: the first files by name, then
// a count of the rest. Display only — the row itself is the click target.
@Composable
internal fun MailRowAttachmentChips(
    files: List<MessageAttachment>,
    modifier: Modifier = Modifier,
) {
    val shown = files.take(MAX_ATTACHMENT_CHIPS)
    val rest = files.size - shown.size
    Row(
        modifier.padding(end = 30.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        shown.forEach { file ->
            Row(
                Modifier
                    .weight(1f, fill = false)
                    .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(50))
                    .padding(horizontal = 8.dp, vertical = 3.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Icon(
                    fileIconFor(file.filename, file.mimeType),
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.size(14.dp),
                )
                Text(
                    file.filename,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    color = MaterialTheme.colorScheme.onSurface,
                )
            }
        }
        if (rest > 0) {
            Text(
                "+$rest",
                fontSize = 11.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** Whether thread rows show the sender avatar (Settings, Appearance). */
internal val LocalShowThreadAvatars = compositionLocalOf { true }

/** Whether thread rows show the preview on a third line of its own (sender,
 *  subject, preview) rather than after the subject. */
internal val LocalThreadPreviewLine = compositionLocalOf { false }

/**
 * A mixed-account row's account, inline before the sender, for when there is
 * no sender avatar to badge and the account has no colour bar.
 */
@Composable
internal fun InlineAccountBadge(account: AccountSummary) {
    Box(Modifier.padding(end = 6.dp)) {
        AccountBadgeAvatar(
            label = account.displayName.ifBlank { account.email.ifBlank { account.id } },
            avatarUrl = account.avatarUrl,
            size = 16.dp,
            fallbackIcon = accountAvatarFallbackIcon(account),
        )
    }
}

@Composable
internal fun ThreadAvatarWithAccountBadge(
    senderLabel: String,
    showSenderImages: Boolean,
    account: AccountSummary?,
    senderAddr: String = "",
    // Drawn in place of a sender image or initials, as for an RSS account's
    // "All" card, which has no sender of its own.
    icon: ImageVector? = null,
) {
    Box(Modifier.size(38.dp)) {
        if (icon != null) {
            Avatar(senderLabel, 38.dp, icon)
        } else {
            SenderAvatar(label = senderLabel, enabled = showSenderImages, size = 38.dp, email = senderAddr)
        }
        if (account != null) {
            val label = account.displayName.ifBlank { account.email.ifBlank { account.id } }
            Box(
                Modifier
                    .align(Alignment.BottomStart)
                    // Hangs off the corner like desktop's, clear of the sender's initials.
                    .offset(x = (-4).dp, y = 4.dp)
                    .size(18.dp)
                    .clip(CircleShape)
                    .border(2.dp, MaterialTheme.colorScheme.surface, CircleShape),
            ) {
                AccountBadgeAvatar(
                    label = label,
                    avatarUrl = account.avatarUrl,
                    size = 18.dp,
                    fallbackIcon = accountAvatarFallbackIcon(account),
                )
            }
        }
    }
}

@Composable
internal fun AccountBadgeAvatar(
    label: String,
    avatarUrl: String,
    size: Dp,
    fallbackIcon: ImageVector? = null,
) {
    var image by remember(avatarUrl) { mutableStateOf<ImageBitmap?>(null) }

    LaunchedEffect(avatarUrl) {
        image = null
        if (avatarUrl.isNotBlank()) {
            image = withContext(ioDispatcher) { loadImageBitmapRef(avatarUrl, AVATAR_IMAGE_BYTES) }
        }
    }

    val current = image
    if (current != null) {
        Image(
            bitmap = current,
            contentDescription = trf("avatar.forLabel", label),
            contentScale = ContentScale.Crop,
            modifier = Modifier.size(size).clip(CircleShape),
        )
    } else {
        Avatar(label, size, fallbackIcon)
    }
}

@Composable
internal fun SenderAvatar(
    label: String,
    enabled: Boolean,
    size: Dp,
    fallbackName: String = label,
    // The sender's address when the caller has it. A row's label is usually
    // the display name alone, which has no address to look up.
    email: String = "",
) {
    val core = LocalAvatarCore.current
    val address = remember(email, label) { senderImageAddress(email, label) }
    // Ask for the pixels the circle covers, not a fixed 96: 38dp is 114px on
    // a 3x screen, and a smaller picture would be stretched soft.
    val sizePx = with(LocalDensity.current) { size.roundToPx() }
    var image by remember(address, enabled, core, sizePx) { mutableStateOf<KindedImageBitmap?>(null) }

    LaunchedEffect(address, enabled, core, sizePx) {
        image = null
        if (enabled && address != null && core != null) {
            image = loadSenderImage(core, address, sizePx)
        }
    }

    val current = image
    when {
        !enabled || current == null -> {
            Avatar(fallbackName, size)
        }

        // A favicon is a small domain icon, usually 16 to 64px. Like desktop,
        // inset it on a white disc at its own scale instead of stretching it
        // edge to edge, where it would come out blurry.
        current.kind == SENDER_IMAGE_KIND_FAVICON -> {
            Box(
                Modifier
                    .size(size)
                    .clip(CircleShape)
                    .background(Color.White)
                    .border(1.dp, Color.Black.copy(alpha = 0.05f), CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Image(
                    bitmap = current.bitmap,
                    contentDescription = trf("avatar.forLabel", label),
                    contentScale = ContentScale.Fit,
                    filterQuality = FilterQuality.High,
                    modifier = Modifier.size(size * FAVICON_INSET_FRACTION),
                )
            }
        }

        else -> {
            Image(
                bitmap = current.bitmap,
                contentDescription = trf("avatar.forLabel", label),
                contentScale = ContentScale.Crop,
                filterQuality = FilterQuality.High,
                modifier = Modifier.size(size).clip(CircleShape),
            )
        }
    }
}

/** Desktop draws a favicon at 58% of the avatar's width (Avatar.tsx). */
private const val FAVICON_INSET_FRACTION = 0.58f

@Composable
internal fun Avatar(
    name: String,
    size: Dp = 42.dp,
    fallbackIcon: ImageVector? = null,
) {
    Box(
        Modifier
            .size(size)
            .clip(CircleShape)
            .background(avatarBrush(name)),
        contentAlignment = Alignment.Center,
    ) {
        if (fallbackIcon != null) {
            Icon(
                fallbackIcon,
                contentDescription = trf("avatar.forLabel", name),
                tint = Color.White,
                modifier = Modifier.size(size * 0.55f),
            )
        } else {
            val fontSize = (size.value * 0.34f).sp
            Text(
                avatarInitials(name),
                color = Color.White,
                fontWeight = FontWeight.SemiBold,
                fontSize = fontSize,
                // The ambient line height is sized for body text, so at avatar
                // font sizes the extra leading pushes the initials off centre
                // (most visible on the 18dp account badge). Trim it to the glyph
                // box so the letters sit in the middle of the circle.
                lineHeight = fontSize,
                style =
                    LocalTextStyle.current.merge(
                        TextStyle(
                            platformStyle = avatarPlatformTextStyle,
                            lineHeightStyle =
                                LineHeightStyle(
                                    alignment = LineHeightStyle.Alignment.Center,
                                    trim = LineHeightStyle.Trim.Both,
                                ),
                        ),
                    ),
            )
        }
    }
}

/** RSS accounts fall back to a feed glyph instead of initials, matching desktop. */
internal fun accountAvatarFallbackIcon(account: AccountSummary): ImageVector? = if (accountSummaryIsRss(account)) Icons.Filled.RssFeed else null

internal fun extractEmail(value: String): String? {
    val match = Regex("[A-Z0-9._%+-]+@[A-Z0-9.-]+\\.[A-Z]{2,}", RegexOption.IGNORE_CASE).find(value)
    return match?.value?.trim()
}
