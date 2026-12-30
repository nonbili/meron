package jp.nonbili.meron.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.SelectAll
import androidx.compose.material.icons.filled.Sell
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.StarBorder
import androidx.compose.material.icons.outlined.FolderOpen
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
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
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
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch

// Thread-list scroll positions kept across mailbox switches. Comfortably covers
// the unified inbox plus a few accounts' folders; beyond that the oldest are
// dropped rather than held for the lifetime of the process.
private const val MAX_REMEMBERED_MAIL_LIST_STATES = 12

@Composable
internal fun MeronMobileState.SelectedThreadSpamMenuItem(thread: ThreadSummary) {
    if (spamFolderForThread(thread) != null) {
        MarkAsSpamMenuItem {
            mailSelectionMenuOpen = false
            markThreadAsSpam(thread) { selectedMailThreadIds = emptySet() }
        }
    }
}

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
                activeMailboxLoadKey?.query?.isNotBlank() == true ||
                (showsPeople() && (people.listed?.query?.isNotBlank() == true || people.wanted?.query?.isNotBlank() == true))
            ) {
                mailSearch = ""
                syncCoreThreads(syncFirst = false)
            }
        }
        BackHandler(enabled = showMailSearch && !mailSelectionActive && drawerState.isClosed, onBack = closeMailSearch)
        BackHandler(enabled = mailSelectionActive && drawerState.isClosed) { selectedMailThreadIds = emptySet() }
        if (searchOptionsOpen) {
            val starredView = selectedCoreAccountId == UNIFIED_ACCOUNT_ID && isUnifiedStarredFolder(selectedCoreFolder)
            val savedSearchView = customViewFor(selectedCoreAccountId)?.isSavedSearch == true
            SearchOptionsSheet(
                state = state,
                query = mailSearch,
                onDismiss = { searchOptionsOpen = false },
                onSearch = { query ->
                    mailSearch = query
                    syncCoreThreads(syncFirst = false)
                },
                contactsAccountId = selectedCoreAccountId.takeUnless(::isMergedAccount).orEmpty(),
                // A saved search keeps to its own folders, whatever the scope.
                folderScope = if (starredView || selectedAccountIsRss || savedSearchView) null else mailSearchScope,
                onFolderScopeChange = ::persistMailSearchScope,
                // A saved search narrowed by a search isn't saved again, as on a board.
                onSaveView =
                    if (starredView || selectedAccountIsRss || savedSearchView) {
                        null
                    } else {
                        { query -> openCustomViewEditor(initial = CustomView(id = "", name = query, folders = listedViewFolders(query), query = query)) }
                    },
            )
        }
        val peopleListed = people.listed?.takeIf { showsPeople() && it.viewAccount == selectedCoreAccountId }
        val mailListKey =
            peopleListed?.let {
                mailboxCacheKey(it.viewAccount, selectedCoreFolder, it.query, if (it.unreadOnly) FilterMode.Unread else FilterMode.All, false, mailSearchScope)
            }
                ?: visibleMailboxKey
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
                MailRouteDrawer(drawerState, drawerFolders)
            },
        ) {
            Scaffold(
                topBar = {
                    TopAppBar(
                        colors = appBarColors.copy(containerColor = appBarColor),
                        title = {
                            MailRouteTitle(
                                selectedAccount = selectedAccount,
                                selectedAccountIsRss = selectedAccountIsRss,
                                mailSelectionActive = mailSelectionActive,
                                selectedMailThreads = selectedMailThreads,
                                showMailSearch = showMailSearch,
                                onOpenSearchOptions = { searchOptionsOpen = true },
                                mailSearchFocus = mailSearchFocus,
                            )
                        },
                        navigationIcon = {
                            MailRouteNavigation(drawerState, mailSelectionActive, showMailSearch, closeMailSearch)
                        },
                        actions = {
                            if (mailSelectionActive) {
                                MailSelectionActions(selectedMailThreads)
                            } else if (!showMailSearch) {
                                // An open search takes the whole bar, the folder's menu included.
                                MailboxActions(
                                    selectedAccount = selectedAccount,
                                    selectedAccountIsRss = selectedAccountIsRss,
                                    onOpenSearch = {
                                        mailSearchOpen = true
                                        mailSearchFocusRequests++
                                    },
                                    importOpml = importOpml,
                                )
                            }
                        },
                    )
                },
                floatingActionButton = {
                    MailRouteFab(selectedAccountIsRss)
                },
                snackbarHost = { MeronSnackbarHost(snackbarHost) },
            ) { innerPadding ->
                Column(Modifier.fillMaxSize().padding(innerPadding.withoutBottom())) {
                    MailStatusBanners(selectedAccount)
                    val showingBlockingInboxLoad =
                        !initialAccountsLoaded ||
                            accountsLoading ||
                            (coreThreads.isEmpty() && (syncing || !initialThreadsLoaded))
                    MailLoadWatchdog(showingBlockingInboxLoad)
                    MailRouteList(selectedAccountIsRss, mailSelectionActive, mailListPosition, showingBlockingInboxLoad)
                }
            }
        }
    }
}

