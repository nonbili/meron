package jp.nonbili.meron.ui

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.automirrored.filled.DriveFileMove
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Group
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatAccount
import jp.nonbili.meron.shared.protocol.ChatFolder
import jp.nonbili.meron.shared.protocol.Correspondent

// Chats in a place made for mail folders, a Kanban column or a smart folder:
// the account is named `chat:<id>`, and the folder is all of its chats, a space
// or a single chat. Boards and smart folders are shared with desktop, whose
// lib/chatSources.ts names them the same.

private const val CHAT_SOURCE_PREFIX = "chat:"
internal const val ALL_CHATS_SOURCE = "all"
private const val SPACE_SOURCE_PREFIX = "space-"
private const val ONE_CHAT_SOURCE_PREFIX = "chat-"

internal fun chatSourceAccount(accountId: String): String = CHAT_SOURCE_PREFIX + accountId

internal fun isChatSource(accountId: String): Boolean = accountId.startsWith(CHAT_SOURCE_PREFIX)

/** The chat account a source is of, or "" for one of mail. */
internal fun chatAccountOf(accountId: String): String = if (isChatSource(accountId)) accountId.removePrefix(CHAT_SOURCE_PREFIX) else ""

internal fun spaceSource(folder: ChatFolder): String = "$SPACE_SOURCE_PREFIX${folder.id}"

internal fun oneChatSource(chat: Chat): String = "$ONE_CHAT_SOURCE_PREFIX${chat.id}"

/** What a source lists, in the order of [chats]. */
internal fun chatsIn(
    accountId: String,
    folderId: String,
    chats: List<Chat>,
    folders: List<ChatFolder>,
): List<Chat> {
    if (!isChatSource(accountId)) return emptyList()
    val account = chatAccountOf(accountId)
    val own = chats.filter { it.accountId == account }
    if (folderId == ALL_CHATS_SOURCE) return own
    if (folderId.startsWith(ONE_CHAT_SOURCE_PREFIX)) return own.filter { oneChatSource(it) == folderId }
    val space = folders.firstOrNull { it.accountId == account && spaceSource(it) == folderId } ?: return emptyList()
    return own.filter { it.id in space.chatIds }
}

/** The chats of all [sources], given as account and folder; each only once. */
internal fun ChatsState.listedIn(sources: List<Pair<String, String>>): List<Chat> {
    // Only the archived ones are known while those are shown.
    if (archived) return emptyList()
    val known = list.orEmpty()
    return sources.flatMap { (accountId, folderId) -> chatsIn(accountId, folderId, known, folders) }.distinctBy { it.ref }
}

/** The chats a smart folder lists. A saved search is one of mail. */
internal fun ChatsState.listedIn(view: CustomView?): List<Chat> = if (view == null || view.isSavedSearch) emptyList() else listedIn(view.folders.map { it.accountId to it.folderId })

/** Whether a chat stays when a list is narrowed: chats have no stars, and none
 *  says whether it has attachments. */
internal fun chatPassesFilter(
    chat: Chat,
    filter: FilterMode,
    attachmentsOnly: Boolean,
): Boolean =
    !attachmentsOnly &&
        when (filter) {
            FilterMode.All -> true
            FilterMode.Unread -> chat.unread > 0 || chat.invited
            FilterMode.Starred -> false
        }

/** A row of a list that has both mail and chats. */
internal sealed interface MixedRow {
    val key: String

    data class Mail(
        val thread: ThreadSummary,
    ) : MixedRow {
        override val key get() = thread.id
    }

    data class OfPerson(
        val person: Correspondent,
    ) : MixedRow {
        override val key get() = "person:${person.rowKey}"
    }

    data class OfChat(
        val chat: Chat,
    ) : MixedRow {
        override val key get() = "$CHAT_SOURCE_PREFIX${chat.accountId}:${chat.id}"
    }
}

/** Mail and chats as one list, newest first; the mail is in that order already.
 *  With more mail to load, chats older than what is here wait for it. */
internal fun mixChats(
    threads: List<ThreadSummary>,
    chats: List<Chat>,
    hasMore: Boolean,
): List<MixedRow> = mixByDate(threads.map { it.dateEpochSeconds to MixedRow.Mail(it) }, chats, hasMore)

/** The same for people, each by the last mail with them. */
internal fun mixPeople(
    people: List<Correspondent>,
    chats: List<Chat>,
    hasMore: Boolean,
): List<MixedRow> = mixByDate(people.map { it.date to MixedRow.OfPerson(it) }, chats, hasMore)

private fun mixByDate(
    dated: List<Pair<Long, MixedRow>>,
    chats: List<Chat>,
    hasMore: Boolean,
): List<MixedRow> {
    val left = ArrayDeque(chats.sortedByDescending { it.lastDate })
    return buildList {
        for ((date, row) in dated) {
            while (left.isNotEmpty() && left.first().lastDate / 1000 >= date) add(MixedRow.OfChat(left.removeFirst()))
            add(row)
        }
        if (!hasMore || dated.isEmpty()) left.forEach { add(MixedRow.OfChat(it)) }
    }
}

