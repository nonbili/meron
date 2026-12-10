package jp.nonbili.meron.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.DriveFileRenameOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.FolderDelete
import androidx.compose.material.icons.filled.MarkEmailRead
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.SelectAll
import androidx.compose.material.icons.filled.Sell
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.outlined.Drafts
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.NotificationsNone
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DrawerState
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.threadIdIsRss
import jp.nonbili.meron.shared.untrustedCertificateProtocol
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Thread-list scroll positions kept across mailbox switches. Comfortably covers
// the unified inbox plus a few accounts' folders; beyond that the oldest are
// dropped rather than held for the lifetime of the process.
private const val MAX_REMEMBERED_MAIL_LIST_STATES = 12

@Composable
private fun MeronMobileState.SelectedThreadSpamMenuItem(thread: ThreadSummary) {
    if (spamFolderForThread(thread) != null) {
        MarkAsSpamMenuItem {
            mailSelectionMenuOpen = false
            markThreadAsSpam(thread) { selectedMailThreadIds = emptySet() }
        }
    }
}

// Contacts can be restored as the root. Its history return target is Contacts,
// not the destination to leave the directory for when no earlier route exists.
internal fun rootBackDestination(
    screen: Screen,
    threadReturnScreen: Screen,
): Screen = if (screen == Screen.Contacts) Screen.Mail else threadReturnScreen

internal fun rememberedMailListKeysToEvict(
    existingKeys: List<MailboxCacheKey>,
    requestedKey: MailboxCacheKey,
    maxSize: Int,
): List<MailboxCacheKey> {
    if (requestedKey in existingKeys || existingKeys.size < maxSize) return emptyList()
    return existingKeys.take(existingKeys.size - maxSize + 1)
}

