package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.RssFeed
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.TableRows
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

/**
 * What the app shows when it starts, in place of the last used screen: a board
 * when [boardId] is set, otherwise the mailbox [folderId] of [accountId], which
 * can also be the unified inbox or a smart folder.
 */
@Serializable
internal data class StartupTarget(
    val accountId: String = "",
    val folderId: String = INBOX_FOLDER,
    val boardId: String = "",
)

private val startupTargetJson = Json { ignoreUnknownKeys = true }

/** The chosen start screen; null for the last used one, the default. */
internal fun loadStartupTarget(prefs: AppPreferences): StartupTarget? {
    val stored = prefs.getString(STARTUP_TARGET_PREF, "").ifBlank { return null }
    return runCatching { startupTargetJson.decodeFromString<StartupTarget>(stored) }
        .getOrNull()
        ?.takeIf { it.boardId.isNotBlank() || it.accountId.isNotBlank() }
}

// The default is stored as blank rather than removed, so that it too reaches
// the settings table, which would otherwise bring the old choice back.
internal fun saveStartupTarget(
    prefs: AppPreferences,
    target: StartupTarget?,
) = prefs.putString(STARTUP_TARGET_PREF, target?.let { startupTargetJson.encodeToString(it) }.orEmpty())

internal fun MeronMobileState.chooseStartupTarget(target: StartupTarget?) {
    startupTarget = target
    saveStartupTarget(prefs, target)
}

/** Follow a folder rename in the chosen start screen. */
internal fun MeronMobileState.renameStartupFolder(
    accountId: String,
    renames: Map<String, String>,
) {
    val target = startupTarget?.takeIf { it.boardId.isBlank() && it.accountId == accountId } ?: return
    val renamed = renames[target.folderId] ?: return
    chooseStartupTarget(target.copy(folderId = renamed))
}

/** Back to the last used screen when the chosen folder is among those [removed]. */
internal fun MeronMobileState.clearDeletedStartupFolder(
    accountId: String,
    removed: Set<String>,
) {
    val target = startupTarget?.takeIf { it.boardId.isBlank() && it.accountId == accountId } ?: return
    if (target.folderId in removed) chooseStartupTarget(null)
}

/** The same for a folder deleted or renamed outside the app, once [folders], as
 *  listed for the account, no longer has it. */
internal fun MeronMobileState.clearMissingStartupFolder(
    accountId: String,
    folders: List<FolderSummary>,
) {
    val target = startupTarget ?: return
    // Until the account's folders are listed, only its inbox is known.
    if (isMergedAccount(accountId) || folders.size <= 1) return
    if (folders.none { kanbanFolderIdsEqual(it.name, target.folderId) }) {
        clearDeletedStartupFolder(accountId, setOf(target.folderId))
    }
}

/** Names the start screen in Settings. One this device doesn't have, as after
 *  its account was removed, reads as the last used screen, which opens instead. */
@Composable
internal fun MeronMobileState.startupTargetLabel(): String {
    val lastUsed = tr("settings.startScreen.lastUsed")
    val target = startupTarget ?: return lastUsed
    if (target.boardId.isNotBlank()) return kanbanBoards.firstOrNull { it.id == target.boardId }?.name ?: lastUsed
    if (target.accountId == UNIFIED_ACCOUNT_ID) return tr("kanban.columns.unifiedInbox")
    if (isViewAccount(target.accountId)) return customViewFor(target.accountId)?.name ?: lastUsed
    val account = coreAccounts.firstOrNull { it.id == target.accountId } ?: return lastUsed
    val inbox = target.folderId.equals(INBOX_FOLDER, ignoreCase = true)
    val folder =
        when {
            inbox && accountSummaryIsRss(account) -> tr("feeds.allFeeds")
            inbox -> tr("folders.roles.inbox")
            else -> foldersByAccount[account.id]?.firstOrNull { it.name == target.folderId }?.let(::folderLeafName) ?: target.folderId
        }
    return "${account.displayName.ifBlank { account.email }} · $folder"
}