/** The app's chats, for what names or lists them among mail. */
internal val LocalChats = staticCompositionLocalOf<ChatsState?> { null }

/** Show the chats that aren't archived, where the list was left at those that are. */
@Composable
internal fun ListUnarchivedChats(chats: ChatsState) {
    LaunchedEffect(chats.archived) { if (chats.archived) chats.showArchived(false) }
}

/** A chat account by its service and name. */
internal fun chatAccountLabel(account: ChatAccount): String = "${serviceName(account.service)} · ${account.name}"

/** What a source of chats is called: a space, or the account it is all of,
 *  whose service the mark on its avatar tells. */
@Composable
internal fun chatSourceTitle(
    accountId: String,
    folderId: String,
): String {
    val chats = LocalChats.current
    val id = chatAccountOf(accountId)
    val space = chats?.folders?.firstOrNull { it.accountId == id && spaceSource(it) == folderId }
    return space?.title?.ifBlank { null } ?: chats?.account(id)?.name ?: chatText("title")
}

/** Whose folder, or whose chats, a column lists. */
@Composable
internal fun ColumnAvatar(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
    size: Dp,
) {
    if (!isChatSource(column.accountId)) {
        AccountBadgeAvatar(columnAvatarLabel(column, accounts), columnAvatarUrl(column, accounts), size, columnAvatarFallbackIcon(column, accounts))
        return
    }
    val account = LocalChats.current?.account(chatAccountOf(column.accountId))
    if (account == null) {
        Icon(Icons.AutoMirrored.Filled.Chat, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(size))
    } else {
        // The title leaves the service to the avatar, which so has to say it.
        Box(Modifier.clearAndSetSemantics { contentDescription = serviceName(account.service) }) {
            ServiceBadgedAvatar(account, size, badge = size / 2)
        }
    }
}

/** Open a chat from a board or a smart folder, where leaving it goes back to. */
internal fun MeronMobileState.openChatFromHere(chat: ChatRef) {
    chatOpenedFrom = screen
    chats.open(chat)
    screen = Screen.Chats
}

/** The dialogs of chats listed outside of the Chats screen. */
@Composable
internal fun ListedChatDialogs(
    state: MeronMobileState,
    dialog: ChatDialog?,
    show: (ChatDialog?) -> Unit,
) {
    val chats = state.chats
    // Writing to a member opens the chat with them, which only that screen shows.
    // One may have been left open there before; the dialog closes as it opens
    // another, so what was open can't be told from the dialog.
    val before = remember { chats.timeline }
    LaunchedEffect(chats.timeline) {
        val opened = chats.timeline
        if (opened != null && opened !== before && state.screen != Screen.Chats) {
            state.chatOpenedFrom = state.screen
            state.screen = Screen.Chats
        }
    }
    ChatDialogs(state, dialog, show)
}

/** A board column of an account's chats, or a space's. */
@Composable
internal fun ChatColumn(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
    filter: FilterMode,
    attachmentsOnly: Boolean,
    /** The board's search where it reaches this column, or empty. */
    search: String,
    width: Dp,
    onOpen: (ChatRef) -> Unit,
    onDialog: (ChatDialog) -> Unit,
    onSearch: () -> Unit,
    onMinimize: () -> Unit,
    onRemove: () -> Unit,
    /** The boards the column can move to. */
    otherBoards: List<KanbanBoardSpec>,
    onMoveToBoard: (String) -> Unit,
    onMoveLeft: () -> Unit,
    onMoveRight: () -> Unit,
    modifier: Modifier = Modifier,
    headerModifier: Modifier = Modifier,
) {
    val chats = LocalChats.current ?: return
    val listed = chats.listedIn(listOf(column.accountId to column.folderId))
    val words = search.trim()
    val shown =
        listed
            .filter { chatPassesFilter(it, filter, attachmentsOnly) }
            .map { it to chats.titleOf(it) }
            .filter { (_, title) -> title.contains(words, ignoreCase = true) }
    Card(
        modifier =
            modifier
                .width(width)
                .fillMaxSize()
                .border(1.dp, MaterialTheme.colorScheme.outlineVariant, KanbanColumnShape),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        shape = KanbanColumnShape,
    ) {
        ChatColumnHeader(
            column = column,
            accounts = accounts,
            unread = listed.sumOf { it.news },
            onSearch = onSearch,
            onMinimize = onMinimize,
            onRemove = onRemove,
            otherBoards = otherBoards,
            onMoveToBoard = onMoveToBoard,
            modifier = headerModifier.columnMoveActions(onMoveLeft, onMoveRight),
        )
        HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
        if (shown.isEmpty()) {
            ChatsNote(
                when {
                    listed.isEmpty() && (chats.list == null || chats.archived) -> chats.loadError.ifEmpty { chatText("loading") }
                    listed.isEmpty() -> chatText(if (chats.account(chatAccountOf(column.accountId)) == null) "accountGone" else "empty")
                    words.isNotEmpty() || attachmentsOnly -> chatText("noResults")
                    filter == FilterMode.Starred -> tr("kanban.emptyStarredColumn")
                    else -> tr("kanban.emptyUnreadColumn")
                },
            )
            return@Card
        }
        val listState = rememberLazyListState()
        LazyColumn(
            Modifier.fillMaxSize().appScrollbar(listState),
            state = listState,
            // The last rows clear the compose button as well as the bar.
            contentPadding = PaddingValues(bottom = 88.dp + navigationBarInset()),
        ) {
            items(shown, key = { (chat, _) -> "${chat.accountId}:${chat.id}" }) { (chat, title) ->
                ChatRow(chats, chat, title, showsAccount = false, onDialog = onDialog, onOpen = { onOpen(chat.ref) })
                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f))
            }
        }
    }
}

