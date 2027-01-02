package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.accountSummaryIsRss

/** The view being edited, or a new one still to be named. */
internal data class CustomViewEditor(
    val view: CustomView,
    val isNew: Boolean,
)

@Composable
internal fun CustomViewDialogs(state: MeronMobileState) {
    with(state) {
        customViewEditor?.let { editor ->
            ListUnarchivedChats(chats)
            CustomViewDialog(
                editor = editor,
                accounts = coreAccounts.filterNot(::accountSummaryIsRss),
                foldersByAccount = foldersByAccount,
                chats = chats,
                saving = customViewSaving,
                error = customViewError,
                onSave = ::saveCustomView,
                onDismiss = { if (!customViewSaving) customViewEditor = null },
            )
        }
        pendingDeleteView?.let { view ->
            MeronAlertDialog(
                onDismissRequest = { pendingDeleteView = null },
                title = { Text(tr("views.deleteTitle")) },
                text = { Text(tr("views.deleteMessage", mapOf("name" to view.name))) },
                confirmButton = {
                    TextButton(
                        onClick = {
                            pendingDeleteView = null
                            deleteCustomView(view)
                        },
                    ) {
                        Text(tr("buttons.delete"), color = MaterialTheme.colorScheme.error)
                    }
                },
                dismissButton = {
                    TextButton(onClick = { pendingDeleteView = null }) { Text(tr("buttons.cancel")) }
                },
            )
        }
    }
}

/**
 * The folders to offer for [account]: its own, and any the view already has
 * that the list on hand lacks. That list can be out of date, so those are shown
 * to untick rather than dropped.
 */
internal fun customViewFolderChoices(
    account: AccountSummary,
    folders: List<FolderSummary>,
    view: CustomView,
): List<FolderSummary> {
    val missing =
        view.folders.filter { picked ->
            picked.accountId == account.id && folders.none { kanbanFolderIdsEqual(it.name, picked.folderId) }
        }
    return (folders + missing.map { FolderSummary(account.id, it.folderId, 0) })
        .ifEmpty { listOf(FolderSummary(account.id, INBOX_FOLDER, 0)) }
        .distinctBy { customViewFolderKey(CustomViewFolder(account.id, it.name)) }
}

/** Whether the view lists messages or people. */
@Composable
private fun ListsChoice(
    people: Boolean,
    onChange: (Boolean) -> Unit,
) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        listOf(false to "settings.sections.messages", true to "views.people").forEachIndexed { index, (value, label) ->
            SegmentedButton(
                selected = people == value,
                onClick = { onChange(value) },
                shape = SegmentedButtonDefaults.itemShape(index, 2),
                label = { Text(tr(label), maxLines = 1, overflow = TextOverflow.Ellipsis) },
            )
        }
    }
}

@Composable
private fun PeopleOptionRow(
    title: String,
    hint: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().toggleable(value = checked, role = Role.Switch, onValueChange = onChange),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurface)
            Text(hint, fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = null, colors = settingsSwitchColors())
    }
}

