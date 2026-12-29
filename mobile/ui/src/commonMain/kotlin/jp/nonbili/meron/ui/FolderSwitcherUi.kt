package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.outlined.NotificationsNone
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.FolderSummary

/**
 * The parent folders the pickers show closed, and how to open or close one.
 * Keys come from [folderCollapseKey].
 */
internal class FolderCollapse(
    val collapsed: Set<String>,
    val toggle: (String) -> Unit,
)

internal val LocalFolderCollapse = compositionLocalOf { FolderCollapse(emptySet()) {} }

/** Names a parent folder of one account (or of the unified view) across pickers. */
internal fun folderCollapseKey(
    accountId: String,
    path: String,
): String = "$accountId\n$path"

/** Open a parent folder the pickers show closed, or close an open one. */
internal fun MeronMobileState.toggleFolderCollapsed(key: String) {
    collapsedFolders = if (key in collapsedFolders) collapsedFolders - key else collapsedFolders + key
    saveAppStringSet(prefs, COLLAPSED_FOLDERS_PREF, collapsedFolders)
}

/**
 * A folder name that doubles as a picker: tapping it lists the other folders of
 * the same account, so the surface showing it (a kanban column, the mail list)
 * can be pointed elsewhere without being torn down and rebuilt.
 */
@Composable
internal fun FolderSwitcher(
    label: String,
    folders: List<FolderSummary>,
    currentFolderId: String,
    onRequestFolders: () -> Unit,
    onSelectFolder: (String) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    /** Folders already shown elsewhere (e.g. another column) and so not offered. */
    takenFolderIds: Set<String> = emptySet(),
    fontSize: TextUnit = 12.sp,
    fontWeight: FontWeight = FontWeight.SemiBold,
    /** Long-pressing a folder that can notify offers this; absent when the list has no such action. */
    onSetFolderNotify: ((FolderSummary, Boolean) -> Unit)? = null,
    /** Drawn before the label inside the tap target, e.g. the account's avatar. */
    leading: (@Composable () -> Unit)? = null,
) {
    var menuOpen by remember { mutableStateOf(false) }
    Box(modifier) {
        Row(
            Modifier
                .clip(RoundedCornerShape(6.dp))
                .clickable(enabled = enabled) {
                    onRequestFolders()
                    menuOpen = true
                }.padding(horizontal = 2.dp, vertical = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (leading != null) {
                leading()
                Spacer(Modifier.width(8.dp))
            }
            Text(
                label,
                fontWeight = fontWeight,
                fontSize = fontSize,
                modifier = Modifier.weight(1f, fill = false),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (enabled) {
                Icon(
                    Icons.Filled.KeyboardArrowDown,
                    contentDescription = tr("kanban.actions.switchFolder"),
                    modifier = Modifier.size(15.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        MeronDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
            if (folders.isEmpty()) {
                DropdownMenuItem(text = { Text(tr("folders.loading")) }, onClick = {}, enabled = false)
            }
            // Nested folders are indented under their parent, the same hierarchy
            // the add-column dialog shows. A parent can be closed to shorten the
            // list; the choice is kept per account.
            val collapse = LocalFolderCollapse.current
            val accountId = folders.firstOrNull()?.accountId.orEmpty()
            val collapsedPaths =
                remember(collapse.collapsed, accountId) {
                    val prefix = folderCollapseKey(accountId, "")
                    collapse.collapsed
                        .filter { it.startsWith(prefix) }
                        .map { it.removePrefix(prefix) }
                        .toSet()
                }
            val tree = remember(folders) { buildFolderTree(folders) }
            val folderRows = remember(tree, collapsedPaths) { flattenFolderTree(tree, collapsed = collapsedPaths) }
            folderRows.forEach { row ->
                // Keyed, and without an early return: a row that changes kind while
                // the menu is open would otherwise shift what later rows remember,
                // and Compose crashes on reading it back.
                key(row.node.path) {
                    val folder = row.node.folder
                    val hasChildren = row.node.children.isNotEmpty()
                    val closed = row.node.path in collapsedPaths
                    val toggle = { collapse.toggle(folderCollapseKey(accountId, row.node.path)) }
                    // A closed parent counts the unread mail it hides.
                    val unread = (folder?.unread ?: 0) + if (closed) nestedUnread(row.node) else 0
                    val current = folder != null && kanbanFolderIdsEqual(folder.name, currentFolderId)
                    val taken =
                        folder != null &&
                            !current &&
                            takenFolderIds.any { kanbanFolderIdsEqual(folder.name, it) }
                    if (folder != null && !taken && !current && onSetFolderNotify != null && folder.isNotifiable()) {
                        NotifiableFolderRow(
                            folder = folder,
                            label = row.node.name.replaceFirstChar { it.uppercase() },
                            unread = unread,
                            expander = if (hasChildren) ({ FolderExpander(closed, toggle) }) else null,
                            modifier = Modifier.padding(start = (row.depth * 14).dp),
                            onSelect = {
                                menuOpen = false
                                onSelectFolder(folder.name)
                            },
                            onSetNotify = { enabled ->
                                menuOpen = false
                                onSetFolderNotify(folder, enabled)
                            },
                        )
                    } else {
                        DropdownMenuItem(
                            modifier = Modifier.padding(start = (row.depth * 14).dp),
                            text = {
                                Text(
                                    row.node.name.replaceFirstChar { it.uppercase() },
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    fontWeight = if (current) FontWeight.SemiBold else FontWeight.Normal,
                                )
                            },
                            leadingIcon = {
                                Icon(
                                    when {
                                        current -> Icons.Filled.Check
                                        folder != null -> folderIcon(folder)
                                        else -> folderIcon(row.node.name)
                                    },
                                    contentDescription = null,
                                    tint =
                                        if (current) {
                                            MaterialTheme.colorScheme.primary
                                        } else {
                                            MaterialTheme.colorScheme.onSurfaceVariant
                                        },
                                )
                            },
                            trailingIcon =
                                if (unread > 0 || hasChildren) {
                                    {
                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                            if (unread > 0) KanbanUnreadBadge(unread)
                                            if (hasChildren) FolderExpander(closed, toggle)
                                        }
                                    }
                                } else {
                                    null
                                },
                            // Structural nodes (no folder of their own) only open and
                            // close what is under them.
                            enabled = (folder != null && !taken && !current) || (folder == null && hasChildren),
                            onClick = {
                                if (folder == null) {
                                    toggle()
                                } else {
                                    menuOpen = false
                                    onSelectFolder(folder.name)
                                }
                            },
                        )
                    }
                }
            }
        }
    }
}

/**
 * A picker row for a folder that can be opted in to notifications: a tap picks
 * it like any other row, a long press offers the switch. Laid out to match
 * [DropdownMenuItem], which has no long-press of its own.
 */
@Composable
private fun NotifiableFolderRow(
    folder: FolderSummary,
    label: String,
    unread: Int,
    expander: (@Composable () -> Unit)?,
    onSelect: () -> Unit,
    onSetNotify: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    var actionsOpen by remember { mutableStateOf(false) }
    Box(modifier) {
        Row(
            Modifier
                .fillMaxWidth()
                .combinedClickable(onClick = onSelect, onLongClick = { actionsOpen = true })
                .sizeIn(minWidth = 112.dp, maxWidth = 280.dp, minHeight = 48.dp)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                folderIcon(folder),
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.width(12.dp))
            Text(
                label,
                modifier = Modifier.weight(1f),
                style = MaterialTheme.typography.labelLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (unread > 0) {
                Spacer(Modifier.width(12.dp))
                KanbanUnreadBadge(unread)
            }
            expander?.invoke()
        }
        MeronDropdownMenu(expanded = actionsOpen, onDismissRequest = { actionsOpen = false }) {
            DropdownMenuItem(
                text = { Text(tr(if (folder.notify) "folders.notify.disable" else "folders.notify.enable")) },
                leadingIcon = {
                    Icon(
                        if (folder.notify) Icons.Filled.NotificationsOff else Icons.Outlined.NotificationsNone,
                        contentDescription = null,
                    )
                },
                onClick = {
                    actionsOpen = false
                    onSetNotify(!folder.notify)
                },
            )
        }
    }
}

/** The chevron that opens or closes a parent folder's row in a picker. */
@Composable
private fun FolderExpander(
    closed: Boolean,
    onToggle: () -> Unit,
) {
    IconButton(onClick = onToggle, modifier = Modifier.size(32.dp)) {
        Icon(
            if (closed) Icons.AutoMirrored.Filled.KeyboardArrowRight else Icons.Filled.KeyboardArrowDown,
            contentDescription = tr(if (closed) "folders.expand" else "folders.collapse"),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
