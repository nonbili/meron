package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.History
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.ThreadSummary

@Composable
internal fun MoveThreadDialog(
    threads: List<ThreadSummary>,
    folders: List<FolderSummary>,
    accounts: List<AccountSummary> = emptyList(),
    recentTransfers: List<RecentThreadTransferItem> = emptyList(),
    onMove: (FolderSummary) -> Unit,
    onNewFolder: (accountId: String) -> Unit,
    onDismiss: () -> Unit,
) {
    ThreadDestinationDialog(
        threads,
        folders,
        accounts,
        recentTransfers.forAction("move"),
        "threads.moveConversation",
        "folders.noOtherAvailable",
        onMove,
        onNewFolder,
        onDismiss,
    )
}

@Composable
internal fun CopyThreadDialog(
    threads: List<ThreadSummary>,
    folders: List<FolderSummary>,
    accounts: List<AccountSummary> = emptyList(),
    recentTransfers: List<RecentThreadTransferItem> = emptyList(),
    onCopy: (FolderSummary) -> Unit,
    onNewFolder: (accountId: String) -> Unit,
    onDismiss: () -> Unit,
) {
    ThreadDestinationDialog(
        threads,
        folders,
        accounts,
        recentTransfers.forAction("copy"),
        "threads.copyConversation",
        "folders.noCopyTargets",
        onCopy,
        onNewFolder,
        onDismiss,
    )
}

private data class DestinationAccount(
    val id: String,
    val label: String,
    val avatarUrl: String = "",
)

/**
 * Recent targets of this action first, then one row per account (the first
 * thread's own first) that expands to that account's folders. A lone account's
 * folders are listed directly. Nested folders are indented under their parent.
 * A folder can't be picked only when every thread is already in it. Each
 * account's folders end with a row that makes a new one there.
 */