@Composable
internal fun MailSelectionTitle(
    selectedCount: Int,
    height: Dp,
) {
    Box(
        modifier = Modifier.fillMaxWidth().height(height),
        contentAlignment = Alignment.CenterStart,
    ) {
        Text(
            tr("mobile.mail.selectedCount", mapOf("count" to selectedCount)),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalComposeUiApi::class)
@Composable
internal fun KanbanRouteContent(
    state: MeronMobileState,
    drawerState: DrawerState,
    drawerFolders: List<FolderSummary>,
    mailSelectionActive: Boolean,
    selectedMailThreads: List<ThreadSummary>,
    activeKanbanBoard: KanbanBoardSpec?,
) {
    with(state) {
        var searchOptionsOpen by remember { mutableStateOf(false) }
        // Search folds to an icon in the app bar, as on desktop, and opens across
        // it when wanted. A running search or scope keeps it open.
        val kanbanSearchActive = kanbanSearch.isNotBlank() || kanbanSearchScope.ifBlank { "all" } != "all"
        // Latched open by any search, restored ones included, so emptying the box
        // by hand can't fold it over results only closing it clears.
        var kanbanSearchOpen by remember { mutableStateOf(kanbanSearchActive) }
        LaunchedEffect(kanbanSearchActive) { if (kanbanSearchActive) kanbanSearchOpen = true }
        val showKanbanSearch = kanbanSearchOpen || kanbanSearchActive
        val kanbanSearchFocus = remember { FocusRequester() }
        var kanbanSearchFocusRequests by remember { mutableStateOf(0) }
        LaunchedEffect(kanbanSearchFocusRequests) {
            if (kanbanSearchFocusRequests > 0) runCatching { kanbanSearchFocus.requestFocus() }
        }
        val openKanbanSearch: () -> Unit = {
            kanbanSearchOpen = true
            kanbanSearchFocusRequests++
        }
        val closeKanbanSearch = {
            kanbanSearchOpen = false
            persistKanbanSearch("")
            persistKanbanSearchScope("all")
            // A search emptied by hand but never resubmitted still has its results
            // on screen, or on their way, so compare what each column was read
            // with, not the box; a load still out is replaced, so its results
            // can't land after the search has closed.
            val showingOtherView =
                activeKanbanBoard?.columns.orEmpty().any { column ->
                    kanbanColumns[kanbanColumnKey(column)]?.let { it.loading || it.cursorView != currentKanbanColumnView(column) } == true
                }
            if (showingOtherView) loadKanbanBoard(refresh = true)
        }
        BackHandler(enabled = showKanbanSearch && !mailSelectionActive && drawerState.isClosed, onBack = closeKanbanSearch)
        if (searchOptionsOpen) {
            SearchOptionsSheet(
                state = state,
                query = kanbanSearch,
                onDismiss = { searchOptionsOpen = false },
                onSearch = { query ->
                    persistKanbanSearch(query)
                    loadKanbanBoard(refresh = true)
                },
                // The sheet narrows these to the column picked under "Search in", or
                // offers them all for a board-wide search. A saved search narrowed by
                // it isn't saved again (see saveKanbanSearchColumn).
                saveColumns = activeKanbanBoard?.columns.orEmpty().filter { it.query.isBlank() },
                columnLabel = { column ->
                    val account = coreAccounts.firstOrNull { it.id == column.accountId }
                    searchScopeTitle(column, coreAccounts, foldersByAccount) to account?.let { it.displayName.ifBlank { it.email } }.orEmpty()
                },
                onSave = { query, column -> saveKanbanSearchColumn(column, query, clearsScopedSearch = false) },
                scopeColumns = activeKanbanBoard?.columns.orEmpty(),
                scope = kanbanSearchScope,
                onScopeChange = ::persistKanbanSearchScope,
                folderScope = kanbanSearchFolderScope,
                onFolderScopeChange = ::persistKanbanSearchFolderScope,
            )
        }
        // A saved search column's query, edited in the same form.
        var editingSearchColumn by remember { mutableStateOf<KanbanColumnSpec?>(null) }
        editingSearchColumn?.let { column ->
            SearchOptionsSheet(
                state = state,
                query = column.query,
                onDismiss = { editingSearchColumn = null },
                onSearch = { query -> editKanbanSearchColumn(column, query) },
                contactsAccountId = column.accountId.takeUnless { it == UNIFIED_ACCOUNT_ID }.orEmpty(),
                submitLabel = tr("buttons.save"),
            )
        }
        ModalNavigationDrawer(
            drawerState = drawerState,
            drawerContent = {
                MailDrawer(
                    accounts = coreAccounts.filterNot { it.id in hiddenNavigationAccountIds },
                    selectedAccountId = selectedCoreAccountId,
                    folders = drawerFolders,
                    currentScreen = screen,
                    showUnreadBadges = showUnreadBadges,
                    showUnifiedInboxNav = showUnifiedInboxNav,
                    kanbanBoards = kanbanBoards,
                    activeKanbanBoardId = activeKanbanBoardId,
                    tasksEnabled = tasksEnabled,
                    calendarEnabled = calendarEnabled,
                    onSelectUnified = {
                        if (screen != Screen.Mail || selectedCoreAccountId != UNIFIED_ACCOUNT_ID) {
                            openCoreMailbox(UNIFIED_ACCOUNT_ID)
                        }
                        screen = Screen.Mail
                        scope.launch { drawerState.close() }
                    },
                    onSelectAccount = { account ->
                        if (screen != Screen.Mail || selectedCoreAccountId != account.id) {
                            openCoreMailbox(account.id)
                        }
                        screen = Screen.Mail
                        scope.launch { drawerState.close() }
                    },
                    onSelectKanbanBoard = { board ->
                        if (activeKanbanBoardId != board.id) {
                            activeKanbanBoardId = board.id
                            saveActiveKanbanBoardId(kanbanPrefs, board.id)
                            loadKanbanBoard(refresh = false)
                        }
                        scope.launch { drawerState.close() }
                    },
                    onSelectTasks = {
                        scope.launch {
                            openTasks()
                            drawerState.close()
                        }
                    },
                    onSelectCalendar = {
                        scope.launch {
                            openCalendar()
                            drawerState.close()
                        }
                    },
                    onAddAccount = {
                        resetPasswordAccountForm()
                        addSection = 0
                        previousTopScreen = Screen.Kanban
                        screen = Screen.AddAccount
                        scope.launch { drawerState.close() }
                    },
                    onOpenSettings = {
                        previousTopScreen = screen
                        screen = Screen.Settings
                        scope.launch { drawerState.close() }
                    },
                    onOpenContacts = {
                        previousTopScreen = screen
                        screen = Screen.Contacts
                        scope.launch { drawerState.close() }
                    },
                    onShowAbout = {
                        showAboutDialog = true
                        scope.launch { drawerState.close() }
                    },
                    googleReauthAccountId = googleReauthAccountId,
                    onReconnectGoogle = {
                        connectGoogleDeviceAccount()
                        scope.launch { drawerState.close() }
                    },
                )
            },
        ) {
            Scaffold(
                topBar = {
                    TopAppBar(
                        colors = canvasAppBarColors(),
                        title = {
                            if (mailSelectionActive) {
                                MailSelectionTitle(selectedMailThreads.size, height = 52.dp)
                            } else if (!showKanbanSearch) {
                                Text(
                                    activeKanbanBoard?.name.orEmpty(),
                                    fontSize = 18.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            } else {
                                KanbanHeaderSearchField(
                                    search = kanbanSearch,
                                    searchScope = kanbanSearchScope,
                                    columns = activeKanbanBoard?.columns.orEmpty(),
                                    accounts = coreAccounts.filterNot { it.id in hiddenNavigationAccountIds },
                                    foldersByAccount = foldersByAccount,
                                    onSearchChange = ::persistKanbanSearch,
                                    onSearchScopeChange = ::persistKanbanSearchScope,
                                    onSearchSubmit = { loadKanbanBoard(refresh = true) },
                                    onOpenOptions = { searchOptionsOpen = true },
                                    focusRequester = kanbanSearchFocus,
                                )
                            }
                        },
                        navigationIcon = {
                            if (mailSelectionActive) {
                                IconButton(onClick = {
                                    selectedMailThreadIds = emptySet()
                                    mailSelectionMenuOpen = false
                                }) {
                                    Icon(Icons.Filled.Close, contentDescription = tr("mobile.actions.clearSelection"))
                                }
                            } else if (showKanbanSearch) {
                                IconButton(onClick = closeKanbanSearch) {
                                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                                }
                            } else {
                                IconButton(onClick = { scope.launch { drawerState.open() } }) {
                                    Icon(Icons.Filled.Menu, contentDescription = tr("mobile.actions.openNavigation"))
                                }
                            }
                        },
                        actions = {
                            if (mailSelectionActive) {
                                IconButton(onClick = {
                                    selectedMailThreads.forEach(::archiveOrRemove)
                                    selectedMailThreadIds = emptySet()
                                }) {
                                    Icon(Icons.Filled.Archive, contentDescription = tr("threads.actions.archiveThread"))
                                }
                                val deleteActionKey = threadsDeleteActionKey(selectedMailThreads)
                                IconButton(
                                    enabled = deleteActionKey != null,
                                    onClick = {
                                        selectedMailThreads.forEach(::deleteThread)
                                        selectedMailThreadIds = emptySet()
                                    },
                                ) {
                                    Icon(Icons.Filled.Delete, contentDescription = tr(deleteActionKey ?: "buttons.delete"))
                                }
                                Box {
                                    IconButton(onClick = { mailSelectionMenuOpen = true }) {
                                        Icon(Icons.Filled.MoreVert, contentDescription = tr("chat.moreActions"))
                                    }
                                    MeronDropdownMenu(
                                        expanded = mailSelectionMenuOpen,
                                        onDismissRequest = { mailSelectionMenuOpen = false },
                                    ) {
                                        // Only the selection's own column, as on desktop.
                                        val selectableThreadIds =
                                            kanbanColumns[kanbanSelectionColumnKey]
                                                ?.threads
                                                .orEmpty()
                                                .map { it.id }
                                                .toSet()
                                        if (!selectedMailThreadIds.containsAll(selectableThreadIds)) {
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.selectAll")) },
                                                leadingIcon = { Icon(Icons.Filled.SelectAll, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    selectedMailThreadIds = selectableThreadIds
                                                },
                                            )
                                            HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                        }
                                        val markRead = selectedMailThreads.any { it.unread }
                                        DropdownMenuItem(
                                            text = { Text(if (markRead) tr("threads.actions.markAsRead") else tr("threads.actions.markAsUnread")) },
                                            leadingIcon = { Icon(Icons.Filled.MarkEmailUnread, contentDescription = null) },
                                            onClick = {
                                                mailSelectionMenuOpen = false
                                                selectedMailThreads
                                                    .filter { it.unread == markRead }
                                                    .forEach(::toggleRead)
                                                selectedMailThreadIds = emptySet()
                                            },
                                        )
                                        val star = selectedMailThreads.any { !it.starred }
                                        DropdownMenuItem(
                                            text = { Text(if (star) tr("chat.star") else tr("chat.unstar")) },
                                            leadingIcon = {
                                                Icon(
                                                    if (star) Icons.Filled.StarBorder else Icons.Filled.Star,
                                                    contentDescription = null,
                                                )
                                            },
                                            onClick = {
                                                mailSelectionMenuOpen = false
                                                selectedMailThreads
                                                    .filter { it.starred != star }
                                                    .forEach(::toggleStar)
                                                selectedMailThreadIds = emptySet()
                                            },
                                        )
                                        val singleSelectedMailThread =
                                            selectedMailThreads
                                                .singleOrNull()
                                                ?.takeUnless { threadIdIsRss(it.id) }
                                        if (singleSelectedMailThread != null) {
                                            HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                            SelectedThreadSpamMenuItem(singleSelectedMailThread)
                                            DropdownMenuItem(
                                                text = { Text(tr("tags.title")) },
                                                leadingIcon = { Icon(Icons.Filled.Sell, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    selectedTagThread = singleSelectedMailThread
                                                },
                                            )
                                        }
                                        // Feeds move only between feed accounts, so a
                                        // selection with any feed in it offers neither.
                                        val transferableMailThreads =
                                            selectedMailThreads.takeIf { threads ->
                                                threads.isNotEmpty() && threads.none { threadIdIsRss(it.id) }
                                            }
                                        if (transferableMailThreads != null) {
                                            if (singleSelectedMailThread == null) HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.moveTo")) },
                                                leadingIcon = { Icon(Icons.Outlined.FolderOpen, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    ensureThreadActionFolders(
                                                        thread = transferableMailThreads.first(),
                                                        includeAllMailAccounts = true,
                                                    ) {
                                                        selectedMailMoveThreads = transferableMailThreads
                                                    }
                                                },
                                            )
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.copyTo")) },
                                                leadingIcon = { Icon(Icons.Filled.ContentCopy, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    ensureThreadActionFolders(
                                                        thread = transferableMailThreads.first(),
                                                        includeAllMailAccounts = true,
                                                    ) {
                                                        selectedMailCopyThreads = transferableMailThreads
                                                    }
                                                },
                                            )
                                        }
                                    }
                                }
                            } else if (!showKanbanSearch) {
                                // An open search takes the whole bar, the board's menu included.
                                IconButton(onClick = openKanbanSearch) {
                                    Icon(Icons.Filled.Search, contentDescription = tr("kanban.searchBoardAction"))
                                }
                                Box {
                                    IconButton(onClick = { kanbanMenuOpen = true }) {
                                        Icon(Icons.Filled.MoreVert, contentDescription = tr("kanban.actions.boardOptions"))
                                    }
                                    MeronDropdownMenu(
                                        expanded = kanbanMenuOpen,
                                        onDismissRequest = { kanbanMenuOpen = false },
                                        modifier = Modifier.width(260.dp),
                                    ) {
                                        FilterModeSegmentedControl(
                                            filter = kanbanFilter,
                                            onFilterChange = { mode ->
                                                persistKanbanFilter(mode)
                                                loadKanbanBoard(refresh = true)
                                            },
                                            modifier =
                                                Modifier
                                                    .fillMaxWidth()
                                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                        )
                                        AttachmentsOnlyMenuItem(
                                            checked = kanbanAttachmentsOnly,
                                            onCheckedChange = { on ->
                                                persistKanbanAttachmentsOnly(on)
                                                loadKanbanBoard(refresh = true)
                                            },
                                        )
                                        HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                        DropdownMenuItem(
                                            text = { Text(tr("kanban.actions.markAllColumnsRead")) },
                                            leadingIcon = { Icon(Icons.Filled.MarkEmailRead, contentDescription = null) },
                                            enabled = !kanbanMarkingRead && activeKanbanBoard?.columns?.isNotEmpty() == true,
                                            onClick = {
                                                kanbanMenuOpen = false
                                                markKanbanBoardAllRead()
                                            },
                                        )
                                        DropdownMenuItem(
                                            text = { Text(tr("mobile.actions.refreshBoard")) },
                                            leadingIcon = { Icon(Icons.Filled.Refresh, contentDescription = null) },
                                            onClick = {
                                                kanbanMenuOpen = false
                                                loadKanbanBoard(refresh = true)
                                            },
                                        )
                                        HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                        DropdownMenuItem(
                                            text = { Text(tr("kanban.actions.addColumn")) },
                                            leadingIcon = { Icon(Icons.Filled.Add, contentDescription = null) },
                                            onClick = {
                                                kanbanMenuOpen = false
                                                openKanbanColumnDialog()
                                            },
                                        )
                                        DropdownMenuItem(
                                            text = { Text(tr("kanban.actions.boardOptions")) },
                                            leadingIcon = { Icon(Icons.Filled.Settings, contentDescription = null) },
                                            enabled = activeKanbanBoard != null,
                                            onClick = {
                                                kanbanMenuOpen = false
                                                activeKanbanBoard?.let { board ->
                                                    kanbanSettingsTargetId = board.id
                                                    previousTopScreen = Screen.Kanban
                                                    screen = Screen.Settings
                                                }
                                            },
                                        )
                                    }
                                }
                            }
                        },
                    )
                },
                floatingActionButton = {
                    if (coreAccounts.any { !accountSummaryIsRss(it) }) {
                        ExtendedFloatingActionButton(
                            onClick = ::openCompose,
                            icon = { Icon(Icons.Filled.Edit, contentDescription = tr("mobile.tabs.compose")) },
                            text = { Text(tr("mobile.tabs.compose")) },
                        )
                    }
                },
                snackbarHost = { SnackbarHost(snackbarHost) },
            ) { innerPadding ->
                KanbanScreen(
                    // The board and its columns run on under the navigation bar.
                    modifier = Modifier.fillMaxSize().padding(innerPadding.withoutBottom()),
                    accounts = coreAccounts.filterNot { it.id in hiddenNavigationAccountIds },
                    accountsLoading = !initialAccountsLoaded || accountsLoading,
                    board = activeKanbanBoard,
                    columns = kanbanColumns,
                    foldersByAccount = foldersByAccount,
                    filter = kanbanFilter,
                    attachmentsOnly = kanbanAttachmentsOnly,
                    search = kanbanSearch,
                    searchScope = kanbanSearchScope,
                    onOpen = { thread, column ->
                        readCoreThread(thread, sourceFolder = column.folderId, browseSource = ThreadBrowseSource.KanbanColumn(column))
                    },
                    selectedThreadIds = selectedMailThreadIds,
                    selectionActive = mailSelectionActive,
                    selectionColumnKey = kanbanSelectionColumnKey,
                    onToggleSelected = { thread, column ->
                        val key = kanbanColumnKey(column)
                        selectedMailThreadIds =
                            when {
                                // A card of another column starts a new selection there.
                                key != kanbanSelectionColumnKey -> setOf(thread.id)

                                thread.id in selectedMailThreadIds -> selectedMailThreadIds - thread.id

                                else -> selectedMailThreadIds + thread.id
                            }
                        kanbanSelectionColumnKey = key
                        if (selectedMailThreadIds.isEmpty()) {
                            mailSelectionMenuOpen = false
                        }
                    },
                    onLongPress = { thread, column ->
                        val key = kanbanColumnKey(column)
                        selectedMailThreadIds =
                            if (key != kanbanSelectionColumnKey) {
                                setOf(thread.id)
                            } else {
                                selectedMailThreadIds + thread.id
                            }
                        kanbanSelectionColumnKey = key
                    },
                    // The long press that picked the card up selected it, and the drop
                    // carries the whole selection. The cards it took care of leave the
                    // selection; cards turned away, or a rejected drop, stay selected
                    // (cards a failed batch brings back return unselected, as a bulk move's do).
                    onDropThreads = { threads, source, target ->
                        val sourceKey = kanbanColumnKey(source)
                        moveThreadsToColumn(threads, source, target) { done ->
                            // A selection begun elsewhere since is a new one.
                            if (kanbanSelectionColumnKey == sourceKey) {
                                selectedMailThreadIds = selectedMailThreadIds - done
                                if (selectedMailThreadIds.isEmpty()) mailSelectionMenuOpen = false
                            }
                        }
                    },
                    onToggleStar = ::toggleStar,
                    onRefreshColumn = { loadKanbanColumn(it, refresh = true) },
                    onLoadMoreColumn = ::loadMoreKanbanColumn,
                    onMarkColumnAllRead = ::markKanbanColumnAllRead,
                    markingRead = kanbanMarkingRead,
                    onEmptyColumnFolder = { column, folder ->
                        pendingEmptyFolder =
                            EmptyFolderTarget(
                                accountId = folder.accountId,
                                folderId = folder.name,
                                folderName = folder.displayName,
                                role = folder.role,
                                column = column,
                            )
                    },
                    onDeleteColumnFolder = { column, folder ->
                        pendingDeleteFolder =
                            DeleteFolderTarget(
                                accountId = folder.accountId,
                                folderId = folder.name,
                                folderName = folder.displayName,
                                nested =
                                    nestedFolders(
                                        foldersByAccount[folder.accountId].orEmpty(),
                                        folder.accountId,
                                        folder.name,
                                    ).size,
                                column = column,
                            )
                    },
                    onRenameColumnFolder = ::promptRenameFolder,
                    onNewColumnFolder = { column, account ->
                        promptNewFolder(account, NewFolderPlacement.SwitchColumn(activeKanbanBoardId, column))
                    },
                    onRemoveColumn = ::removeKanbanColumn,
                    onMoveColumn = ::moveKanbanColumn,
                    onSearchColumn = { column ->
                        openKanbanSearch()
                        persistKanbanSearchScope(kanbanColumnKey(column))
                        if (kanbanSearch.isNotBlank()) loadKanbanBoard(refresh = true)
                    },
                    onSaveSearchColumn = ::saveKanbanSearchColumn,
                    onEditSearchColumn = { column -> editingSearchColumn = column },
                    onRequestColumnFolders = { column -> ensureAccountFolders(column.accountId) },
                    onSwitchColumnFolder = ::switchKanbanColumnFolder,
                    onAddColumn = { openKanbanColumnDialog() },
                    showSenderImages = showSenderImages,
                    kanbanColumnWidth = kanbanColumnWidth.dp,
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalComposeUiApi::class)
@Composable
internal fun MailRouteContent(
    state: MeronMobileState,
    drawerState: DrawerState,
    drawerFolders: List<FolderSummary>,
    selectedAccount: AccountSummary?,
    selectedAccountIsRss: Boolean,
    mailSelectionActive: Boolean,
    selectedMailThreads: List<ThreadSummary>,
    importOpml: (PickedFile?) -> Unit,
    mailListStates: MutableMap<MailboxCacheKey, MailListPosition>,
) {
    with(state) {
        var searchOptionsOpen by remember { mutableStateOf(false) }
        // Search folds to an icon beside the folder title and opens across the
        // app bar when wanted. A running search keeps it open.
        // Latched open by any search, as on the board.
        var mailSearchOpen by remember { mutableStateOf(mailSearch.isNotBlank()) }
        LaunchedEffect(mailSearch.isNotBlank()) { if (mailSearch.isNotBlank()) mailSearchOpen = true }
        val showMailSearch = mailSearchOpen || mailSearch.isNotBlank()
        val mailSearchFocus = remember { FocusRequester() }
        var mailSearchFocusRequests by remember { mutableStateOf(0) }
        LaunchedEffect(mailSearchFocusRequests) {
            if (mailSearchFocusRequests > 0) runCatching { mailSearchFocus.requestFocus() }
        }
        val closeMailSearch = {
            mailSearchOpen = false
            // A search emptied by hand but never resubmitted still has its results
            // on screen, or on their way, so check what the list was read with
            // and what is being read, not just the box.
            if (
                mailSearch.isNotBlank() ||
                visibleMailboxKey?.query?.isNotBlank() == true ||
                activeMailboxLoadKey?.query?.isNotBlank() == true
            ) {
                mailSearch = ""
                syncCoreThreads(syncFirst = false)
            }
        }
        BackHandler(enabled = showMailSearch && !mailSelectionActive && drawerState.isClosed, onBack = closeMailSearch)
        if (searchOptionsOpen) {
            val starredView = selectedCoreAccountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(selectedCoreFolder)
            SearchOptionsSheet(
                state = state,
                query = mailSearch,
                onDismiss = { searchOptionsOpen = false },
                onSearch = { query ->
                    mailSearch = query
                    syncCoreThreads(syncFirst = false)
                },
                contactsAccountId = selectedCoreAccountId.takeUnless { it == UNIFIED_ACCOUNT_ID }.orEmpty(),
                folderScope = if (starredView || selectedAccountIsRss) null else mailSearchScope,
                onFolderScopeChange = ::persistMailSearchScope,
            )
        }
        val mailListKey =
            visibleMailboxKey
                ?: mailboxCacheKey(selectedCoreAccountId, selectedCoreFolder, mailSearch, mailFilter, mailAttachmentsOnly, mailSearchScope)
        val mailListPosition =
            remember(mailListKey) {
                // Keyed by search text and filter as well as the mailbox, so every
                // query the user submits leaves a state behind. Evict the
                // oldest-inserted ones past the cap — the mailboxes worth
                // returning to are the handful most recently opened.
                rememberedMailListKeysToEvict(
                    existingKeys = mailListStates.keys.toList(),
                    requestedKey = mailListKey,
                    maxSize = MAX_REMEMBERED_MAIL_LIST_STATES,
                ).forEach(mailListStates::remove)
                mailListStates.getOrPut(mailListKey) { MailListPosition() }
            }
        // Use the retained position so mailbox switches and returning from a
        // conversation restore the tint without waiting for another swipe.
        val listScrolled by remember(mailListPosition) { derivedStateOf { mailListPosition.listState.canScrollBackward } }
        val appBarColors = TopAppBarDefaults.topAppBarColors()
        val appBarColor by animateColorAsState(
            // At rest the bar is the canvas the list's cards sit on.
            targetValue = if (listScrolled) appBarColors.scrolledContainerColor else MaterialTheme.colorScheme.background,
        )
        ModalNavigationDrawer(
            drawerState = drawerState,
            drawerContent = {
                MailDrawer(
                    accounts = coreAccounts.filterNot { it.id in hiddenNavigationAccountIds },
                    selectedAccountId = selectedCoreAccountId,
                    folders = drawerFolders,
                    currentScreen = screen,
                    showUnreadBadges = showUnreadBadges,
                    showUnifiedInboxNav = showUnifiedInboxNav,
                    kanbanBoards = kanbanBoards,
                    activeKanbanBoardId = activeKanbanBoardId,
                    tasksEnabled = tasksEnabled,
                    calendarEnabled = calendarEnabled,
                    onSelectUnified = {
                        if (screen != Screen.Mail || selectedCoreAccountId != UNIFIED_ACCOUNT_ID) {
                            openCoreMailbox(UNIFIED_ACCOUNT_ID)
                        }
                        screen = Screen.Mail
                        scope.launch { drawerState.close() }
                    },
                    onSelectAccount = { account ->
                        if (screen != Screen.Mail || selectedCoreAccountId != account.id) {
                            openCoreMailbox(account.id)
                        }
                        screen = Screen.Mail
                        scope.launch { drawerState.close() }
                    },
                    onSelectKanbanBoard = { board ->
                        activeKanbanBoardId = board.id
                        saveActiveKanbanBoardId(kanbanPrefs, board.id)
                        screen = Screen.Kanban
                        previousTopScreen = Screen.Kanban
                        loadKanbanBoard(refresh = false)
                        scope.launch { drawerState.close() }
                    },
                    onSelectTasks = {
                        scope.launch {
                            openTasks()
                            drawerState.close()
                        }
                    },
                    onSelectCalendar = {
                        scope.launch {
                            openCalendar()
                            drawerState.close()
                        }
                    },
                    onAddAccount = {
                        resetPasswordAccountForm()
                        addSection = 0
                        previousTopScreen = screen
                        screen = Screen.AddAccount
                        scope.launch { drawerState.close() }
                    },
                    onOpenSettings = {
                        previousTopScreen = screen
                        screen = Screen.Settings
                        scope.launch { drawerState.close() }
                    },
                    onOpenContacts = {
                        previousTopScreen = screen
                        screen = Screen.Contacts
                        scope.launch { drawerState.close() }
                    },
                    onShowAbout = {
                        showAboutDialog = true
                        scope.launch { drawerState.close() }
                    },
                    googleReauthAccountId = googleReauthAccountId,
                    onReconnectGoogle = {
                        connectGoogleDeviceAccount()
                        scope.launch { drawerState.close() }
                    },
                )
            },
        ) {
            Scaffold(
                topBar = {
                    TopAppBar(
                        colors = appBarColors.copy(containerColor = appBarColor),
                        title = {
                            if (mailSelectionActive) {
                                MailSelectionTitle(selectedMailThreads.size, height = 44.dp)
                            } else if (showMailSearch) {
                                HeaderSearchField(
                                    search = mailSearch,
                                    placeholder = if (selectedAccountIsRss) tr("threads.searchFeeds") else tr("mobile.mail.searchMail"),
                                    onSearchChange = { mailSearch = it },
                                    onSearchSubmit = { syncCoreThreads(syncFirst = false) },
                                    // Feed search is plain text; the operators are mail's.
                                    onOpenOptions = if (selectedAccountIsRss) null else ({ searchOptionsOpen = true }),
                                    focusRequester = mailSearchFocus,
                                )
                            } else {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    // An RSS account's feeds are all in its Inbox, so it
                                    // has folders to choose between only once feeds are
                                    // filed in some. The unified view picks by role
                                    // instead of by mailbox name — each entry means
                                    // "every account's own Sent/Archive/…".
                                    val unifiedMailbox = selectedCoreAccountId == UNIFIED_ACCOUNT_ID
                                    val feedFolders =
                                        selectedAccountIsRss &&
                                            (
                                                foldersByAccount[selectedCoreAccountId].orEmpty().size > 1 ||
                                                    !selectedCoreFolder.equals(INBOX_FOLDER, ignoreCase = true)
                                            )
                                    if (!selectedAccountIsRss || feedFolders) {
                                        FolderSwitcher(
                                            label =
                                                folderTitle(
                                                    selectedCoreAccountId,
                                                    selectedCoreFolder,
                                                    coreAccounts,
                                                    foldersByAccount,
                                                ),
                                            folders =
                                                if (unifiedMailbox) {
                                                    unifiedFolders()
                                                } else {
                                                    foldersByAccount[selectedCoreAccountId].orEmpty()
                                                },
                                            currentFolderId = selectedCoreFolder,
                                            // The bar's title, at a title's weight.
                                            fontWeight = FontWeight.Normal,
                                            onRequestFolders = {
                                                if (!unifiedMailbox) ensureAccountFolders(selectedCoreAccountId)
                                            },
                                            onSelectFolder = { folder ->
                                                openCoreMailbox(selectedCoreAccountId, folder)
                                            },
                                            fontSize = 18.sp,
                                            // Names the account in a single-account view, where
                                            // the folder alone ('Inbox') doesn't say whose it is.
                                            leading =
                                                selectedAccount?.takeIf { !unifiedMailbox }?.let { account ->
                                                    {
                                                        AccountBadgeAvatar(
                                                            label = account.displayName.ifBlank { account.email.ifBlank { account.id } },
                                                            avatarUrl = account.avatarUrl,
                                                            size = 24.dp,
                                                            fallbackIcon = accountAvatarFallbackIcon(account),
                                                        )
                                                    }
                                                },
                                            onSetFolderNotify =
                                                if (unifiedMailbox || selectedAccountIsRss) {
                                                    null
                                                } else {
                                                    { folder, enabled ->
                                                        setMailFolderNotify(
                                                            accountId = folder.accountId,
                                                            folderId = folder.name,
                                                            folderName = folder.displayName,
                                                            enabled = enabled,
                                                        )
                                                    }
                                                },
                                        )
                                    }
                                    if (selectedAccountIsRss && !feedFolders) {
                                        Text(
                                            selectedAccount?.let { it.displayName.ifBlank { it.email } }.orEmpty(),
                                            fontSize = 18.sp,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                }
                            }
                        },
                        navigationIcon = {
                            if (mailSelectionActive) {
                                IconButton(onClick = {
                                    selectedMailThreadIds = emptySet()
                                    mailSelectionMenuOpen = false
                                }) {
                                    Icon(Icons.Filled.Close, contentDescription = tr("mobile.actions.clearSelection"))
                                }
                            } else if (showMailSearch) {
                                IconButton(onClick = closeMailSearch) {
                                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                                }
                            } else {
                                IconButton(onClick = { scope.launch { drawerState.open() } }) {
                                    Icon(Icons.Filled.Menu, contentDescription = tr("mobile.actions.openNavigation"))
                                }
                            }
                        },
                        actions = {
                            if (mailSelectionActive) {
                                IconButton(onClick = {
                                    selectedMailThreads.forEach(::archiveOrRemove)
                                    selectedMailThreadIds = emptySet()
                                }) {
                                    Icon(Icons.Filled.Archive, contentDescription = tr("threads.actions.archiveThread"))
                                }
                                val deleteActionKey = threadsDeleteActionKey(selectedMailThreads)
                                IconButton(
                                    enabled = deleteActionKey != null,
                                    onClick = {
                                        selectedMailThreads.forEach(::deleteThread)
                                        selectedMailThreadIds = emptySet()
                                    },
                                ) {
                                    Icon(Icons.Filled.Delete, contentDescription = tr(deleteActionKey ?: "buttons.delete"))
                                }
                                Box {
                                    IconButton(onClick = { mailSelectionMenuOpen = true }) {
                                        Icon(Icons.Filled.MoreVert, contentDescription = tr("chat.moreActions"))
                                    }
                                    MeronDropdownMenu(
                                        expanded = mailSelectionMenuOpen,
                                        onDismissRequest = { mailSelectionMenuOpen = false },
                                    ) {
                                        val selectableThreadIds = coreThreads.map { it.id }.toSet()
                                        if (!selectedMailThreadIds.containsAll(selectableThreadIds)) {
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.selectAll")) },
                                                leadingIcon = { Icon(Icons.Filled.SelectAll, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    selectedMailThreadIds = selectableThreadIds
                                                },
                                            )
                                            HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                        }
                                        val markRead = selectedMailThreads.any { it.unread }
                                        DropdownMenuItem(
                                            text = { Text(if (markRead) tr("threads.actions.markAsRead") else tr("threads.actions.markAsUnread")) },
                                            leadingIcon = { Icon(Icons.Filled.MarkEmailUnread, contentDescription = null) },
                                            onClick = {
                                                mailSelectionMenuOpen = false
                                                selectedMailThreads
                                                    .filter { it.unread == markRead }
                                                    .forEach(::toggleRead)
                                                selectedMailThreadIds = emptySet()
                                            },
                                        )
                                        val star = selectedMailThreads.any { !it.starred }
                                        DropdownMenuItem(
                                            text = { Text(if (star) tr("chat.star") else tr("chat.unstar")) },
                                            leadingIcon = {
                                                Icon(
                                                    if (star) Icons.Filled.StarBorder else Icons.Filled.Star,
                                                    contentDescription = null,
                                                )
                                            },
                                            onClick = {
                                                mailSelectionMenuOpen = false
                                                selectedMailThreads
                                                    .filter { it.starred != star }
                                                    .forEach(::toggleStar)
                                                selectedMailThreadIds = emptySet()
                                            },
                                        )
                                        val singleSelectedMailThread =
                                            selectedMailThreads
                                                .singleOrNull()
                                                ?.takeUnless { threadIdIsRss(it.id) }
                                        if (singleSelectedMailThread != null) {
                                            HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                            SelectedThreadSpamMenuItem(singleSelectedMailThread)
                                            DropdownMenuItem(
                                                text = { Text(tr("tags.title")) },
                                                leadingIcon = { Icon(Icons.Filled.Sell, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    selectedTagThread = singleSelectedMailThread
                                                },
                                            )
                                        }
                                        // Feeds move only between feed accounts, so a
                                        // selection with any feed in it offers neither.
                                        val transferableMailThreads =
                                            selectedMailThreads.takeIf { threads ->
                                                threads.isNotEmpty() && threads.none { threadIdIsRss(it.id) }
                                            }
                                        if (transferableMailThreads != null) {
                                            if (singleSelectedMailThread == null) HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.moveTo")) },
                                                leadingIcon = { Icon(Icons.Outlined.FolderOpen, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    ensureThreadActionFolders(
                                                        thread = transferableMailThreads.first(),
                                                        includeAllMailAccounts = true,
                                                    ) {
                                                        selectedMailMoveThreads = transferableMailThreads
                                                    }
                                                },
                                            )
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.copyTo")) },
                                                leadingIcon = { Icon(Icons.Filled.ContentCopy, contentDescription = null) },
                                                onClick = {
                                                    mailSelectionMenuOpen = false
                                                    ensureThreadActionFolders(
                                                        thread = transferableMailThreads.first(),
                                                        includeAllMailAccounts = true,
                                                    ) {
                                                        selectedMailCopyThreads = transferableMailThreads
                                                    }
                                                },
                                            )
                                        }
                                    }
                                }
                            } else if (!showMailSearch) {
                                // An open search takes the whole bar, the folder's menu included.
                                val loadedUnread = coreThreads.any { it.unread }
                                val folderUnreadTotal =
                                    if (selectedCoreAccountId == UNIFIED_ACCOUNT_ID) {
                                        val includedAccountIds =
                                            coreAccounts.filter { it.includedInUnified }.map { it.id }.toSet()
                                        coreFolders
                                            .filter { it.accountId in includedAccountIds }
                                            .groupBy { it.accountId }
                                            .values
                                            .sumOf { accountFolders -> folderUnread(accountFolders, INBOX_FOLDER) }
                                    } else {
                                        folderUnread(
                                            coreFolders.filter { it.accountId == selectedCoreAccountId },
                                            selectedCoreFolder,
                                        )
                                    }
                                val showMarkAllRead = folderUnreadTotal > 0 || loadedUnread
                                val showAccountActions = selectedAccount != null
                                // Emptying is offered only in a per-account Trash or Junk
                                // folder — never the unified inbox, which spans accounts.
                                val emptiableFolder =
                                    if (selectedAccountIsRss || selectedCoreAccountId == UNIFIED_ACCOUNT_ID) {
                                        null
                                    } else {
                                        coreFolders.firstOrNull { folder ->
                                            folder.accountId == selectedCoreAccountId &&
                                                folder.name == selectedCoreFolder &&
                                                (folder.role == "trash" || folder.role == "junk")
                                        }
                                    }
                                // Deleting the folder itself is offered only for an
                                // ordinary folder; anything nested under it goes too.
                                val deletableMailboxFolder =
                                    if (selectedAccountIsRss) {
                                        null
                                    } else {
                                        deletableFolder(coreFolders, selectedCoreAccountId, selectedCoreFolder)
                                    }
                                val notifiableMailboxFolder =
                                    if (selectedAccountIsRss) {
                                        null
                                    } else {
                                        notifiableFolder(coreFolders, selectedCoreAccountId, selectedCoreFolder)
                                    }
                                // Any single mail account can gain a folder; feeds and
                                // the unified inbox cannot.
                                val newFolderAccount =
                                    selectedAccount?.takeIf {
                                        !selectedAccountIsRss && selectedCoreAccountId != UNIFIED_ACCOUNT_ID
                                    }
                                // Renaming follows the delete rule, and moves the
                                // subfolders along too.
                                val showFolderActions = newFolderAccount != null || deletableMailboxFolder != null
                                IconButton(onClick = {
                                    mailSearchOpen = true
                                    mailSearchFocusRequests++
                                }) {
                                    Icon(
                                        Icons.Filled.Search,
                                        contentDescription = if (selectedAccountIsRss) tr("threads.searchFeeds") else tr("mobile.mail.searchMail"),
                                    )
                                }
                                Box {
                                    IconButton(onClick = { mailboxMenuOpen = true }) {
                                        Icon(
                                            Icons.Filled.MoreVert,
                                            contentDescription =
                                                if (selectedAccountIsRss) {
                                                    tr("feeds.manageSubscription")
                                                } else {
                                                    tr("threads.actions.title")
                                                },
                                        )
                                    }
                                    MeronDropdownMenu(
                                        expanded = mailboxMenuOpen,
                                        onDismissRequest = { mailboxMenuOpen = false },
                                        modifier = Modifier.width(260.dp),
                                    ) {
                                        FilterModeSegmentedControl(
                                            filter = mailFilter,
                                            onFilterChange = { mode ->
                                                mailFilter = mode
                                                syncCoreThreads(syncFirst = false)
                                            },
                                            modifier =
                                                Modifier
                                                    .fillMaxWidth()
                                                    .padding(horizontal = 12.dp, vertical = 8.dp),
                                        )
                                        AttachmentsOnlyMenuItem(
                                            checked = mailAttachmentsOnly,
                                            onCheckedChange = { on ->
                                                mailAttachmentsOnly = on
                                                syncCoreThreads(syncFirst = false)
                                            },
                                        )
                                        if (showMarkAllRead || showAccountActions) {
                                            HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                        }
                                        if (showMarkAllRead) {
                                            DropdownMenuItem(
                                                text = { Text(tr("threads.actions.markAllAsRead")) },
                                                leadingIcon = {
                                                    Icon(Icons.Filled.MarkEmailUnread, contentDescription = null)
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    markVisibleMailboxAllRead()
                                                },
                                            )
                                        }
                                        emptiableFolder?.let { folder ->
                                            DropdownMenuItem(
                                                text = {
                                                    Text(
                                                        if (folder.role == "junk") {
                                                            tr("threads.actions.emptyJunk")
                                                        } else {
                                                            tr("threads.actions.emptyTrash")
                                                        },
                                                        color = MaterialTheme.colorScheme.error,
                                                    )
                                                },
                                                leadingIcon = {
                                                    Icon(
                                                        Icons.Filled.DeleteForever,
                                                        contentDescription = null,
                                                        tint = MaterialTheme.colorScheme.error,
                                                    )
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    pendingEmptyFolder =
                                                        EmptyFolderTarget(
                                                            accountId = folder.accountId,
                                                            folderId = folder.name,
                                                            folderName = folder.displayName,
                                                            role = folder.role,
                                                        )
                                                },
                                            )
                                        }
                                        notifiableMailboxFolder?.let { folder ->
                                            DropdownMenuItem(
                                                text = {
                                                    Text(
                                                        tr(
                                                            if (folder.notify) {
                                                                "folders.notify.disable"
                                                            } else {
                                                                "folders.notify.enable"
                                                            },
                                                        ),
                                                    )
                                                },
                                                leadingIcon = {
                                                    Icon(
                                                        if (folder.notify) {
                                                            Icons.Filled.NotificationsOff
                                                        } else {
                                                            Icons.Outlined.NotificationsNone
                                                        },
                                                        contentDescription = null,
                                                    )
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    setMailFolderNotify(
                                                        accountId = folder.accountId,
                                                        folderId = folder.name,
                                                        folderName = folder.displayName,
                                                        enabled = !folder.notify,
                                                    )
                                                },
                                            )
                                        }
                                        // Changes to the folder itself, the one destructive item last.
                                        if (showFolderActions) {
                                            HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                        }
                                        newFolderAccount?.let { account ->
                                            DropdownMenuItem(
                                                text = { Text(tr("folders.newFolderOrLabel")) },
                                                leadingIcon = {
                                                    Icon(Icons.Filled.CreateNewFolder, contentDescription = null)
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    promptNewFolder(
                                                        account,
                                                        NewFolderPlacement.OpenMailbox(selectedCoreFolder),
                                                    )
                                                },
                                            )
                                        }
                                        deletableMailboxFolder?.let { folder ->
                                            DropdownMenuItem(
                                                text = { Text(tr("folders.rename.action")) },
                                                leadingIcon = {
                                                    Icon(Icons.Filled.DriveFileRenameOutline, contentDescription = null)
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    promptRenameFolder(folder)
                                                },
                                            )
                                        }
                                        deletableMailboxFolder?.let { folder ->
                                            DropdownMenuItem(
                                                text = {
                                                    Text(
                                                        tr("folders.delete.action"),
                                                        color = MaterialTheme.colorScheme.error,
                                                    )
                                                },
                                                leadingIcon = {
                                                    Icon(
                                                        Icons.Filled.FolderDelete,
                                                        contentDescription = null,
                                                        tint = MaterialTheme.colorScheme.error,
                                                    )
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    pendingDeleteFolder =
                                                        DeleteFolderTarget(
                                                            accountId = folder.accountId,
                                                            folderId = folder.name,
                                                            folderName = folder.displayName,
                                                            nested =
                                                                nestedFolders(
                                                                    coreFolders,
                                                                    folder.accountId,
                                                                    folder.name,
                                                                ).size,
                                                        )
                                                },
                                            )
                                        }
                                        if (showAccountActions) {
                                            if (showMarkAllRead || showFolderActions) {
                                                HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                            }
                                            DropdownMenuItem(
                                                text = { Text(tr("settings.account.accountSettings")) },
                                                leadingIcon = {
                                                    Icon(Icons.Filled.Settings, contentDescription = null)
                                                },
                                                onClick = {
                                                    mailboxMenuOpen = false
                                                    accountSettingsTargetId = selectedAccount.id
                                                    previousTopScreen = Screen.Mail
                                                    screen = Screen.Settings
                                                },
                                            )
                                            if (selectedAccount.let(::accountSummaryIsRss)) {
                                                HorizontalDivider(Modifier.padding(vertical = 4.dp))
                                                DropdownMenuItem(
                                                    text = { Text(tr("feeds.actions.addFeed")) },
                                                    onClick = {
                                                        mailboxMenuOpen = false
                                                        addFeedUrl = ""
                                                        addFeedError = ""
                                                        showAddFeedDialog = true
                                                    },
                                                )
                                                DropdownMenuItem(
                                                    text = { Text(tr("common.import")) },
                                                    onClick = {
                                                        mailboxMenuOpen = false
                                                        services.pickFile(
                                                            listOf("text/xml", "application/xml", "text/*", "*/*"),
                                                            importOpml,
                                                        )
                                                    },
                                                )
                                                DropdownMenuItem(
                                                    text = { Text(tr("common.export")) },
                                                    onClick = {
                                                        mailboxMenuOpen = false
                                                        exportOpmlForSelectedAccount()
                                                    },
                                                )
                                            }
                                        }
                                    }
                                }
                            }
                        },
                    )
                },
                floatingActionButton = {
                    when {
                        selectedAccountIsRss -> {
                            ExtendedFloatingActionButton(
                                onClick = {
                                    addFeedUrl = ""
                                    addFeedError = ""
                                    showAddFeedDialog = true
                                },
                                icon = { Icon(Icons.Filled.Add, contentDescription = tr("feeds.actions.addFeed")) },
                                text = { Text(tr("feeds.actions.addFeed")) },
                            )
                        }

                        coreAccounts.any { !accountSummaryIsRss(it) } -> {
                            ExtendedFloatingActionButton(
                                onClick = ::openCompose,
                                icon = { Icon(Icons.Filled.Edit, contentDescription = tr("mobile.tabs.compose")) },
                                text = { Text(tr("mobile.tabs.compose")) },
                            )
                        }
                    }
                },
                snackbarHost = { SnackbarHost(snackbarHost) },
            ) { innerPadding ->
                Column(Modifier.fillMaxSize().padding(innerPadding.withoutBottom())) {
                    val reconnectAccount2 = selectedAccount?.takeIf { it.needsReconnect }
                    when {
                        reconnectAccount2 != null -> {
                            StatusBanner(
                                message =
                                    tr(
                                        "mobile.status.cantSignIn",
                                        mapOf("account" to reconnectAccount2.email.ifBlank { reconnectAccount2.displayName }),
                                    ),
                                isError = true,
                                actionLabel = tr("settings.account.reconnectButton"),
                                onAction = { reconnectAccount(reconnectAccount2) },
                                onDismiss = null,
                            )
                        }

                        syncError != null -> {
                            val failure = syncError!!
                            val failedAccount = failure.accountId?.let { id -> coreAccounts.firstOrNull { it.id == id } }
                            val accountLabel = mobileConnectivityAccountLabel(failure.accountId, coreAccounts)
                            val proxyEndpoint = mobileProxyEndpointFromSyncError(failure.message)
                            val authLike = isAuthError(failure.message)
                            // A certificate we cannot validate is not a retryable
                            // failure: nothing changes until the user looks at the
                            // certificate and decides to trust it.
                            val untrustedCert =
                                failedAccount != null && untrustedCertificateProtocol(failure.message) != null
                            StatusBanner(
                                message =
                                    when {
                                        untrustedCert -> {
                                            tr("accounts.certificate.title")
                                        }

                                        proxyEndpoint != null && accountLabel != null -> {
                                            tr(
                                                "connectivity.proxyFailedAccount",
                                                mapOf("proxy" to proxyEndpoint, "account" to accountLabel),
                                            )
                                        }

                                        accountLabel != null -> {
                                            tr("connectivity.syncFailedAccount", mapOf("account" to accountLabel))
                                        }

                                        else -> {
                                            tr("connectivity.syncFailed")
                                        }
                                    },
                                isError = true,
                                actionLabel =
                                    when {
                                        untrustedCert -> tr("accounts.certificate.show")
                                        proxyEndpoint != null -> tr("settings.network.proxy")
                                        authLike && failedAccount != null -> tr("settings.account.reconnectButton")
                                        else -> tr("connectivity.retry")
                                    },
                                onAction = {
                                    when {
                                        untrustedCert -> {
                                            showServerCertificate(failedAccount!!.id, failure.message)
                                        }

                                        proxyEndpoint != null -> {
                                            previousTopScreen = Screen.Mail
                                            val customAccountProxy =
                                                failedAccount?.proxy?.mode == "http" ||
                                                    failedAccount?.proxy?.mode == "socks5"
                                            accountSettingsTargetId = failedAccount?.id?.takeIf { customAccountProxy }
                                            accountSettingsProxyTargetId = accountSettingsTargetId
                                            settingsGeneralTarget = !customAccountProxy
                                            screen = Screen.Settings
                                        }

                                        authLike && failedAccount != null -> {
                                            reconnectAccount(failedAccount)
                                        }

                                        else -> {
                                            syncCoreThreads()
                                        }
                                    }
                                },
                                onDismiss = { syncError = null },
                            )
                        }

                        errorBanner != null -> {
                            val authLike = isAuthError(errorBanner!!)
                            val certificateAccountId = certificateErrorAccountId(selectedAccount?.id, pendingCertificateRetry)
                            val certificateAccount = coreAccounts.firstOrNull { it.id == certificateAccountId }
                            // Send failures land here too, so this is where an
                            // untrusted submission-server certificate shows up.
                            val untrustedCert =
                                certificateAccount != null && untrustedCertificateProtocol(errorBanner!!) != null
                            StatusBanner(
                                message = if (untrustedCert) tr("accounts.certificate.title") else errorBanner!!,
                                isError = true,
                                actionLabel =
                                    when {
                                        untrustedCert -> tr("accounts.certificate.show")
                                        authLike && selectedAccount != null -> tr("settings.account.reconnectButton")
                                        else -> tr("connectivity.retry")
                                    },
                                onAction = {
                                    when {
                                        untrustedCert -> {
                                            showServerCertificate(
                                                certificateAccount.id,
                                                errorBanner!!,
                                                pendingCertificateRetry,
                                            )
                                        }

                                        authLike && selectedAccount != null -> {
                                            reconnectAccount(selectedAccount)
                                        }

                                        else -> {
                                            syncCoreThreads()
                                        }
                                    }
                                },
                                onDismiss = { errorBanner = null },
                            )
                        }

                        !notificationPermissionGranted &&
                            !notificationBannerDismissed &&
                            coreAccounts.isNotEmpty() &&
                            initialThreadsLoaded &&
                            !syncing -> {
                            StatusBanner(
                                message = tr("mobile.mail.notificationsBannerText"),
                                isError = false,
                                icon = Icons.Outlined.NotificationsNone,
                                actionLabel = tr("mobile.mail.notificationsBannerEnable"),
                                onAction = {
                                    mobileHost.requestNotificationPermission()
                                    notificationPermissionGranted = mobileHost.notificationsEnabled()
                                },
                                onDismiss = {
                                    notificationBannerDismissed = true
                                    saveAppBoolean(prefs, NOTIFICATION_BANNER_DISMISSED_PREF, true)
                                },
                            )
                        }
                    }
                    val showingBlockingInboxLoad =
                        !initialAccountsLoaded ||
                            accountsLoading ||
                            (coreThreads.isEmpty() && (syncing || !initialThreadsLoaded))
                    LaunchedEffect(
                        screen,
                        initialAccountsLoaded,
                        accountsLoading,
                        coreAccounts.size,
                        coreThreads.size,
                        syncing,
                        initialThreadsLoaded,
                        selectedCoreAccountId,
                        selectedCoreFolder,
                    ) {
                        if (screen == Screen.Mail) {
                            Log.i(
                                "MailLoad",
                                "render mail blocking=$showingBlockingInboxLoad initialAccountsLoaded=$initialAccountsLoaded accountsLoading=$accountsLoading accounts=${coreAccounts.size} threads=${coreThreads.size} syncing=$syncing initialThreadsLoaded=$initialThreadsLoaded selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
                            )
                        }
                    }
                    LaunchedEffect(
                        screen,
                        showingBlockingInboxLoad,
                        activeMailboxLoadKey,
                        activeMailboxLoadStartedAtMillis,
                    ) {
                        if (screen != Screen.Mail || !showingBlockingInboxLoad) return@LaunchedEffect
                        delay(MAILBOX_BLOCKING_WARN_AFTER_MS)
                        val stillBlocking =
                            screen == Screen.Mail &&
                                (
                                    !initialAccountsLoaded ||
                                        accountsLoading ||
                                        (coreThreads.isEmpty() && (syncing || !initialThreadsLoaded))
                                )
                        if (stillBlocking && !blockingMailboxLoadWarned) {
                            blockingMailboxLoadWarned = true
                            Log.w(
                                "MailLoad",
                                "mail UI still blocking after ${MAILBOX_BLOCKING_WARN_AFTER_MS}ms accountsLoaded=$initialAccountsLoaded accountsLoading=$accountsLoading accounts=${coreAccounts.size} threads=${coreThreads.size} syncing=$syncing initialThreadsLoaded=$initialThreadsLoaded activeLoad=$activeMailboxLoadKey selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
                            )
                        }
                        delay(MAILBOX_BLOCKING_TIMEOUT_MS - MAILBOX_BLOCKING_WARN_AFTER_MS)
                        val stillBlocked = {
                            screen == Screen.Mail &&
                                coreAccounts.isNotEmpty() &&
                                coreThreads.isEmpty() &&
                                (syncing || !initialThreadsLoaded)
                        }
                        if (stillBlocked() && syncing) {
                            // The sync request is still in flight — a slow
                            // first sync, not a failure. Switch the loader
                            // copy and give it until the hard cap before
                            // treating it as an error.
                            Log.w(
                                "MailLoad",
                                "mail sync still running after ${MAILBOX_BLOCKING_TIMEOUT_MS}ms accounts=${coreAccounts.size} activeLoad=$activeMailboxLoadKey selectedAccount=$selectedCoreAccountId folder=$selectedCoreFolder",
                            )
                            blockingMailboxLoadSlow = true
                            delay(MAILBOX_BLOCKING_HARD_TIMEOUT_MS - MAILBOX_BLOCKING_TIMEOUT_MS)
                        }
                        if (stillBlocked()) expireBlockingMailboxLoad()
                    }
                    PullToRefreshBox(
                        isRefreshing = syncing && !showingBlockingInboxLoad,
                        onRefresh = { syncCoreThreads(scrollToTopOnSuccess = true) },
                        modifier = Modifier.fillMaxSize(),
                    ) {
                        when {
                            !initialAccountsLoaded || accountsLoading -> {
                                LoadingState(
                                    tr(if (coreMigrating) "connectivity.upgradingStore" else "mobile.status.loadingInbox"),
                                )
                            }

                            coreAccounts.isEmpty() -> {
                                EmptyState(
                                    icon = Icons.Filled.PersonAdd,
                                    title = tr("empty.welcomeTitle"),
                                    text = tr("empty.mailOrRssSetupText"),
                                    actionLabel = tr("accounts.actions.addAccount"),
                                    onAction = {
                                        resetPasswordAccountForm()
                                        addSection = 0
                                        screen = Screen.AddAccount
                                    },
                                )
                            }

                            coreThreads.isEmpty() && (syncing || !initialThreadsLoaded) -> {
                                LoadingState(
                                    if (selectedAccountIsRss) {
                                        if (blockingMailboxLoadSlow) {
                                            tr("mobile.status.stillSyncingFeeds")
                                        } else {
                                            tr("mobile.status.loadingFeeds")
                                        }
                                    } else if (syncingUnfetchedMailbox) {
                                        tr("threads.actions.syncing")
                                    } else if (blockingMailboxLoadSlow) {
                                        tr("mobile.status.stillSyncingInbox")
                                    } else {
                                        tr("mobile.status.loadingInbox")
                                    },
                                )
                            }

                            coreThreads.isEmpty() -> {
                                EmptyMailbox(selectedAccountIsRss)
                            }

                            else -> {
                                MailList(
                                    threads = coreThreads,
                                    accounts = coreAccounts,
                                    position = mailListPosition,
                                    scrollToTopRequest = mailListScrollToTopRequest,
                                    canLoadMore = pageableCoreAccounts().isNotEmpty(),
                                    loadingMore = loadingMoreThreads,
                                    onOpen = { readCoreThread(it, browseSource = ThreadBrowseSource.MailList) },
                                    onToggleStar = ::toggleStar,
                                    onArchive = ::archiveOrRemove,
                                    onDelete = ::deleteThread,
                                    swipeStartToEndAction = swipeStartToEndAction,
                                    swipeEndToStartAction = swipeEndToStartAction,
                                    selectedThreadIds = selectedMailThreadIds,
                                    selectionActive = mailSelectionActive,
                                    onToggleSelected = { thread ->
                                        selectedMailThreadIds =
                                            if (thread.id in selectedMailThreadIds) {
                                                selectedMailThreadIds - thread.id
                                            } else {
                                                selectedMailThreadIds + thread.id
                                            }
                                        if (selectedMailThreadIds.isEmpty()) {
                                            mailSelectionMenuOpen = false
                                        }
                                    },
                                    onLongPress = { thread ->
                                        selectedMailThreadIds =
                                            if (thread.id in selectedMailThreadIds) {
                                                selectedMailThreadIds
                                            } else {
                                                selectedMailThreadIds + thread.id
                                            }
                                    },
                                    onLoadMore = { userInitiated ->
                                        loadMoreCoreThreads(quiet = !userInitiated)
                                    },
                                    showSenderImages = showSenderImages,
                                    showAccountBadge = selectedCoreAccountId == UNIFIED_ACCOUNT_ID,
                                    viewedAccountId = selectedCoreAccountId,
                                    viewedFolderId = selectedCoreFolder,
                                    folders = coreFolders,
                                    foldersByAccount = foldersByAccount,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MeronMobileState.EmptyMailbox(isRss: Boolean) {
    if (initialMailboxSyncFailed == mailboxSyncKey(selectedCoreAccountId, selectedCoreFolder)) {
        EmptyState(
            icon = Icons.Outlined.Drafts,
            title = tr("mail.toast.syncFailed"),
            text = "",
            actionLabel = tr("connectivity.retry"),
            onAction = { syncCoreThreads(syncFirst = false, syncUnfetched = true) },
        )
        return
    }

    val narrowed = mailSearch.isNotBlank() || mailFilter != FilterMode.All || mailAttachmentsOnly
    // A narrowed page can be empty with older mail still to read.
    val canPageOn = narrowed && pageableCoreAccounts().isNotEmpty()
    EmptyState(
        icon = Icons.Outlined.Drafts,
        title =
            when {
                narrowed -> tr("empty.noMatchingMail")
                isRss -> tr("empty.noFeeds")
                else -> tr("empty.nothingHereYet")
            },
        text =
            when {
                narrowed -> tr("empty.adjustSearchFilter")
                isRss -> tr("empty.addFeedToStart")
                else -> ""
            },
        actionLabel =
            when {
                canPageOn -> tr("threads.actions.loadMore")
                isRss -> null
                else -> tr("mobile.mail.syncMailbox")
            },
        onAction =
            when {
                canPageOn -> ({ loadMoreCoreThreads(quiet = false) })
                isRss -> null
                else -> ({ syncCoreThreads() })
            },
    )
}