/** The navigation drawer: accounts, boards, and the app's other screens. */
@Composable
private fun MeronMobileState.MailRouteDrawer(
    drawerState: DrawerState,
    drawerFolders: List<FolderSummary>,
) {
    MailDrawer(
        accounts = coreAccounts.filterNot { it.id in hiddenNavigationAccountIds },
        selectedAccountId = selectedCoreAccountId,
        folders = drawerFolders,
        currentScreen = screen,
        showUnreadBadges = showUnreadBadges,
        showUnifiedInboxNav = showUnifiedInboxNav,
        customViews = customViews,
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
        onSelectCustomView = { view ->
            if (screen != Screen.Mail || selectedCoreAccountId != viewAccountId(view.id)) {
                openCoreMailbox(viewAccountId(view.id))
            }
            screen = Screen.Mail
            scope.launch { drawerState.close() }
        },
        onAddCustomView = {
            openCustomViewEditor()
            scope.launch { drawerState.close() }
        },
        onAddKanbanBoard = {
            openNewKanbanBoard()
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
            previousTopScreen = screen
            showAddAccount(AddAccountSection.Mail)
            scope.launch { drawerState.close() }
        },
        onOpenSettings = {
            previousTopScreen = screen
            screen = Screen.Settings
            scope.launch { drawerState.close() }
        },
        onOpenScheduled = scheduledMailDrawerAction(drawerState),
        chats = drawerChats(drawerState),
        scheduledBadge = scheduledMailBadge(),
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
}

/** The mail list's bar title: the selection count, the search, or the folder. */
@Composable
private fun MeronMobileState.MailRouteTitle(
    selectedAccount: AccountSummary?,
    selectedAccountIsRss: Boolean,
    mailSelectionActive: Boolean,
    selectedMailThreads: List<ThreadSummary>,
    showMailSearch: Boolean,
    onOpenSearchOptions: () -> Unit,
    mailSearchFocus: FocusRequester,
) {
    if (mailSelectionActive) {
        MailSelectionTitle(selectedMailThreads.size, height = 44.dp)
    } else if (showMailSearch) {
        HeaderSearchField(
            search = mailSearch,
            placeholder = searchLabel(selectedAccountIsRss),
            onSearchChange = { mailSearch = it },
            onSearchSubmit = { syncCoreThreads(syncFirst = false) },
            // Feeds and people are searched by plain text; the operators are mail's.
            onOpenOptions = if (selectedAccountIsRss || showsPeople()) null else onOpenSearchOptions,
            focusRequester = mailSearchFocus,
        )
    } else {
        Row(verticalAlignment = Alignment.CenterVertically) {
            // An RSS account has folders to choose between only
            // once it has any besides its Inbox. The unified view
            // picks by role instead of by mailbox name — each
            // entry means "every account's own Sent/Archive/…".
            val unifiedMailbox = selectedCoreAccountId == UNIFIED_ACCOUNT_ID
            val feedFolders =
                selectedAccountIsRss &&
                    feedFoldersOffered(foldersByAccount[selectedCoreAccountId].orEmpty(), selectedCoreFolder)
            val customView = customViewFor(selectedCoreAccountId)
            if (isViewAccount(selectedCoreAccountId)) {
                Text(customView?.name.orEmpty(), fontSize = 18.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            } else if (!selectedAccountIsRss || feedFolders) {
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
}

/** What a search of the list on screen looks for. */
@Composable
internal fun MeronMobileState.searchLabel(selectedAccountIsRss: Boolean): String =
    when {
        selectedAccountIsRss -> tr("threads.searchFeeds")
        showsPeople() -> tr("people.search")
        else -> tr("mobile.mail.searchMail")
    }

/** The bar's leading button: clear the selection, leave the search, or open the drawer. */
@Composable
private fun MeronMobileState.MailRouteNavigation(
    drawerState: DrawerState,
    mailSelectionActive: Boolean,
    showMailSearch: Boolean,
    closeMailSearch: () -> Unit,
) {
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
}

/** What the bar offers for the selected conversations. */
@Composable
private fun MeronMobileState.MailSelectionActions(selectedMailThreads: List<ThreadSummary>) {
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
}

/** Add a feed in a feed account, or write mail where there is a mail account. */
@Composable
private fun MeronMobileState.MailRouteFab(selectedAccountIsRss: Boolean) {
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
}