@Composable
private fun ThreadDestinationDialog(
    threads: List<ThreadSummary>,
    folders: List<FolderSummary>,
    accounts: List<AccountSummary>,
    recents: List<RecentThreadTransferItem>,
    titleKey: String,
    emptyKey: String,
    onPick: (FolderSummary) -> Unit,
    onNewFolder: (accountId: String) -> Unit,
    onDismiss: () -> Unit,
) {
    val thread = threads.first()
    val foldersByAccount = folders.groupBy { it.accountId.ifBlank { thread.accountId } }
    val accountGroups =
        if (accounts.isNotEmpty()) {
            accounts.map { account ->
                DestinationAccount(account.id, account.displayName.ifBlank { account.email.ifBlank { account.id } }, account.avatarUrl)
            }
        } else {
            foldersByAccount.keys.map { accountId -> DestinationAccount(accountId, accountId) }
        }.sortedBy { it.id != thread.accountId }

    fun targetFolders(accountId: String) =
        foldersByAccount[accountId]
            .orEmpty()
            .let { accountFolders ->
                destinationFolderRows(accountFolders) { folder ->
                    threads.all { accountId == it.accountId && folder.name.equals(it.folder, ignoreCase = true) }
                }
            }
    val inlineAccount = accountGroups.singleOrNull()
    val targetCount = accountGroups.sumOf { targetFolders(it.id).size }
    var expandedAccountId by remember { mutableStateOf<String?>(null) }
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr(titleKey)) },
        text = {
            val listState = rememberLazyListState()
            LazyColumn(
                Modifier.heightIn(max = 420.dp).appScrollbar(listState),
                state = listState,
                // Each row is already a 48dp touch target; no gap is needed between them.
                verticalArrangement = Arrangement.spacedBy(0.dp),
            ) {
                item {
                    Text(
                        threads.singleOrNull()?.let { it.subject.ifBlank { tr("threads.noSubject") } }
                            ?: tr("mobile.mail.selectedCount", mapOf("count" to threads.size)),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        style = MaterialTheme.typography.bodySmall,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                if (targetCount == 0 && recents.isEmpty()) {
                    item {
                        Text(
                            tr(emptyKey),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            style = MaterialTheme.typography.bodyMedium,
                            modifier = Modifier.padding(vertical = 12.dp),
                        )
                    }
                    inlineAccount?.let { account ->
                        item(key = "new:${account.id}") { NewFolderAction { onNewFolder(account.id) } }
                    }
                    if (accountGroups.size < 2) return@LazyColumn
                }
                // Named, so a recent folder isn't taken for a duplicate of the same
                // folder in the full list below the divider.
                if (recents.isNotEmpty()) {
                    item(key = "recent-heading") {
                        Text(
                            tr("threads.recentDestinations"),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            style = MaterialTheme.typography.labelMedium,
                            modifier = Modifier.padding(top = 8.dp, bottom = 2.dp),
                        )
                    }
                }
                items(recents, key = { "recent:${it.transfer.targetAccountId}\n${it.folder.name}" }) { recent ->
                    DestinationAction({ DestinationIcon(Icons.Filled.History) }, recent.destination) {
                        onPick(recent.folder.copy(accountId = recent.transfer.targetAccountId))
                    }
                }
                if (recents.isNotEmpty() && accountGroups.isNotEmpty()) {
                    item(key = "recent-divider") { HorizontalDivider(Modifier.padding(vertical = 8.dp), thickness = 1.dp, color = MaterialTheme.colorScheme.outline) }
                }
                if (inlineAccount != null) {
                    val accountFolders = targetFolders(inlineAccount.id)
                    if (accountFolders.isEmpty()) {
                        item(key = "empty:${inlineAccount.id}") { NoFoldersText() }
                    } else {
                        items(accountFolders, key = { "${inlineAccount.id}\n${it.node.path}" }) { row ->
                            FolderDestinationAction(row, onPick = onPick)
                        }
                    }
                    item(key = "new:${inlineAccount.id}") { NewFolderAction { onNewFolder(inlineAccount.id) } }
                    return@LazyColumn
                }
                accountGroups.forEach { account ->
                    val expanded = expandedAccountId == account.id
                    item(key = "account:${account.id}") {
                        DestinationAction(
                            { AccountBadgeAvatar(account.label, account.avatarUrl, 20.dp) },
                            account.label,
                            trailing = if (expanded) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                        ) {
                            expandedAccountId = if (expanded) null else account.id
                        }
                    }
                    if (expanded) {
                        val accountFolders = targetFolders(account.id)
                        if (accountFolders.isEmpty()) {
                            item(key = "empty:${account.id}") { NoFoldersText(Modifier.padding(start = 16.dp)) }
                        } else {
                            items(accountFolders, key = { "${account.id}\n${it.node.path}" }) { row ->
                                FolderDestinationAction(row, indent = 16.dp, onPick = onPick)
                            }
                        }
                        item(key = "new:${account.id}") {
                            NewFolderAction(Modifier.padding(start = 16.dp)) { onNewFolder(account.id) }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) }
        },
    )
}

@Composable
private fun NoFoldersText(modifier: Modifier = Modifier) {
    Text(
        tr("folders.noneAvailable"),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        style = MaterialTheme.typography.bodySmall,
        modifier = modifier.padding(horizontal = 8.dp, vertical = 6.dp),
    )
}

@Composable
private fun FolderDestinationAction(
    row: DestinationFolderRow,
    indent: Dp = 0.dp,
    onPick: (FolderSummary) -> Unit,
) {
    val folder = row.node.folder
    DestinationAction(
        { DestinationIcon(folder?.let { folderIcon(it) } ?: folderIcon(row.node.name)) },
        row.node.name.replaceFirstChar { it.uppercase() },
        Modifier.padding(start = indent + (row.depth * 16).dp),
        enabled = row.pickable,
    ) { folder?.let(onPick) }
}

@Composable
private fun NewFolderAction(
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    DestinationAction({ DestinationIcon(Icons.Filled.CreateNewFolder) }, tr("folders.newFolderOrLabel"), modifier, onClick = onClick)
}

@Composable
private fun DestinationIcon(icon: ImageVector) {
    Icon(
        icon,
        contentDescription = null,
        modifier = Modifier.size(18.dp),
        tint = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
private fun DestinationAction(
    leading: @Composable () -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    trailing: ImageVector? = null,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    TextButton(onClick = onClick, enabled = enabled, modifier = modifier.fillMaxWidth()) {
        leading()
        Spacer(Modifier.width(10.dp))
        Text(
            label,
            modifier = Modifier.weight(1f),
            maxLines = 1,
            // A recent target is a path: its end names the folder.
            overflow = TextOverflow.MiddleEllipsis,
        )
        if (trailing != null) {
            Icon(
                trailing,
                contentDescription = null,
                modifier = Modifier.size(18.dp),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
