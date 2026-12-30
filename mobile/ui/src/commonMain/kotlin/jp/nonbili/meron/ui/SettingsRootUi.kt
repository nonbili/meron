package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Event
import androidx.compose.material.icons.filled.FilterList
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.accountSummaryIsRss

// Mirrors the desktop Settings sidebar: General, Messages,
// Composer, Rules, Calendars & tasks and Encryption, then Kanban
// boards, Mail accounts, Chat accounts, and Feed accounts.
@Composable
internal fun SettingsRootPage(
    accounts: List<AccountSummary>,
    hiddenNavigationAccountIds: Set<String>,
    kanbanBoards: List<KanbanBoardSpec>,
    chats: ChatsState,
    /** Opens one of [SettingsRoutes] that needs nothing selected. */
    onOpen: (route: String) -> Unit,
    onOpenBoard: (boardId: String) -> Unit,
    onAddBoard: () -> Unit,
    onOpenAccount: (accountId: String) -> Unit,
    onAddMailAccount: () -> Unit,
    onOpenChatAccount: (accountId: String) -> Unit,
    onAddChatAccount: () -> Unit,
    onAddFeedAccount: () -> Unit,
    /** Whether to show the chat accounts first. */
    initialChatAccounts: Boolean,
    onConsumeInitialChatAccounts: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val mailAccounts = accounts.filter { !accountSummaryIsRss(it) }
    val feedAccounts = accounts.filter { accountSummaryIsRss(it) }
    val chatAccounts = chats.accounts
    val chatServices = chats.services
    val rootListState = rememberLazyListState()
    // Where the list has them, as it was last put together.
    val chatAccountsIndex = remember { intArrayOf(0) }
    SettingsList(modifier.appScrollbar(rootListState), state = rootListState) {
        item {
            SettingsRow(
                icon = Icons.Filled.Settings,
                title = tr("settings.sections.general"),
                subtitle = null,
                onClick = { onOpen(SettingsRoutes.General) },
            )
        }
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.Chat,
                title = tr("settings.sections.messages"),
                subtitle = null,
                onClick = { onOpen(SettingsRoutes.Messages) },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Edit,
                title = tr("settings.sections.composer"),
                subtitle = null,
                onClick = { onOpen(SettingsRoutes.Composer) },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.FilterList,
                title = tr("rules.title"),
                subtitle = null,
                onClick = { onOpen(SettingsRoutes.Rules) },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Event,
                title = tr("settings.calendars.nav"),
                subtitle = null,
                onClick = { onOpen(SettingsRoutes.Calendars) },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Lock,
                title = tr("crypto.peers.nav"),
                subtitle = null,
                onClick = { onOpen(SettingsRoutes.Encryption) },
            )
        }
        // What few use, folded into a page: syncing devices, and
        // Meron servers, as on the desktop.
        item {
            SettingsRow(
                icon = Icons.Filled.Tune,
                title = tr("settings.sections.advanced"),
                onClick = { onOpen(SettingsRoutes.Advanced) },
            )
        }
        section(tr("settings.sections.kanbanBoards"))
        if (kanbanBoards.isEmpty()) item { SettingsEmptyLabel(tr("settings.sections.noBoards")) }
        items(kanbanBoards, key = { it.id }) { board ->
            SettingsRow(
                icon = Icons.Filled.ViewKanban,
                leading = { KanbanBoardTile(board, 40.dp) },
                title = board.name,
                subtitle = tr("settings.kanban.boardColumns", mapOf("count" to board.columns.size)),
                onClick = { onOpenBoard(board.id) },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Add,
                title = tr("kanban.actions.addBoard"),
                subtitle = null,
                onClick = onAddBoard,
            )
        }
        section(tr("settings.sections.mailAccounts"))
        if (mailAccounts.isEmpty()) {
            item { SettingsEmptyLabel(tr("settings.sections.noMailAccounts")) }
        } else {
            items(mailAccounts, key = { it.id }) { account ->
                SettingsAccountRow(
                    account = account,
                    hidden = account.id in hiddenNavigationAccountIds,
                    onClick = { onOpenAccount(account.id) },
                )
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Add,
                title = tr("settings.account.addMailAccount"),
                subtitle = null,
                onClick = onAddMailAccount,
            )
        }
        // Not where there are no chat services.
        if (chatServices.isNotEmpty() || chatAccounts.isNotEmpty()) {
            chatAccountsIndex[0] = entries.size
            ChatAccountsSection(
                accounts = chatAccounts,
                canAdd = chatServices.isNotEmpty(),
                onOpen = onOpenChatAccount,
                onAdd = onAddChatAccount,
            )
        }
        section(tr("settings.sections.feedAccounts"))
        if (feedAccounts.isEmpty()) {
            item { SettingsEmptyLabel(tr("settings.sections.noFeedAccounts")) }
        } else {
            items(feedAccounts, key = { it.id }) { account ->
                SettingsAccountRow(
                    account = account,
                    hidden = account.id in hiddenNavigationAccountIds,
                    fallbackTitle = tr("accounts.rssAtomFeeds"),
                    showAccountIdFallback = false,
                    showDefaultSubtitle = false,
                    onClick = { onOpenAccount(account.id) },
                )
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Add,
                title = tr("mobile.accounts.addRssAccount"),
                subtitle = null,
                onClick = onAddFeedAccount,
            )
        }
    }
    LaunchedEffect(initialChatAccounts) {
        if (initialChatAccounts) {
            rootListState.scrollToItem(chatAccountsIndex[0])
            onConsumeInitialChatAccounts()
        }
    }
}
