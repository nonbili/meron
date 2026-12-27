package jp.nonbili.meron.ui

import androidx.compose.animation.core.spring
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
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
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.DriveFileMove
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.BookmarkAdd
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.DoneAll
import androidx.compose.material.icons.filled.DriveFileRenameOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.FolderDelete
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.material3.Badge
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
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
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
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.folderIsTrash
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
import kotlin.math.roundToInt

@Composable
internal fun MailSearchFilterBar(
    search: String,
    filter: FilterMode,
    onSearchChange: (String) -> Unit,
    onSearchSubmit: () -> Unit,
    onFilterChange: (FilterMode) -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        OutlinedTextField(
            value = search,
            onValueChange = onSearchChange,
            modifier = Modifier.fillMaxWidth().height(44.dp),
            textStyle = MaterialTheme.typography.bodyMedium,
            placeholder = { Text(tr("mobile.mail.searchMail"), style = MaterialTheme.typography.bodyMedium) },
            leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null, modifier = Modifier.size(19.dp)) },
            trailingIcon = {
                if (search.isNotBlank()) {
                    IconButton(
                        onClick = {
                            onSearchChange("")
                            onSearchSubmit()
                        },
                        modifier = Modifier.size(34.dp),
                    ) {
                        Icon(Icons.Filled.Close, contentDescription = tr("common.clearSearch"), modifier = Modifier.size(18.dp))
                    }
                }
            },
            singleLine = true,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterMode.values().forEach { mode ->
                FilterChip(
                    selected = filter == mode,
                    onClick = { onFilterChange(mode) },
                    label = { Text(mode.label()) },
                )
            }
            Spacer(Modifier.weight(1f))
            TextButton(onClick = onSearchSubmit) {
                Text(tr("buttons.done"))
            }
        }
    }
}

@Composable
internal fun KanbanHeaderSearchField(
    search: String,
    searchScope: String,
    columns: List<KanbanColumnSpec>,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    onSearchChange: (String) -> Unit,
    onSearchScopeChange: (String) -> Unit,
    onSearchSubmit: () -> Unit,
    onOpenOptions: (() -> Unit)? = null,
    focusRequester: FocusRequester? = null,
) {
    val normalizedScope = searchScope.ifBlank { "all" }
    val scopedColumn = columns.firstOrNull { kanbanColumnKey(it) == normalizedScope }
    val clearScope = {
        onSearchScopeChange("all")
        onSearchSubmit()
    }
    HeaderSearchField(
        search = search,
        placeholder = tr("kanban.searchBoard"),
        onSearchChange = onSearchChange,
        onSearchSubmit = onSearchSubmit,
        onOpenOptions = onOpenOptions,
        focusRequester = focusRequester,
        // Backspace in an empty box takes the scope off, as with any token before a caret.
        onBackspaceEmpty = if (scopedColumn != null) clearScope else null,
        // A search narrowed to one column says which, as on desktop; clearing it searches them all.
        // It gives up its name for the query's room once typing starts.
        leading =
            scopedColumn?.let {
                { KanbanSearchScopeChip(it, accounts, foldersByAccount, showName = search.isEmpty(), onClear = clearScope) }
            },
    )
}