@Composable
private fun ChatColumnHeader(
    column: KanbanColumnSpec,
    accounts: List<AccountSummary>,
    unread: Long,
    onSearch: () -> Unit,
    onMinimize: () -> Unit,
    onRemove: () -> Unit,
    /** The boards the column can move to. */
    otherBoards: List<KanbanBoardSpec>,
    onMoveToBoard: (String) -> Unit,
    modifier: Modifier,
) {
    var menuOpen by remember { mutableStateOf(false) }
    var boardsOpen by remember { mutableStateOf(false) }
    Row(
        modifier.fillMaxWidth().height(48.dp).padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        ColumnAvatar(column, accounts, 26.dp)
        Row(
            Modifier.weight(1f),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                chatSourceTitle(column.accountId, column.folderId),
                fontSize = 14.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (unread > 0) KanbanUnreadBadge(unread.toInt())
        }
        IconButton(onClick = onMinimize, modifier = Modifier.size(34.dp)) {
            Icon(Icons.Filled.Remove, contentDescription = tr("kanban.actions.minimizeColumn"), modifier = Modifier.size(18.dp))
        }
        Box {
            IconButton(onClick = { menuOpen = true }, modifier = Modifier.size(34.dp)) {
                Icon(Icons.Filled.MoreVert, contentDescription = tr("kanban.actions.columnActions"), modifier = Modifier.size(18.dp))
            }
            MeronDropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                DropdownMenuItem(
                    text = { Text(tr("kanban.actions.searchColumn")) },
                    leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        onSearch()
                    },
                )
                if (otherBoards.isNotEmpty()) {
                    DropdownMenuItem(text = { Text(tr("threads.actions.moveTo")) }, leadingIcon = {
                        Icon(Icons.AutoMirrored.Filled.DriveFileMove, contentDescription = null)
                    }, onClick = {
                        menuOpen = false
                        boardsOpen = true
                    })
                }
                DropdownMenuItem(
                    text = { Text(tr("kanban.actions.hideColumn")) },
                    leadingIcon = { Icon(Icons.Filled.VisibilityOff, contentDescription = null) },
                    onClick = {
                        menuOpen = false
                        onRemove()
                    },
                )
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
}

/** What can be picked of an account in the folder pickers: all of its chats, its
 *  spaces, and [single], those that can be picked on their own. */
internal fun LazyListScope.chatSourceRows(
    chats: ChatsState,
    account: ChatAccount,
    single: List<Chat>,
    collapsed: Boolean,
    onCollapse: (Boolean) -> Unit,
    isSelected: (folderId: String) -> Boolean,
    onToggle: (folderId: String) -> Unit,
) {
    val source = chatSourceAccount(account.id)
    item(key = source) {
        AccountHeaderDialogRow(chatAccountLabel(account), collapsed, onClick = { onCollapse(!collapsed) }) {
            ServiceBadgedAvatar(account, 22.dp, badge = 11.dp)
        }
    }
    if (collapsed) return
    item(key = "$source\n$ALL_CHATS_SOURCE") {
        ChatSourceRow(chatText("allChats"), Icons.AutoMirrored.Filled.Chat, isSelected(ALL_CHATS_SOURCE)) { onToggle(ALL_CHATS_SOURCE) }
    }
    items(chats.folders.filter { it.accountId == account.id }, key = { "$source\n${spaceSource(it)}" }) { folder ->
        ChatSourceRow(folder.title, Icons.Outlined.FolderOpen, isSelected(spaceSource(folder))) { onToggle(spaceSource(folder)) }
    }
    items(single, key = { "$source\n${oneChatSource(it)}" }) { chat ->
        val icon = if (chat.kind == "direct") Icons.Outlined.Person else Icons.Outlined.Group
        ChatSourceRow(chats.titleOf(chat), icon, isSelected(oneChatSource(chat))) { onToggle(oneChatSource(chat)) }
    }
}

@Composable
private fun ChatSourceRow(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    onClick: () -> Unit,
) = SidebarLikeDialogRow(selected = selected, title = title, subtitle = null, onClick = onClick, leadingIcon = icon, indent = 24.dp)