@Composable
internal fun StartupTargetDialog(state: MeronMobileState) {
    with(state) {
        if (!showStartupTargetDialog) return
        val expandedAccounts =
            remember {
                mutableStateMapOf<String, Boolean>().apply { startupTarget?.accountId?.let { put(it, true) } }
            }
        LaunchedEffect(Unit) { startupTarget?.accountId?.let(::ensureAccountFolders) }
        val choose = { target: StartupTarget? ->
            chooseStartupTarget(target)
            showStartupTargetDialog = false
        }
        MeronAlertDialog(
            onDismissRequest = { showStartupTargetDialog = false },
            title = { Text(tr("settings.startScreen.label")) },
            text = {
                val listState = rememberLazyListState()
                LazyColumn(
                    Modifier.heightIn(max = 460.dp).appScrollbar(listState),
                    state = listState,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    item {
                        SidebarLikeDialogRow(
                            selected = startupTarget == null,
                            title = tr("settings.startScreen.lastUsed"),
                            subtitle = null,
                            onClick = { choose(null) },
                            leadingIcon = Icons.Filled.History,
                        )
                    }
                    item {
                        val unified = StartupTarget(UNIFIED_ACCOUNT_ID)
                        SidebarLikeDialogRow(
                            selected = startupTarget == unified,
                            title = tr("kanban.columns.unifiedInbox"),
                            subtitle = null,
                            onClick = { choose(unified) },
                            leadingIcon = Icons.Filled.Inbox,
                        )
                    }
                    if (customViews.isNotEmpty()) {
                        item { StartupTargetSection(tr("drawer.views")) }
                        items(customViews, key = { "view\n${it.id}" }) { view ->
                            val target = StartupTarget(viewAccountId(view.id))
                            SidebarLikeDialogRow(
                                selected = startupTarget == target,
                                title = view.name,
                                subtitle = null,
                                onClick = { choose(target) },
                                leadingIcon = if (view.isSavedSearch) Icons.Filled.Search else Icons.Filled.TableRows,
                            )
                        }
                    }
                    if (kanbanBoards.isNotEmpty()) {
                        item { StartupTargetSection(tr("settings.sections.kanbanBoards")) }
                        items(kanbanBoards, key = { "board\n${it.id}" }) { board ->
                            val target = StartupTarget(boardId = board.id)
                            SidebarLikeDialogRow(
                                selected = startupTarget == target,
                                title = board.name,
                                subtitle = null,
                                onClick = { choose(target) },
                                leadingIcon = Icons.Filled.ViewKanban,
                            )
                        }
                    }
                    coreAccounts.forEach { account ->
                        val expanded = expandedAccounts[account.id] == true
                        item(key = "account\n${account.id}") {
                            AccountHeaderDialogRow(
                                account = account,
                                collapsed = !expanded,
                                onClick = {
                                    expandedAccounts[account.id] = !expanded
                                    if (!expanded) ensureAccountFolders(account.id)
                                },
                            )
                        }
                        if (expanded) {
                            val rows = startupFolderRows(account, foldersByAccount[account.id].orEmpty())
                            itemsIndexed(
                                rows,
                                key = { index, row -> "${account.id}\n$index\n${row.node.folder?.name ?: row.node.name}" },
                            ) { _, row ->
                                StartupFolderRow(account, row, startupTarget, choose)
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { showStartupTargetDialog = false }) { Text(tr("buttons.cancel")) }
            },
        )
    }
}

private fun startupFolderRows(
    account: AccountSummary,
    folders: List<FolderSummary>,
) = flattenFolderTree(buildFolderTree(folders.ifEmpty { listOf(FolderSummary(account.id, INBOX_FOLDER, 0)) }))

@Composable
private fun StartupTargetSection(title: String) {
    Text(
        title,
        fontSize = 12.sp,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(start = 4.dp, top = 8.dp),
    )
}

@Composable
private fun StartupFolderRow(
    account: AccountSummary,
    row: FolderTreeRow,
    selected: StartupTarget?,
    onChoose: (StartupTarget) -> Unit,
) {
    val folder = row.node.folder
    val inbox = folder?.name.equals(INBOX_FOLDER, ignoreCase = true)
    val feedInbox = inbox && accountSummaryIsRss(account)
    SidebarLikeDialogRow(
        selected =
            folder != null &&
                selected?.accountId == account.id &&
                selected.boardId.isBlank() &&
                kanbanFolderIdsEqual(selected.folderId, folder.name),
        title =
            when {
                feedInbox -> tr("feeds.allFeeds")
                inbox -> tr("folders.roles.inbox")
                else -> row.node.name.replaceFirstChar { it.uppercase() }
            },
        subtitle = null,
        onClick = { folder?.let { onChoose(StartupTarget(account.id, if (inbox) INBOX_FOLDER else it.name)) } },
        indent = 24.dp + (row.depth * 16).dp,
        // Structural nodes (no folder of their own) are labels only.
        enabled = folder != null,
        leadingIcon =
            when {
                feedInbox -> Icons.Filled.RssFeed
                folder != null -> folderIcon(folder)
                else -> folderIcon(row.node.name)
            },
    )
}