@Composable
private fun KanbanSearchScopeChip(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    showName: Boolean,
    onClear: () -> Unit,
) {
    val accent = MaterialTheme.colorScheme.primary
    // The whole chip is its own remove button, so it needs no × beside the text's.
    Row(
        Modifier
            .height(32.dp)
            .widthIn(max = 160.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(accent.copy(alpha = 0.1f))
            .clickable(onClickLabel = tr("kanban.searchScope.allColumns"), role = Role.Button, onClick = onClear)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        // Whose folder it is, since a board can hold the same folder of several accounts.
        ColumnAvatar(column, accounts, 16.dp)
        if (showName) {
            Text(
                searchScopeTitle(column, accounts, foldersByAccount),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                color = accent,
                modifier = Modifier.weight(1f, fill = false),
            )
        }
    }
}

@Composable
internal fun KanbanScreen(
    modifier: Modifier,
    accounts: List<AccountSummary>,
    accountsLoading: Boolean,
    board: KanbanBoardSpec?,
    columns: Map<String, KanbanColumnState>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    filter: FilterMode,
    attachmentsOnly: Boolean,
    search: String,
    searchScope: String,
    onOpen: (ThreadSummary, KanbanColumnSpec) -> Unit,
    selectedThreadIds: Set<String>,
    selectionActive: Boolean,
    /** The column the selection belongs to; cards elsewhere aren't selected. */
    selectionColumnKey: String?,
    onToggleSelected: (ThreadSummary, KanbanColumnSpec) -> Unit,
    onLongPress: (ThreadSummary, KanbanColumnSpec) -> Unit,
    /** Cards were dragged from one column and dropped on another: the held
     *  card, with the rest of its column's selection. */
    onDropThreads: (threads: List<ThreadSummary>, source: KanbanColumnSpec, target: KanbanColumnSpec) -> Unit,
    onToggleStar: (ThreadSummary) -> Unit,
    onRefreshColumn: (KanbanColumnSpec) -> Unit,
    onLoadMoreColumn: (KanbanColumnSpec) -> Unit,
    onMarkColumnAllRead: (KanbanColumnSpec) -> Unit,
    markingRead: Boolean,
    onEmptyColumnFolder: (KanbanColumnSpec, FolderSummary) -> Unit,
    onDeleteColumnFolder: (KanbanColumnSpec, FolderSummary) -> Unit,
    onRenameColumnFolder: (FolderSummary) -> Unit,
    onNewColumnFolder: (KanbanColumnSpec, AccountSummary) -> Unit,
    onRemoveColumn: (KanbanColumnSpec) -> Unit,
    /** The boards besides this one, for a column to move to by its ID. */
    otherBoards: List<KanbanBoardSpec>,
    onMoveColumnToBoard: (KanbanColumnSpec, String) -> Unit,
    onMoveColumn: (KanbanColumnSpec, Int) -> Unit,
    onSearchColumn: (KanbanColumnSpec) -> Unit,
    onSaveSearchColumn: (KanbanColumnSpec, String) -> Unit,
    /** Opens a saved search column's query for editing. */
    onEditSearchColumn: (KanbanColumnSpec) -> Unit,
    onRequestColumnFolders: (KanbanColumnSpec) -> Unit,
    onSwitchColumnFolder: (KanbanColumnSpec, String) -> Unit,
    onAddColumn: () -> Unit,
    showSenderImages: Boolean,
    kanbanColumnWidth: Dp,
    onOpenChat: (ChatRef) -> Unit,
    onChatDialog: (ChatDialog) -> Unit,
) {
    if (accountsLoading) {
        LoadingState(tr("mobile.status.loadingAccounts"))
        return
    }
    if (accounts.isEmpty()) {
        EmptyState(
            icon = Icons.Filled.PersonAdd,
            title = tr("empty.welcomeTitle"),
            text = tr("empty.kanbanSetupText"),
            actionLabel = tr("accounts.actions.addAccount"),
            onAction = {},
        )
        return
    }
    val boardColumns = board?.columns.orEmpty()
    // Kept while a chat opened from the board covers it.
    var minimizedColumns by rememberSaveable(board?.id, stateSaver = listSaver(save = { it.toList() }, restore = { it.toSet() })) {
        mutableStateOf(emptySet<String>())
    }
    val holdSlop = with(LocalDensity.current) { 12.dp.toPx() }
    val currentOnLongPress by rememberUpdatedState(onLongPress)
    val currentOnDropThreads by rememberUpdatedState(onDropThreads)
    val currentColumns by rememberUpdatedState(columns)
    val currentSelectedIds by rememberUpdatedState(selectedThreadIds)
    val currentSelectionKey by rememberUpdatedState(selectionColumnKey)
    val currentFilter by rememberUpdatedState(filter)
    val currentSearch by rememberUpdatedState(search to searchScope)
    val currentAttachmentsOnly by rememberUpdatedState(attachmentsOnly)
    val cardDrag =
        remember(holdSlop) {
            KanbanCardDragState(
                onDrop = { threads, source, target -> currentOnDropThreads(threads, source, target) },
                onHold = { thread, source ->
                    // Read before the hold joins the card to the selection: a hold in
                    // another column starts a new selection there, of this card alone.
                    val key = kanbanColumnKey(source)
                    val selected = if (key == currentSelectionKey) currentSelectedIds else emptySet()
                    currentOnLongPress(thread, source)
                    // Only the cards on screen: a selected card the filter has since
                    // hidden isn't seen going.
                    val (query, scope) = currentSearch
                    val others =
                        kanbanColumnVisibleThreads(
                            source,
                            currentColumns[key]?.threads.orEmpty(),
                            currentFilter,
                            query,
                            scope,
                            currentAttachmentsOnly,
                        ).filter { it.id != thread.id && it.id in selected }
                            .distinctBy { it.id }
                    listOf(thread) + others
                },
                holdSlop = holdSlop,
            )
        }
    var boardOrigin by remember { mutableStateOf(Offset.Zero) }
    Box(
        modifier
            .background(MaterialTheme.colorScheme.background)
            .onGloballyPositioned { boardOrigin = it.positionInRoot() },
    ) {
        // The picked board background, drawn as the thread view draws an
        // account's chat wallpaper; the columns are opaque cards on top of it.
        if (board != null && (board.wallpaperPresetId.isNotBlank() || board.wallpaperUrl.isNotBlank())) {
            ChatWallpaperBackground(
                presetId = board.wallpaperPresetId,
                customUrl = board.wallpaperUrl,
                modifier = Modifier.matchParentSize(),
            )
        }
        Column(Modifier.fillMaxSize()) {
            if (boardColumns.isEmpty()) {
                // Centred in what shows above the navigation bar.
                Box(Modifier.fillMaxSize().padding(bottom = navigationBarInset())) {
                    EmptyState(
                        icon = Icons.Filled.ViewKanban,
                        title = tr("empty.noColumns"),
                        text = tr("empty.noColumnsText"),
                        actionLabel = tr("kanban.actions.addColumn"),
                        onAction = onAddColumn,
                    )
                }
            } else {
                val boardRowState = rememberLazyListState()
                val scope = rememberCoroutineScope()
                val density = LocalDensity.current
                val haptics = LocalHapticFeedback.current
                val currentBoardColumns by rememberUpdatedState(boardColumns)
                val currentOnMoveColumn by rememberUpdatedState(onMoveColumn)
                val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
                val columnDrag =
                    remember(boardRowState, density, rtl) {
                        KanbanColumnDragState(
                            listState = boardRowState,
                            scope = scope,
                            edgeZone = with(density) { 56.dp.toPx() },
                            maxScrollStep = with(density) { 14.dp.toPx() },
                            rtl = rtl,
                            swapSlop = with(density) { 8.dp.toPx() },
                            onMove = { key, delta ->
                                currentBoardColumns.firstOrNull { kanbanColumnKey(it) == key }?.let { currentOnMoveColumn(it, delta) }
                            },
                        )
                    }
                // While a column is carried the board shows where it would land;
                // a column that comes or goes meanwhile keeps its own place.
                val shownColumns =
                    columnDrag.order?.let { order ->
                        val byKey = boardColumns.associateBy(::kanbanColumnKey)
                        order.mapNotNull { byKey[it] } + boardColumns.filter { kanbanColumnKey(it) !in order }
                    } ?: boardColumns
                val pickUpColumn = { key: String ->
                    Modifier.kanbanColumnDragHandle(
                        drag = columnDrag,
                        key = key,
                        columnKeys = { currentBoardColumns.map(::kanbanColumnKey) },
                        onPickUp = { haptics.performHapticFeedback(HapticFeedbackType.LongPress) },
                    )
                }
                LazyRow(
                    // The columns run off the bottom of the screen, under the
                    // navigation bar; the board's own scrollbar stays clear of it.
                    Modifier.fillMaxSize().appScrollbar(boardRowState, Orientation.Horizontal, endOffset = -navigationBarInset()),
                    state = boardRowState,
                    contentPadding = PaddingValues(start = 12.dp, top = 8.dp, end = 12.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    items(shownColumns, key = { kanbanColumnKey(it) }) { column ->
                        val key = kanbanColumnKey(column)
                        val carried = columnDrag.key == key
                        val placement =
                            Modifier
                                // The carried column follows the finger, not the row.
                                .animateItem(fadeInSpec = null, fadeOutSpec = null, placementSpec = if (carried) null else spring())
                                .then(
                                    if (carried) {
                                        Modifier.zIndex(1f).graphicsLayer {
                                            translationX = columnDrag.translationOf(key)
                                            shadowElevation = 8.dp.toPx()
                                            shape = KanbanColumnShape
                                            alpha = 0.94f
                                        }
                                    } else {
                                        Modifier
                                    },
                                )
                        if (key in minimizedColumns) {
                            val state = columns[key] ?: KanbanColumnState()
                            val chatUnread =
                                LocalChats.current
                                    ?.takeIf { isChatSource(column.accountId) }
                                    ?.listedIn(listOf(column.accountId to column.folderId))
                                    ?.sumOf { it.news }
                                    ?.toInt()
                            KanbanMinimizedColumn(
                                column = column,
                                accounts = accounts,
                                foldersByAccount = foldersByAccount,
                                unread = chatUnread ?: kanbanColumnUnreadCount(column, state.unreadCount, state.threads),
                                onRestore = { minimizedColumns = minimizedColumns - key },
                                modifier = placement.then(pickUpColumn(key)),
                            )
                        } else if (isChatSource(column.accountId)) {
                            ChatColumn(
                                column = column,
                                accounts = accounts,
                                filter = filter,
                                attachmentsOnly = attachmentsOnly,
                                search = if (searchScope.ifBlank { "all" } == "all" || searchScope == key) search else "",
                                width = kanbanColumnWidth,
                                onOpen = onOpenChat,
                                onDialog = onChatDialog,
                                onSearch = { onSearchColumn(column) },
                                onMinimize = { minimizedColumns = minimizedColumns + key },
                                onRemove = { onRemoveColumn(column) },
                                otherBoards = otherBoards,
                                onMoveToBoard = { boardId -> onMoveColumnToBoard(column, boardId) },
                                onMoveLeft = { onMoveColumn(column, -1) },
                                onMoveRight = { onMoveColumn(column, 1) },
                                modifier = placement,
                                headerModifier = pickUpColumn(key),
                            )
                        } else {
                            KanbanColumn(
                                column = column,
                                state = columns[key] ?: KanbanColumnState(),
                                accounts = accounts,
                                foldersByAccount = foldersByAccount,
                                filter = filter,
                                attachmentsOnly = attachmentsOnly,
                                search = search,
                                searchScope = searchScope,
                                onOpen = onOpen,
                                selectedThreadIds = selectedThreadIds,
                                selectionActive = selectionActive,
                                selectionColumnKey = selectionColumnKey,
                                onToggleSelected = { onToggleSelected(it, column) },
                                cardDrag = cardDrag,
                                onToggleStar = onToggleStar,
                                onRefresh = { onRefreshColumn(column) },
                                onLoadMore = { onLoadMoreColumn(column) },
                                onMarkAllRead = { onMarkColumnAllRead(column) },
                                markingRead = markingRead,
                                onEmptyFolder = { folder -> onEmptyColumnFolder(column, folder) },
                                onDeleteFolder = { folder -> onDeleteColumnFolder(column, folder) },
                                onRenameFolder = onRenameColumnFolder,
                                onNewFolder = { account -> onNewColumnFolder(column, account) },
                                onRemove = { onRemoveColumn(column) },
                                otherBoards = otherBoards,
                                onMoveToBoard = { boardId -> onMoveColumnToBoard(column, boardId) },
                                onMoveLeft = { onMoveColumn(column, -1) },
                                onMoveRight = { onMoveColumn(column, 1) },
                                onMinimize = { minimizedColumns = minimizedColumns + key },
                                onSearch = { onSearchColumn(column) },
                                onSaveSearch = { query -> onSaveSearchColumn(column, query) },
                                onEditSearch = { onEditSearchColumn(column) },
                                // A saved search only collides with the same search on another folder.
                                otherColumnFolderIds =
                                    boardColumns
                                        .filter { it.accountId == column.accountId && it.folderId != column.folderId && it.query == column.query }
                                        .map { it.folderId }
                                        .toSet(),
                                onRequestFolders = { onRequestColumnFolders(column) },
                                onSwitchFolder = { folderId -> onSwitchColumnFolder(column, folderId) },
                                showSenderImages = showSenderImages,
                                kanbanColumnWidth = kanbanColumnWidth,
                                modifier = placement,
                                headerModifier = pickUpColumn(key),
                            )
                        }
                    }
                    item(key = "kanban-add-column") {
                        KanbanAddColumnRail(onClick = onAddColumn)
                    }
                }
            }
        }
        val carried = cardDrag.thread
        if (carried != null && cardDrag.lifted) {
            val count = cardDrag.threads.size
            // The card under the finger, held where it was picked up; several
            // read as a stack, with how many on its corner.
            Box(
                Modifier
                    .offset {
                        val at = cardDrag.pointer - boardOrigin - cardDrag.grab
                        IntOffset(at.x.roundToInt(), at.y.roundToInt())
                    }.width(kanbanColumnWidth),
            ) {
                if (count > 1) {
                    Surface(
                        modifier = Modifier.matchParentSize().offset(6.dp, 6.dp).alpha(0.7f),
                        shape = RoundedCornerShape(8.dp),
                        shadowElevation = 4.dp,
                    ) {}
                }
                Surface(
                    modifier = Modifier.alpha(0.92f),
                    shape = RoundedCornerShape(8.dp),
                    shadowElevation = 8.dp,
                ) {
                    MailRow(
                        thread = carried,
                        account = null,
                        showSenderImages = showSenderImages,
                        selected = false,
                        selectionActive = false,
                        onOpen = {},
                        onLongPress = null,
                        onToggleStar = {},
                    )
                }
                if (count > 1) {
                    Badge(
                        modifier = Modifier.align(Alignment.TopEnd).offset(6.dp, (-6).dp),
                        containerColor = MaterialTheme.colorScheme.primary,
                        contentColor = MaterialTheme.colorScheme.onPrimary,
                    ) {
                        Text(count.toString())
                    }
                }
            }
            // Over the carried card, so the chip under the finger stays in sight.
            KanbanDropBar(
                drag = cardDrag,
                // Mail can't be moved to a chat.
                columns = boardColumns.filterNot { isChatSource(it.accountId) },
                accounts = accounts,
                foldersByAccount = foldersByAccount,
                modifier = Modifier.align(Alignment.TopCenter),
            )
        }
    }
}

/**
 * Every other column of the board as a chip, shown while a card is carried: a
 * phone shows about one column at a time, so the one to drop on is usually off
 * screen.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun KanbanDropBar(
    drag: KanbanCardDragState,
    columns: List<KanbanColumnSpec>,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    modifier: Modifier = Modifier,
) {
    val sourceKey = drag.source?.let(::kanbanColumnKey)
    val targetKey = drag.target?.let(::kanbanColumnKey)
    // Two accounts' Inbox columns would read alike without the account.
    val manyAccounts =
        columns
            .map { it.accountId }
            .filter { it != UNIFIED_ACCOUNT_ID }
            .distinct()
            .size > 1
    Surface(
        modifier =
            modifier
                .padding(horizontal = 12.dp, vertical = 8.dp)
                .fillMaxWidth()
                .onGloballyPositioned { drag.barBounds = it.boundsInRoot() },
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shadowElevation = 6.dp,
    ) {
        FlowRow(
            Modifier.padding(10.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            columns.filter { kanbanColumnKey(it) != sourceKey }.forEach { column ->
                val key = kanbanColumnKey(column)
                val hovered = key == targetKey
                val title = searchScopeTitle(column, accounts, foldersByAccount)
                val account = accounts.firstOrNull { it.id == column.accountId }.takeIf { manyAccounts }
                val label = account?.let { "${it.displayName.ifBlank { it.email }} / $title" } ?: title
                DisposableEffect(key) {
                    onDispose { drag.chipZones.remove(key) }
                }
                Text(
                    label,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    color = if (hovered) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier =
                        Modifier
                            .onGloballyPositioned { drag.chipZones[key] = KanbanDropZone(column, it.boundsInRoot()) }
                            .clip(RoundedCornerShape(12.dp))
                            .background(if (hovered) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceVariant)
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                )
            }
        }
    }
}

@Composable
private fun KanbanAddColumnRail(onClick: () -> Unit) {
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxHeight().width(48.dp),
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surface.copy(alpha = 0.72f),
        border =
            androidx.compose.foundation.BorderStroke(
                1.dp,
                MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.85f),
            ),
    ) {
        Box(contentAlignment = Alignment.Center) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.surface.copy(alpha = 0.9f),
                tonalElevation = 2.dp,
            ) {
                Box(Modifier.size(32.dp), contentAlignment = Alignment.Center) {
                    Icon(
                        Icons.Filled.Add,
                        contentDescription = tr("kanban.actions.addColumn"),
                        modifier = Modifier.size(18.dp),
                        tint = MaterialTheme.colorScheme.primary,
                    )
                }
            }
        }
    }
}

@Composable
internal fun FilterModeButton(
    value: FilterMode,
    onChange: (FilterMode) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { expanded = true }) {
            Icon(Icons.Filled.FilterList, contentDescription = tr("filters.label"))
        }
        MeronDropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
            FilterMode.values().forEach { mode ->
                DropdownMenuItem(
                    text = { Text(mode.label()) },
                    onClick = {
                        expanded = false
                        onChange(mode)
                    },
                )
            }
        }
    }
}

/** A column is a card that runs off the bottom of the screen, under the
 *  navigation bar, so only its top corners round. */
internal val KanbanColumnShape = RoundedCornerShape(topStart = 8.dp, topEnd = 8.dp)

@Composable
internal fun KanbanColumn(
    column: KanbanColumnSpec,
    state: KanbanColumnState,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    filter: FilterMode,
    attachmentsOnly: Boolean,
    search: String,
    searchScope: String,
    onOpen: (ThreadSummary, KanbanColumnSpec) -> Unit,
    selectedThreadIds: Set<String>,
    selectionActive: Boolean,
    selectionColumnKey: String?,
    onToggleSelected: (ThreadSummary) -> Unit,
    cardDrag: KanbanCardDragState,
    onToggleStar: (ThreadSummary) -> Unit,
    onRefresh: () -> Unit,
    onLoadMore: () -> Unit,
    onMarkAllRead: () -> Unit,
    markingRead: Boolean,
    onEmptyFolder: (FolderSummary) -> Unit,
    onDeleteFolder: (FolderSummary) -> Unit,
    onRenameFolder: (FolderSummary) -> Unit,
    onNewFolder: (AccountSummary) -> Unit,
    onRemove: () -> Unit,
    /** The boards the column can move to. */
    otherBoards: List<KanbanBoardSpec>,
    onMoveToBoard: (String) -> Unit,
    onMoveLeft: () -> Unit,
    onMoveRight: () -> Unit,
    onMinimize: () -> Unit,
    onSearch: () -> Unit,
    onSaveSearch: (String) -> Unit,
    onEditSearch: () -> Unit,
    otherColumnFolderIds: Set<String>,
    onRequestFolders: () -> Unit,
    onSwitchFolder: (String) -> Unit,
    showSenderImages: Boolean,
    kanbanColumnWidth: Dp,
    modifier: Modifier = Modifier,
    /** On the header: a long press there picks the column up. */
    headerModifier: Modifier = Modifier,
) {
    val visibleThreads = kanbanColumnVisibleThreads(column, state.threads, filter, search, searchScope, attachmentsOnly)
    val canLoadMore = state.nextCursor.isNotBlank() || state.accountCursors.isNotEmpty()
    val accountsById = remember(accounts) { accounts.associateBy { it.id } }
    val showAccountBadge = column.accountId == UNIFIED_ACCOUNT_ID
    val columnKey = kanbanColumnKey(column)
    // A selection stays in the column it was made in; a tap here while another
    // column has one starts a new selection here instead (onToggleSelected).
    val selectionHere = selectionActive && selectionColumnKey == columnKey
    val dropTarget = cardDrag.target?.let(::kanbanColumnKey) == columnKey
    // Cards carried out of this column are left behind faintly.
    val carriedFromHere = cardDrag.lifted && cardDrag.source?.let(::kanbanColumnKey) == columnKey
    val haptics = LocalHapticFeedback.current
    DisposableEffect(columnKey) {
        onDispose { cardDrag.columnZones.remove(columnKey) }
    }
    Card(
        modifier =
            modifier
                .width(kanbanColumnWidth)
                .fillMaxSize()
                .onGloballyPositioned { cardDrag.columnZones[columnKey] = KanbanDropZone(column, it.boundsInRoot()) }
                .border(
                    if (dropTarget) 2.dp else 1.dp,
                    if (dropTarget) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant,
                    KanbanColumnShape,
                ),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        shape = KanbanColumnShape,
    ) {
        Column(Modifier.fillMaxSize()) {
            KanbanColumnHeader(
                column = column,
                accounts = accounts,
                foldersByAccount = foldersByAccount,
                unread = kanbanColumnUnreadCount(column, state.unreadCount, state.threads),
                otherColumnFolderIds = otherColumnFolderIds,
                onRefresh = onRefresh,
                onMarkAllRead = onMarkAllRead,
                markingRead = markingRead,
                onEmptyFolder = onEmptyFolder,
                onDeleteFolder = onDeleteFolder,
                onRenameFolder = onRenameFolder,
                onNewFolder = onNewFolder,
                onRemove = onRemove,
                otherBoards = otherBoards,
                onMoveToBoard = onMoveToBoard,
                onMoveLeft = onMoveLeft,
                onMoveRight = onMoveRight,
                onMinimize = onMinimize,
                onSearch = onSearch,
                // Offered once the column is showing a search's results, with
                // the query that produced them.
                shownSearch = state.cursorView.query,
                onSaveSearch = onSaveSearch,
                onEditSearch = onEditSearch,
                onRequestFolders = onRequestFolders,
                onSwitchFolder = onSwitchFolder,
                modifier = headerModifier,
            )
            if (state.loading) {
                Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(Modifier.size(24.dp))
                }
            }
            if (state.error != null) {
                Text(
                    state.error,
                    color = MaterialTheme.colorScheme.error,
                    fontSize = 12.sp,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!state.loading && visibleThreads.isEmpty()) {
                Column(
                    Modifier.fillMaxSize().padding(18.dp).padding(bottom = navigationBarInset()),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text(
                        if (search.isBlank() && column.query.isBlank()) {
                            tr(
                                when (filter) {
                                    FilterMode.All -> "kanban.emptyAllColumn"
                                    FilterMode.Unread -> "kanban.emptyUnreadColumn"
                                    FilterMode.Starred -> "kanban.emptyStarredColumn"
                                },
                            )
                        } else {
                            tr("mobile.mail.noSearchMatches")
                        },
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        fontSize = 13.sp,
                    )
                    // A narrowed page can come back empty with older mail still
                    // to read, and an empty column has nothing to scroll.
                    if (canLoadMore) {
                        TextButton(onClick = onLoadMore, enabled = !state.loadingMore) {
                            Text(if (state.loadingMore) tr("common.loading") else tr("threads.actions.loadMore"))
                        }
                    }
                }
            } else {
                val columnListState = rememberLazyListState()
                // Read the list through rememberUpdatedState so the derivation
                // tracks the current page count; a keyless remember would freeze
                // the first list's size into the closure and near-bottom
                // detection would drift after reloads.
                val currentThreads by rememberUpdatedState(visibleThreads)
                val nearBottom by remember {
                    derivedStateOf {
                        val lastVisible =
                            columnListState.layoutInfo.visibleItemsInfo
                                .lastOrNull()
                                ?.index ?: 0
                        lastVisible >= currentThreads.size - 3
                    }
                }
                LaunchedEffect(nearBottom, canLoadMore, state.loadingMore) {
                    if (nearBottom && canLoadMore && !state.loadingMore) onLoadMore()
                }
                val inboxLabel = tr("folders.roles.inbox")
                LazyColumn(
                    Modifier.fillMaxSize().appScrollbar(columnListState),
                    state = columnListState,
                    // The last rows clear the compose button as well as the bar.
                    contentPadding = PaddingValues(bottom = 88.dp + navigationBarInset()),
                ) {
                    items(visibleThreads, key = { it.id }) { thread ->
                        var rowCoordinates by remember { mutableStateOf<LayoutCoordinates?>(null) }
                        val currentThread by rememberUpdatedState(thread)
                        val currentColumn by rememberUpdatedState(column)
                        MailRow(
                            thread = thread,
                            account = accountsById[thread.accountId].takeIf { showAccountBadge },
                            folderLabel =
                                foreignFolderLabel(
                                    thread = thread,
                                    viewedAccountId = column.accountId,
                                    viewedFolderId = column.folderId,
                                    folders = emptyList(),
                                    foldersByAccount = foldersByAccount,
                                    accounts = accounts,
                                    inboxLabel = inboxLabel,
                                ),
                            showSenderImages = showSenderImages,
                            selected = selectionHere && thread.id in selectedThreadIds,
                            selectionActive = selectionHere,
                            onOpen = {
                                if (cardDrag.releaseHeld()) {
                                    // The release of a long press, taken by the drag.
                                } else if (selectionActive) {
                                    onToggleSelected(thread)
                                } else {
                                    onOpen(thread, column)
                                }
                            },
                            // A long press picks the card up to drop on another
                            // column; let go in place, it selects the card.
                            onLongPress = null,
                            onToggleStar = { onToggleStar(thread) },
                            modifier =
                                Modifier
                                    .onGloballyPositioned { rowCoordinates = it }
                                    // Left behind faintly while it is carried elsewhere.
                                    .alpha(if (carriedFromHere && thread.id in cardDrag.threadIds) 0.35f else 1f)
                                    .pointerInput(cardDrag) {
                                        detectDragGesturesAfterLongPress(
                                            onDragStart = { offset ->
                                                val origin = rowCoordinates?.positionInRoot() ?: Offset.Zero
                                                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                                cardDrag.start(currentThread, currentColumn, origin + offset, offset)
                                            },
                                            onDragEnd = { cardDrag.drop() },
                                            onDragCancel = { cardDrag.cancel() },
                                        ) { change, amount ->
                                            change.consume()
                                            cardDrag.moveBy(amount)
                                        }
                                    },
                        )
                        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f))
                    }
                    if (canLoadMore || state.loadingMore) {
                        item {
                            Box(Modifier.fillMaxWidth().padding(8.dp), contentAlignment = Alignment.Center) {
                                if (state.loadingMore) {
                                    CircularProgressIndicator(Modifier.size(22.dp))
                                } else {
                                    OutlinedButton(onClick = onLoadMore) {
                                        Text(tr("threads.actions.loadMore"))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** A long press on a column's header carries it; a screen reader, which can't
 *  drag, moves it a place at a time instead. */
@Composable
internal fun Modifier.columnMoveActions(
    onMoveLeft: () -> Unit,
    onMoveRight: () -> Unit,
): Modifier {
    val moveLeftLabel = tr("kanban.actions.moveColumnLeft")
    val moveRightLabel = tr("kanban.actions.moveColumnRight")
    // A right-to-left board puts the earlier columns on the right.
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val moveLeft = if (rtl) onMoveRight else onMoveLeft
    val moveRight = if (rtl) onMoveLeft else onMoveRight
    return semantics {
        customActions =
            listOf(
                CustomAccessibilityAction(moveLeftLabel) {
                    moveLeft()
                    true
                },
                CustomAccessibilityAction(moveRightLabel) {
                    moveRight()
                    true
                },
            )
    }
}

@Composable
internal fun KanbanColumnHeader(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    unread: Int,
    /** Folders of this account already open as their own column on the board. */
    otherColumnFolderIds: Set<String>,
    onRefresh: () -> Unit,
    onMarkAllRead: () -> Unit,
    markingRead: Boolean,
    onEmptyFolder: (FolderSummary) -> Unit,
    onDeleteFolder: (FolderSummary) -> Unit,
    onRenameFolder: (FolderSummary) -> Unit,
    onNewFolder: (AccountSummary) -> Unit,
    onRemove: () -> Unit,
    /** The boards the column can move to. */
    otherBoards: List<KanbanBoardSpec>,
    onMoveToBoard: (String) -> Unit,
    onMoveLeft: () -> Unit,
    onMoveRight: () -> Unit,
    onMinimize: () -> Unit,
    onSearch: () -> Unit,
    shownSearch: String,
    onSaveSearch: (String) -> Unit,
    onEditSearch: () -> Unit,
    onRequestFolders: () -> Unit,
    onSwitchFolder: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var menuOpen by remember { mutableStateOf(false) }
    var boardsOpen by remember { mutableStateOf(false) }
    val savedSearch = column.query.isNotBlank()
    val account = accounts.firstOrNull { it.id == column.accountId }
    // A unified column is repointed by role — each account answers from its own
    // Sent/Archive/… — so it offers the fixed role list rather than any one
    // account's folders. An RSS account offers its own once it has any besides
    // its Inbox.
    val accountFolders = foldersByAccount[column.accountId].orEmpty()
    val isRssColumn = account != null && accountSummaryIsRss(account)
    val switchableFolders =
        when {
            column.accountId == UNIFIED_ACCOUNT_ID -> unifiedFolders()
            account == null -> emptyList()
            isRssColumn && !feedFoldersOffered(accountFolders, column.folderId) -> emptyList()
            else -> accountFolders
        }
    // Emptying is offered only for a per-account Trash or Junk column; a unified
    // column spans accounts and has no single folder to empty.
    // Nor a saved search, which shows only some of its folder.
    val emptiableFolder =
        if (column.accountId == UNIFIED_ACCOUNT_ID || savedSearch) {
            null
        } else {
            foldersByAccount[column.accountId]?.firstOrNull { folder ->
                folder.name == column.folderId && (folder.role == "trash" || folder.role == "junk")
            }
        }
    // Deleting the folder itself is offered only for an ordinary per-account
    // folder; anything nested under it goes too — see `deletableFolder`.
    val deletableColumnFolder =
        if (savedSearch) null else deletableFolder(foldersByAccount[column.accountId].orEmpty(), column.accountId, column.folderId)
    // Any folder that can be deleted can be renamed.
    val renamableColumnFolder = deletableColumnFolder
    // Any single mail or feed account can gain a folder, which the column then shows.
    val newFolderAccount = account?.takeIf { column.accountId != UNIFIED_ACCOUNT_ID }
    Row(
        modifier
            .columnMoveActions(onMoveLeft, onMoveRight)
            .fillMaxWidth()
            .height(48.dp)
            .padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        KanbanColumnAvatar(column, accounts)
        Row(
            Modifier.weight(1f),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            val canSwitchFolder =
                column.accountId == UNIFIED_ACCOUNT_ID ||
                    (account != null && (!isRssColumn || feedFoldersOffered(accountFolders, column.folderId)))
            FolderSwitcher(
                label = columnTitle(column, accounts, foldersByAccount),
                folders = switchableFolders,
                currentFolderId = column.folderId,
                onRequestFolders = onRequestFolders,
                onSelectFolder = onSwitchFolder,
                modifier = Modifier.weight(1f, fill = false),
                enabled = canSwitchFolder,
                takenFolderIds = otherColumnFolderIds,
            )
            if (unread > 0) {
                KanbanUnreadBadge(unread)
            }
        }
        IconButton(onClick = onMinimize, modifier = Modifier.size(34.dp)) {
            Icon(Icons.Filled.Remove, contentDescription = tr("kanban.actions.minimizeColumn"), modifier = Modifier.size(18.dp))
        }
        Box {
            IconButton(onClick = { menuOpen = true }, modifier = Modifier.size(34.dp)) {
                Icon(Icons.Filled.MoreVert, contentDescription = tr("kanban.actions.columnActions"), modifier = Modifier.size(18.dp))
            }
            MeronDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                DropdownMenuItem(text = { Text(tr("threads.actions.markAllAsRead")) }, leadingIcon = {
                    Icon(Icons.Filled.DoneAll, contentDescription = null)
                }, onClick = {
                    menuOpen = false
                    onMarkAllRead()
                }, enabled = unread > 0 && !markingRead)
                emptiableFolder?.let { folder ->
                    DropdownMenuItem(text = {
                        Text(
                            if (folder.role == "junk") tr("threads.actions.emptyJunk") else tr("threads.actions.emptyTrash"),
                            color = MaterialTheme.colorScheme.error,
                        )
                    }, leadingIcon = {
                        Icon(
                            Icons.Filled.DeleteForever,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.error,
                        )
                    }, onClick = {
                        menuOpen = false
                        onEmptyFolder(folder)
                    })
                }
                if (savedSearch) {
                    DropdownMenuItem(text = { Text(tr("kanban.actions.editSearch")) }, leadingIcon = {
                        Icon(Icons.Filled.Edit, contentDescription = null)
                    }, onClick = {
                        menuOpen = false
                        onEditSearch()
                    })
                }
                DropdownMenuItem(text = { Text(tr("kanban.actions.searchColumn")) }, leadingIcon = {
                    Icon(Icons.Filled.Search, contentDescription = null)
                }, onClick = {
                    menuOpen = false
                    onSearch()
                })
                // A saved search narrowed by the board search isn't saved again.
                if (shownSearch.isNotBlank() && !savedSearch) {
                    DropdownMenuItem(text = { Text(tr("kanban.actions.saveSearchAsColumn")) }, leadingIcon = {
                        Icon(Icons.Filled.BookmarkAdd, contentDescription = null)
                    }, onClick = {
                        menuOpen = false
                        onSaveSearch(shownSearch)
                    })
                }
                HorizontalDivider(Modifier.padding(vertical = 4.dp))
                DropdownMenuItem(text = { Text(tr("mobile.actions.refresh")) }, leadingIcon = {
                    Icon(Icons.Filled.Refresh, contentDescription = null)
                }, onClick = {
                    menuOpen = false
                    onRefresh()
                })
                if (otherBoards.isNotEmpty()) {
                    DropdownMenuItem(text = { Text(tr("threads.actions.moveTo")) }, leadingIcon = {
                        Icon(Icons.AutoMirrored.Filled.DriveFileMove, contentDescription = null)
                    }, onClick = {
                        menuOpen = false
                        boardsOpen = true
                    })
                }
                DropdownMenuItem(text = { Text(tr("kanban.actions.hideColumn")) }, leadingIcon = {
                    Icon(Icons.Filled.VisibilityOff, contentDescription = null)
                }, onClick = {
                    menuOpen = false
                    onRemove()
                })
                // Changes to the folder itself, the one destructive item last.
                if (newFolderAccount != null || renamableColumnFolder != null) {
                    HorizontalDivider(Modifier.padding(vertical = 4.dp))
                }
                newFolderAccount?.let { account ->
                    DropdownMenuItem(text = { Text(tr("folders.newFolderOrLabel")) }, leadingIcon = {
                        Icon(Icons.Filled.CreateNewFolder, contentDescription = null)
                    }, onClick = {
                        menuOpen = false
                        onNewFolder(account)
                    })
                }
                // Renaming follows the delete rule, and takes a feed account's Inbox.
                renamableColumnFolder?.let { folder ->
                    DropdownMenuItem(text = { Text(tr("folders.rename.action")) }, leadingIcon = {
                        Icon(Icons.Filled.DriveFileRenameOutline, contentDescription = null)
                    }, onClick = {
                        menuOpen = false
                        onRenameFolder(folder)
                    })
                }
                deletableColumnFolder?.let { folder ->
                    DropdownMenuItem(text = {
                        Text(tr("folders.delete.action"), color = MaterialTheme.colorScheme.error)
                    }, leadingIcon = {
                        Icon(
                            Icons.Filled.FolderDelete,
                            contentDescription = null,
                            tint = MaterialTheme.colorScheme.error,
                        )
                    }, onClick = {
                        menuOpen = false
                        onDeleteFolder(folder)
                    })
                }
            }
            ColumnBoardsMenu(
                expanded = boardsOpen,
                column = column,
                boards = otherBoards,
                onDismiss = { boardsOpen = false },
                onPick = onMoveToBoard,
            )
        }
    }
    if (savedSearch) {
        // Its own row under the header: the query is what tells saved searches of
        // one folder apart, so it gets the column's width instead of squeezing
        // the folder name.
        SavedSearchChip(column.query, onClick = onEditSearch, modifier = Modifier.padding(start = 12.dp, end = 12.dp, bottom = 8.dp))
    }
    HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
}

/** The other boards a column can move to. One that has it already can't be picked. */
@Composable
internal fun ColumnBoardsMenu(
    expanded: Boolean,
    column: KanbanColumnSpec,
    boards: List<KanbanBoardSpec>,
    onDismiss: () -> Unit,
    onPick: (String) -> Unit,
) {
    MeronDropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        boards.forEach { board ->
            DropdownMenuItem(
                text = { Text(board.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                leadingIcon = { Icon(Icons.Filled.ViewKanban, contentDescription = null) },
                onClick = {
                    onDismiss()
                    onPick(board.id)
                },
                enabled = board.columns.none { kanbanColumnKey(it) == kanbanColumnKey(column) },
            )
        }
    }
}

// A column's account avatar. A saved search marks it too, so it stands apart
// from the folder's plain column.
@Composable
private fun KanbanColumnAvatar(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
) {
    Box {
        ColumnAvatar(column, accounts, 26.dp)
        if (column.query.isNotBlank()) {
            Box(
                Modifier
                    .align(Alignment.BottomEnd)
                    .offset(x = 4.dp, y = 4.dp)
                    .size(16.dp)
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.surface)
                    .padding(2.dp)
                    .clip(CircleShape)
                    .background(MaterialTheme.colorScheme.primary),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Filled.Search, contentDescription = null, tint = MaterialTheme.colorScheme.onPrimary, modifier = Modifier.size(9.dp))
            }
        }
    }
}

// A saved search column's query under its folder name; tapping it edits it.
@Composable
private fun SavedSearchChip(
    query: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        onClick = onClick,
        modifier = modifier,
        shape = RoundedCornerShape(6.dp),
        color = MaterialTheme.colorScheme.primary.copy(alpha = 0.12f),
        contentColor = MaterialTheme.colorScheme.primary,
    ) {
        Row(
            Modifier.padding(horizontal = 6.dp, vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Icon(Icons.Filled.Search, contentDescription = tr("kanban.actions.editSearch"), modifier = Modifier.size(12.dp))
            Text(query, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
internal fun KanbanMinimizedColumn(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    unread: Int,
    onRestore: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Card(
        modifier =
            modifier
                .width(58.dp)
                .fillMaxSize()
                .clickable(onClick = onRestore)
                .border(1.dp, MaterialTheme.colorScheme.outlineVariant, KanbanColumnShape),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        shape = KanbanColumnShape,
    ) {
        Column(
            Modifier.fillMaxSize().padding(horizontal = 6.dp, vertical = 8.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            KanbanColumnAvatar(column, accounts)
            val title = columnTitle(column, accounts, foldersByAccount)
            CollapsedColumnTitle(if (column.query.isBlank()) title else "$title · ${column.query}")
            if (unread > 0) {
                KanbanUnreadBadge(unread)
            }
        }
    }
}

private fun Modifier.rotate90(): Modifier =
    this.then(
        layout { measurable, constraints ->
            val childConstraints =
                constraints.copy(
                    minWidth = constraints.minHeight,
                    maxWidth = constraints.maxHeight,
                    minHeight = constraints.minWidth,
                    maxHeight = constraints.maxWidth,
                )
            val placeable = measurable.measure(childConstraints)
            layout(placeable.height, placeable.width) {
                placeable.placeWithLayer(
                    x = (placeable.height - placeable.width) / 2,
                    y = (placeable.width - placeable.height) / 2,
                ) {
                    rotationZ = 90f
                }
            }
        },
    )

@Composable
internal fun CollapsedColumnTitle(title: String) {
    Text(
        text = title,
        modifier =
            Modifier
                .rotate90()
                .heightIn(max = 180.dp),
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        fontSize = 11.sp,
        lineHeight = 12.sp,
        fontWeight = FontWeight.SemiBold,
    )
}

@Composable
internal fun KanbanUnreadBadge(
    unread: Int,
    modifier: Modifier = Modifier,
) {
    val chat = LocalChatColors.current
    Box(
        modifier
            .heightIn(min = 18.dp)
            .widthIn(min = 18.dp)
            .clip(CircleShape)
            .background(chat.unreadBackground)
            .padding(horizontal = 5.dp, vertical = 2.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            unread.toString(),
            color = chat.unreadText,
            fontSize = 10.sp,
            lineHeight = 10.sp,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
        )
    }
}

// The column account's photo, so a column matches its account in the sidebar
// and the column picker; the unified inbox has none.
internal fun columnAvatarUrl(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
): String {
    if (column.accountId == UNIFIED_ACCOUNT_ID) return ""
    return accounts.firstOrNull { it.id == column.accountId }?.avatarUrl.orEmpty()
}

internal fun columnAvatarFallbackIcon(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
): ImageVector? {
    if (column.accountId == UNIFIED_ACCOUNT_ID) return null
    return accounts.firstOrNull { it.id == column.accountId }?.let(::accountAvatarFallbackIcon)
}

@Composable
internal fun columnAvatarLabel(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
): String {
    if (column.accountId == UNIFIED_ACCOUNT_ID) return unifiedColumnLabel(column.folderId)
    val account = accounts.firstOrNull { it.id == column.accountId }
    return account?.displayName?.ifBlank { account.email } ?: column.accountId
}

/**
 * Whether [folders] is an account's listed folders rather than the bootstrap
 * INBOX alone (as [ensureAccountFolders] tells them apart): only a listing can
 * say a column's folder is gone.
 */
private fun folderListLoaded(folders: List<FolderSummary>): Boolean = folders.size > 1

@Composable
internal fun KanbanColumnDialog(
    accounts: List<AccountSummary>,
    board: KanbanBoardSpec?,
    foldersByAccount: Map<String, List<FolderSummary>>,
    chats: ChatsState,
    onApply: (List<KanbanColumnSpec>) -> Unit,
    onCreateFolder: (AccountSummary) -> Unit,
    onDismiss: () -> Unit,
) {
    // Local multi-select state: tapping a row toggles it; nothing is applied to
    // the board until "Done". Keyed by kanbanColumnKey so order is preserved
    // for re-application.
    val selected =
        remember(board) {
            mutableStateMapOf<String, KanbanColumnSpec>().apply {
                board?.columns.orEmpty().forEach { put(kanbanColumnKey(it), it) }
            }
        }
    val collapsedAccounts = remember(accounts) { mutableStateMapOf<String, Boolean>() }

    fun toggle(column: KanbanColumnSpec) {
        val key = kanbanColumnKey(column)
        if (selected.remove(key) == null) selected[key] = column
    }
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("kanban.actions.addColumn")) },
        text = {
            val listState = rememberLazyListState()
            val feedTitle = tr("feeds.allFeeds")
            LazyColumn(
                Modifier.heightIn(max = 460.dp).appScrollbar(listState),
                state = listState,
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                item {
                    Text(
                        tr("kanban.addColumnsHint"),
                        fontSize = 12.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(bottom = 4.dp),
                    )
                }
                item {
                    val unified = KanbanColumnSpec(UNIFIED_ACCOUNT_ID, INBOX_FOLDER)
                    SidebarLikeDialogRow(
                        selected = selected.contains(kanbanColumnKey(unified)),
                        title = tr("kanban.columns.unifiedInbox"),
                        subtitle = null,
                        onClick = { toggle(unified) },
                        leadingIcon = Icons.Filled.Inbox,
                    )
                }
                accounts.forEach { account ->
                    val folders = foldersByAccount[account.id].orEmpty()
                    val known = folders.associateBy { it.name.lowercase() }
                    // Surface folders that are already board columns so they show as
                    // selected. Before the folder list is fetched, keep them all so
                    // existing columns can still be removed; once it is fetched, drop
                    // the ones the server no longer has (deleted or renamed folders).
                    val boardFolders =
                        board
                            ?.columns
                            .orEmpty()
                            .filter { it.accountId == account.id }
                            .map { it.folderId }
                            .filter { !folderListLoaded(folders) || it.lowercase() in known }
                    // Board folders first so existing columns keep their stored folderId
                    // (folder name casing may differ from the fetched list, and the
                    // selection key is case-sensitive).
                    val visibleFolders =
                        buildList {
                            val seen = mutableSetOf<String>()
                            (boardFolders + folders.map { it.name }).forEach { name ->
                                if (seen.add(name.lowercase())) {
                                    add(known[name.lowercase()] ?: FolderSummary(account.id, name, 0))
                                }
                            }
                            if (isEmpty()) add(FolderSummary(account.id, INBOX_FOLDER, 0))
                        }
                    // Nested folders are indented under their parent, the same
                    // hierarchy the desktop column picker shows.
                    val folderRows = flattenFolderTree(buildFolderTree(visibleFolders))
                    item {
                        val collapsed = collapsedAccounts[account.id] == true
                        AccountHeaderDialogRow(
                            account = account,
                            collapsed = collapsed,
                            onClick = { collapsedAccounts[account.id] = !collapsed },
                        )
                    }
                    if (collapsedAccounts[account.id] != true) {
                        item {
                            TextButton(onClick = { onCreateFolder(account) }) {
                                Icon(Icons.Filled.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text(tr("folders.create"))
                            }
                        }
                    }
                    if (collapsedAccounts[account.id] != true) {
                        itemsIndexed(
                            folderRows,
                            key = { index, row -> "${account.id}\n$index\n${row.node.folder?.name ?: row.node.name}" },
                        ) { _, row ->
                            val folder = row.node.folder
                            val column = folder?.let { KanbanColumnSpec(account.id, it.name) }
                            val feedInbox =
                                accountSummaryIsRss(account) && folder?.name.equals(INBOX_FOLDER, ignoreCase = true)
                            SidebarLikeDialogRow(
                                selected = column != null && selected.contains(kanbanColumnKey(column)),
                                // A feed account's Inbox is "All feeds".
                                title = if (feedInbox) feedTitle else row.node.name.replaceFirstChar { it.uppercase() },
                                subtitle = null,
                                onClick = { column?.let(::toggle) },
                                indent = 24.dp + (row.depth * 16).dp,
                                // Structural nodes (no folder of their own) are labels only.
                                enabled = column != null,
                                leadingIcon =
                                    when {
                                        feedInbox -> Icons.Filled.RssFeed
                                        folder != null -> folderIcon(folder)
                                        else -> folderIcon(row.node.name)
                                    },
                            )
                        }
                    }
                }
                chats.accounts.forEach { account ->
                    chatSourceRows(
                        chats = chats,
                        account = account,
                        single = emptyList(),
                        collapsed = collapsedAccounts[chatSourceAccount(account.id)] == true,
                        onCollapse = { collapsedAccounts[chatSourceAccount(account.id)] = it },
                        isSelected = { selected.contains(kanbanColumnKey(KanbanColumnSpec(chatSourceAccount(account.id), it))) },
                        onToggle = { toggle(KanbanColumnSpec(chatSourceAccount(account.id), it)) },
                    )
                }
            }
        },
        confirmButton = {
            // A column hidden above for its folder seeming gone stays on the board:
            // a cached folder list can't prove a folder gone, and its column menu
            // still removes it.
            TextButton(onClick = { onApply(selected.values.toList()) }) { Text(tr("buttons.done")) }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) }
        },
    )
}

@Composable
internal fun AccountHeaderDialogRow(
    account: AccountSummary,
    collapsed: Boolean,
    onClick: () -> Unit,
) {
    val label = account.displayName.ifBlank { account.email.ifBlank { account.id } }
    AccountHeaderDialogRow(label, collapsed, onClick) {
        AccountBadgeAvatar(
            label = label,
            avatarUrl = account.avatarUrl,
            size = 22.dp,
            fallbackIcon = accountAvatarFallbackIcon(account),
        )
    }
}

@Composable
internal fun AccountHeaderDialogRow(
    label: String,
    collapsed: Boolean,
    onClick: () -> Unit,
    avatar: @Composable () -> Unit,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 4.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            if (collapsed) Icons.Filled.KeyboardArrowRight else Icons.Filled.KeyboardArrowDown,
            contentDescription = null,
            modifier = Modifier.size(18.dp),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.width(6.dp))
        avatar()
        Spacer(Modifier.width(9.dp))
        Text(
            label,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
internal fun SidebarLikeDialogRow(
    selected: Boolean,
    title: String,
    subtitle: String?,
    onClick: () -> Unit,
    leadingIcon: ImageVector? = null,
    indent: Dp = 0.dp,
    enabled: Boolean = true,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(8.dp))
            .background(if (selected) MaterialTheme.colorScheme.primary.copy(alpha = 0.12f) else Color.Transparent)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(start = 10.dp + indent, end = 10.dp, top = 9.dp, bottom = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (leadingIcon != null) {
            Icon(
                leadingIcon,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.width(10.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(
                title,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                color =
                    if (enabled) {
                        MaterialTheme.colorScheme.onSurface
                    } else {
                        MaterialTheme.colorScheme.onSurfaceVariant
                    },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (subtitle != null) {
                Text(
                    subtitle,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    fontSize = 11.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (selected) {
            Spacer(Modifier.width(10.dp))
            Icon(
                Icons.Filled.Check,
                contentDescription = null,
                modifier = Modifier.size(18.dp),
                tint = MaterialTheme.colorScheme.primary,
            )
        }
    }
}