@Composable
private fun CustomViewDialog(
    editor: CustomViewEditor,
    accounts: List<AccountSummary>,
    foldersByAccount: Map<String, List<FolderSummary>>,
    chats: ChatsState,
    saving: Boolean,
    error: String,
    onSave: (CustomView) -> Unit,
    onDismiss: () -> Unit,
) {
    val view = editor.view
    val defaultName = tr("views.defaultName")
    var name by remember(view.id) { mutableStateOf(if (editor.isNew && view.name.isBlank()) defaultName else view.name) }
    var query by remember(view.id) { mutableStateOf(view.query) }
    var people by remember(view.id) { mutableStateOf(view.listsPeople) }
    var apart by remember(view.id) { mutableStateOf(view.keepsAccountsApart) }
    var automated by remember(view.id) { mutableStateOf(INCLUDE_AUTOMATED in view.include) }
    var newsletters by remember(view.id) { mutableStateOf(INCLUDE_NEWSLETTERS in view.include) }
    // What was typed is kept while people are listed, for changing one's mind.
    val search = if (people) "" else query
    // Keeps the view's order, with new folders after. Folders of accounts this
    // device does not have get no row, and stay in the view.
    val selected =
        remember(view.id) {
            mutableStateMapOf<String, CustomViewFolder>().apply { view.folders.forEach { put(customViewFolderKey(it), it) } }
        }
    val collapsed = remember(view.id) { mutableStateMapOf<String, Boolean>() }
    val listState = rememberLazyListState()
    // The options come in above the first row, which the list would stay at.
    LaunchedEffect(people) { listState.scrollToItem(0) }
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr(if (editor.isNew) "views.add" else "views.edit")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(tr("views.name")) },
                    singleLine = true,
                    keyboardOptions = nativeTextKeyboardOptions,
                    modifier = Modifier.fillMaxWidth(),
                )
                ListsChoice(people) { people = it }
                if (!people) {
                    OutlinedTextField(
                        value = query,
                        onValueChange = { query = it },
                        label = { Text(tr("views.query")) },
                        placeholder = { Text(tr("views.queryPlaceholder")) },
                        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
                        singleLine = true,
                        keyboardOptions = nativeTextKeyboardOptions,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (error.isNotBlank()) {
                    Text(error, fontSize = 12.sp, color = MaterialTheme.colorScheme.error)
                }
                LazyColumn(
                    Modifier.weight(1f, fill = false).heightIn(max = 400.dp).appScrollbar(listState),
                    state = listState,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    // The options scroll with the folders, to leave those room.
                    if (people) {
                        if (view.keepsAccountsApart || accounts.size > 1) {
                            item(key = "option:apart") {
                                PeopleOptionRow(tr("views.separateAccounts"), tr("views.separateAccountsHint"), apart) { apart = it }
                            }
                        }
                        item(key = "option:automated") {
                            PeopleOptionRow(tr("views.includeAutomated"), tr("views.includeAutomatedHint"), automated) { automated = it }
                        }
                        item(key = "option:newsletters") {
                            PeopleOptionRow(tr("views.includeNewsletters"), tr("views.includeNewslettersHint"), newsletters) { newsletters = it }
                        }
                    }
                    item(key = "hint") {
                        Text(
                            tr(
                                when {
                                    people -> "views.peopleFoldersHint"
                                    search.isBlank() -> "views.foldersHint"
                                    else -> "views.searchFoldersHint"
                                },
                            ),
                            fontSize = 12.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    accounts.forEach { account ->
                        item(key = account.id) {
                            AccountHeaderDialogRow(
                                account = account,
                                collapsed = collapsed[account.id] == true,
                                onClick = { collapsed[account.id] = collapsed[account.id] != true },
                            )
                        }
                        if (collapsed[account.id] == true) return@forEach
                        val choices = customViewFolderChoices(account, foldersByAccount[account.id].orEmpty(), view)
                        itemsIndexed(
                            flattenFolderTree(buildFolderTree(choices)),
                            key = { index, row -> "${account.id}\n$index\n${row.node.folder?.name ?: row.node.name}" },
                        ) { _, row ->
                            val folder = row.node.folder
                            val target = folder?.let { CustomViewFolder(account.id, it.name) }
                            val key = target?.let(::customViewFolderKey)
                            SidebarLikeDialogRow(
                                selected = key != null && key in selected,
                                title = row.node.name.replaceFirstChar { it.uppercase() },
                                subtitle = null,
                                onClick = {
                                    if (key != null && selected.remove(key) == null) selected[key] = target
                                },
                                indent = 24.dp + (row.depth * 16).dp,
                                // A parent that is no folder itself is a label only.
                                enabled = target != null,
                                leadingIcon = if (folder != null) folderIcon(folder) else folderIcon(row.node.name),
                            )
                        }
                    }
                    // A saved search is one of mail.
                    if (search.isBlank()) {
                        chats.accounts.forEach { account ->
                            val source = chatSourceAccount(account.id)
                            chatSourceRows(
                                chats = chats,
                                account = account,
                                single = if (chats.archived) emptyList() else chats.list.orEmpty().filter { it.accountId == account.id },
                                // Every chat is listed, so only opened where some are picked.
                                collapsed = collapsed[source] ?: view.folders.none { it.accountId == source },
                                onCollapse = { collapsed[source] = it },
                                isSelected = { customViewFolderKey(CustomViewFolder(source, it)) in selected },
                                onToggle = { folderId ->
                                    val target = CustomViewFolder(source, folderId)
                                    val key = customViewFolderKey(target)
                                    if (selected.remove(key) == null) selected[key] = target
                                },
                            )
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = !saving && name.isNotBlank() && selected.isNotEmpty(),
                onClick = {
                    val kept = view.folders.map(::customViewFolderKey).filter { it in selected }
                    val picked = (kept + selected.keys).distinct().map { selected.getValue(it) }
                    onSave(
                        view.copy(
                            name = name,
                            folders = picked,
                            query = search,
                            groupBy = editedGroupBy(view.groupBy, people, apart),
                            include = editedInclude(view.include, mapOf(INCLUDE_AUTOMATED to automated, INCLUDE_NEWSLETTERS to newsletters)),
                        ),
                    )
                },
            ) {
                Text(tr("buttons.done"))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !saving) { Text(tr("buttons.cancel")) }
        },
    )
}
