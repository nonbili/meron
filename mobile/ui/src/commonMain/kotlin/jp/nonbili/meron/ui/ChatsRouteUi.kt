package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.filled.AlternateEmail
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.DrawerState
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatAccount
import jp.nonbili.meron.shared.protocol.ChatFolder
import jp.nonbili.meron.shared.protocol.ChatHit
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal val ChatFolder.ref get() = ChatRef(accountId, id)

/** What an unread badge says of a chat. */
private val Chat.badge get() = if (invited) 1 else unread

private const val SERVER_RETRY_MS = 30_000L

/** Asks a server what it offers, and reads the chats once there may be any;
 *  from then on the core's events do (CoreEventSubscription). */
@Composable
internal fun ChatLoading(state: MeronMobileState) {
    val remote = state.core.remote
    LaunchedEffect(state.core, state.coreLoaded) {
        state.serverChatsOffered = false
        state.mailServersFixed = false
        if (!state.coreLoaded || remote == null) return@LaunchedEffect
        while (true) {
            val offered = withContext(ioDispatcher) { remote.offersChat() }
            if (offered != null) {
                state.serverChatsOffered = offered
                state.mailServersFixed = remote.mailServersFixed() == true
                break
            }
            delay(SERVER_RETRY_MS)
        }
    }
    DisposableEffect(remote) {
        val read: (suspend (String) -> ByteArray?)? = remote?.let { { key -> it.media(key) } }
        serverChatFiles = read
        onDispose { if (serverChatFiles === read) serverChatFiles = null }
    }
    val available = state.coreLoaded && state.chatsAvailable
    LaunchedEffect(state.core, available) { if (available) state.chats.reload() }
}

/** Open the settings at the chat accounts. */
internal fun MeronMobileState.openChatAccountSettings() {
    chatAccountsSettingsTarget = true
    previousTopScreen = screen
    screen = Screen.Settings
}

/** The Chats route: the list, or the chat opened from it. */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun ChatsRouteContent(
    state: MeronMobileState,
    drawerState: DrawerState,
    drawerFolders: List<FolderSummary>,
) {
    val chats = state.chats
    // Kept here, so that coming back from a chat finds the list where it was.
    val listState = rememberLazyListState()
    var typed by rememberSaveable { mutableStateOf<String?>(null) }
    var dialog by remember { mutableStateOf<ChatDialog?>(null) }
    val open = chats.timeline
    val openedFrom = state.chatOpenedFrom
    // However the chat was left, it goes back to where it was opened.
    LaunchedEffect(open == null, openedFrom) {
        if (open == null && openedFrom != null && state.screen == Screen.Chats) state.screen = openedFrom
    }
    DisposableEffect(Unit) {
        onDispose { if (chats.timeline == null) state.chatOpenedFrom = null }
    }
    if (open == null && openedFrom != null) {
        // On the way back: the list of chats isn't what was left.
        Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background))
    } else if (open != null) {
        BackHandler { chats.back() }
        ChatScreen(state, open, onDialog = { dialog = it })
    } else {
        ModalNavigationDrawer(
            drawerState = drawerState,
            drawerContent = { ViewsDrawer(state, drawerState, drawerFolders) },
        ) {
            ChatsScreen(
                state = state,
                listState = listState,
                typed = typed,
                onType = { typed = it },
                onOpenDrawer = { state.scope.launch { drawerState.open() } },
                onDialog = { dialog = it },
            )
        }
    }
    ChatDialogs(state, dialog) { dialog = it }
    if (dialog == null && state.offersLivePush) LivePushDialog(state)
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalComposeUiApi::class)
@Composable
private fun ChatsScreen(
    state: MeronMobileState,
    listState: LazyListState,
    typed: String?,
    onType: (String?) -> Unit,
    onOpenDrawer: () -> Unit,
    onDialog: (ChatDialog) -> Unit,
) {
    val chats = state.chats
    val scrolled by remember { derivedStateOf { listState.canScrollBackward } }
    val nested = typed != null || chats.requests || chats.archived
    val leaveNested = {
        when {
            typed != null -> onType(null)
            chats.requests -> chats.requests = false
            else -> chats.showArchived(false)
        }
    }
    BackHandler(enabled = nested) { leaveNested() }
    val here = chats.listedAccount?.let { listOf(it) } ?: chats.accounts
    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        snackbarHost = { SnackbarHost(state.snackbarHost) },
        floatingActionButton = {
            if (!nested && here.any { it.canJoin && !it.paused }) {
                FloatingActionButton(onClick = { onDialog(ChatDialog.Join) }) {
                    Icon(Icons.Filled.Edit, contentDescription = chatText("joinChat"))
                }
            }
        },
        topBar = {
            TopAppBar(
                colors = canvasAppBarColors(scrolled),
                title = {
                    if (typed != null) {
                        val focus = remember { FocusRequester() }
                        LaunchedEffect(Unit) { focus.requestFocus() }
                        HeaderSearchField(
                            search = typed,
                            placeholder = chatText("search"),
                            onSearchChange = onType,
                            onSearchSubmit = {},
                            onOpenOptions = null,
                            focusRequester = focus,
                        )
                    } else {
                        ChatsTitle(chats)
                    }
                },
                navigationIcon = {
                    if (nested) {
                        IconButton(onClick = leaveNested) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = chatText("back"))
                        }
                    } else {
                        IconButton(onClick = onOpenDrawer) {
                            Icon(Icons.Filled.Menu, contentDescription = tr("mobile.actions.openNavigation"))
                        }
                    }
                },
                actions = {
                    if (!chats.requests && typed == null) {
                        IconButton(onClick = { onType("") }) {
                            Icon(Icons.Filled.Search, contentDescription = chatText("search"))
                        }
                        if (!chats.archived) ChatsMenu(chats, onOpenAccounts = state::openChatAccountSettings)
                    }
                },
            )
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding.withoutBottom())) {
            ChatAccountNotes(here, onDialog)
            ChatsBody(chats, listState, typed?.trim().orEmpty(), onDialog)
        }
    }
}

/** What is listed; a tap picks another account. */
@Composable
private fun ChatsTitle(chats: ChatsState) {
    var choosing by remember { mutableStateOf(false) }
    val title =
        when {
            chats.requests -> chatText("requests")
            chats.archived -> chatText("archived")
            else -> chats.listedAccount?.name ?: chatText("title")
        }
    val canChoose = chats.accounts.size > 1 && !chats.requests && !chats.archived
    Box {
        Row(
            Modifier.combinedClickable(enabled = canChoose, onClick = { choosing = true }),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, fontSize = 18.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (canChoose) Icon(Icons.Filled.ArrowDropDown, contentDescription = null)
        }
        MeronDropdownMenu(expanded = choosing, onDismissRequest = { choosing = false }) {
            DropdownMenuItem(
                text = { Text(chatText("title")) },
                trailingIcon = { if (chats.account.isEmpty()) Icon(Icons.Filled.Check, contentDescription = null) },
                onClick = {
                    choosing = false
                    chats.showAccount("")
                },
            )
            chats.accounts.forEach { account ->
                DropdownMenuItem(
                    text = { Text(account.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    leadingIcon = { ServiceIcon(account.service, 20.dp) },
                    trailingIcon = { if (chats.account == account.id) Icon(Icons.Filled.Check, contentDescription = null) },
                    onClick = {
                        choosing = false
                        chats.showAccount(account.id)
                    },
                )
            }
        }
    }
}

@Composable
private fun ChatsMenu(
    chats: ChatsState,
    onOpenAccounts: () -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Filled.MoreVert, contentDescription = chatText("more")) }
        MeronDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            DropdownMenuItem(
                text = { Text(chatText("archived")) },
                onClick = {
                    open = false
                    chats.showArchived(true)
                },
            )
            DropdownMenuItem(
                text = { Text(chatText("accounts")) },
                onClick = {
                    open = false
                    onOpenAccounts()
                },
            )
        }
    }
}

/** What is wrong with the accounts, and whose device waits to be verified. */
@Composable
private fun ChatAccountNotes(
    accounts: List<ChatAccount>,
    onDialog: (ChatDialog) -> Unit,
) {
    accounts.forEach { account ->
        if (account.trust == "asked") {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    chatText("verifyAsked", "name" to account.name),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = { onDialog(ChatDialog.Verify(account.id)) }) { Text(chatText("compare")) }
            }
        }
        if (account.problem.isNotEmpty()) {
            val problem = if (account.signedOut) chatText("signedOut") else account.problem
            Text(
                "${serviceName(account.service)} (${account.name}): $problem",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            )
        }
    }
}

@Composable
private fun ChatsBody(
    chats: ChatsState,
    listState: LazyListState,
    query: String,
    onDialog: (ChatDialog) -> Unit,
) {
    val account = chats.listedAccount
    val all = chats.list?.filter { account == null || it.accountId == account.id }
    // Those with something to show.
    val folders = chats.folders.filter { folder -> all.orEmpty().any { folder.has(it.ref) } }
    val folder = folders.firstOrNull { it.ref == chats.folder }
    val waiting = if (chats.archived) emptyList() else all.orEmpty().filter { it.waiting }
    // Once all are answered, a later one mustn't bring their list back.
    LaunchedEffect(all != null && waiting.isEmpty()) {
        if (all != null && waiting.isEmpty()) chats.requests = false
    }
    val requests = chats.requests && waiting.isNotEmpty()
    val listed = if (requests) waiting else all?.filter { folder == null || folder.has(it.ref) }
    if (!requests && folders.isNotEmpty()) FolderChips(chats, folders, folder)
    val hits = rememberHits(chats, query, account?.id.orEmpty())
    if (listed == null) {
        ChatsNote(chats.loadError.ifEmpty { chatText("loading") })
        return
    }
    if (chats.accounts.isEmpty()) {
        ChatsNote(chatText("noAccounts"))
        return
    }
    val titles = listed.associate { it.ref to chats.titleOf(it) }
    // A search finds them by name, and a space lists its own.
    val collapsed = !requests && query.isEmpty() && folder == null && waiting.isNotEmpty()
    val shown =
        listed.filter { chat ->
            if (query.isEmpty()) !(collapsed && chat.waiting) else query.lowercase() in titles[chat.ref].orEmpty().lowercase()
        }
    // An account signed out of takes its messages along.
    val messages = hits.hits.filter { chats.account(it.accountId) != null && (folder == null || folder.has(ChatRef(it.accountId, it.chatId))) }
    if (query.isEmpty() && listed.isEmpty()) {
        ChatsNote(chatText(if (chats.archived) "emptyArchived" else "empty"))
        return
    }
    LazyColumn(
        Modifier.fillMaxSize().appScrollbar(listState),
        state = listState,
        // The last row clears the button that floats over it.
        contentPadding = PaddingValues(bottom = navigationBarInset() + 88.dp),
    ) {
        if (collapsed) item(key = "requests") { RequestsRow(chats, waiting) }
        items(shown, key = { "${it.accountId}:${it.id}" }) { chat ->
            ChatRow(chats, chat, titles[chat.ref].orEmpty(), showsAccount = account == null, onDialog = onDialog)
        }
        if (messages.isNotEmpty()) {
            item(key = "messages") {
                Text(
                    chatText("messages"),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp),
                )
            }
            items(messages, key = { "hit:${it.accountId}:${it.messageId}" }) { HitRow(chats, it) }
        }
        if (query.isNotEmpty() && hits.query == query && shown.isEmpty() && messages.isEmpty()) {
            item(key = "none") { ChatsNote(hits.error.ifEmpty { chatText("noResults") }) }
        }
    }
}

private fun ChatFolder.has(chat: ChatRef) = accountId == chat.accountId && chat.id in chatIds

@Composable
internal fun ChatsNote(text: String) {
    Text(
        text,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth().padding(32.dp),
    )
}

@Composable
private fun FolderChips(
    chats: ChatsState,
    folders: List<ChatFolder>,
    picked: ChatFolder?,
) {
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        FilterChip(selected = picked == null, onClick = { chats.folder = null }, label = { Text(chatText("allChats")) })
        folders.forEach { folder ->
            FilterChip(
                selected = folder === picked,
                onClick = { chats.folder = folder.ref },
                label = { Text(folder.title, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 160.dp)) },
            )
        }
    }
}

@Composable
private fun UnreadBadge(
    count: Long,
    quiet: Boolean = false,
) {
    val label = chatText("unread", "count" to count)
    Box(
        Modifier
            .height(20.dp)
            .widthIn(min = 20.dp)
            .clip(CircleShape)
            .background(if (quiet) MaterialTheme.colorScheme.outline else MaterialTheme.colorScheme.primary)
            .padding(horizontal = 6.dp)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            if (count > 999) "999+" else count.toString(),
            color = if (quiet) MaterialTheme.colorScheme.surface else MaterialTheme.colorScheme.onPrimary,
            fontSize = 11.sp,
            lineHeight = 11.sp,
            fontWeight = FontWeight.SemiBold,
        )
    }
}

/** Stands for all the chats that wait for an answer, and opens their list. */
@Composable
private fun RequestsRow(
    chats: ChatsState,
    waiting: List<Chat>,
) {
    val count = waiting.sumOf { it.news }
    val names = waiting.map { chats.titleOf(it) }
    Row(
        Modifier.fillMaxWidth().combinedClickable(onClick = { chats.requests = true }).padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            Modifier.size(46.dp).clip(CircleShape).background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Icon(Icons.Filled.PersonAdd, contentDescription = null, tint = MaterialTheme.colorScheme.onPrimaryContainer)
        }
        Column(Modifier.weight(1f)) {
            Text(chatText("requests"), fontWeight = if (count > 0) FontWeight.SemiBold else FontWeight.Medium)
            Text(
                names.joinToString(", "),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (count > 0) UnreadBadge(count)
    }
}

@Composable
internal fun ChatRow(
    chats: ChatsState,
    chat: Chat,
    title: String,
    /** Whether chats of several accounts are listed together. */
    showsAccount: Boolean,
    onDialog: (ChatDialog) -> Unit,
    onOpen: () -> Unit = { chats.open(chat.ref) },
) {
    var menu by remember { mutableStateOf(false) }
    val typing = chats.typing[chat.ref]
    val failed = chat.lastMessage?.state == "failed"
    val unsent = chats.unsent(chat)
    val actions = chatActions(chats, chat, onDialog)
    Box {
        Row(
            Modifier
                .fillMaxWidth()
                .combinedClickable(onClick = onOpen, onLongClick = { menu = actions.isNotEmpty() })
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box {
                ChatAvatar(chat, chats.account(chat.accountId)?.service.orEmpty(), title, 46.dp)
                if (showsAccount) {
                    Box(Modifier.align(Alignment.BottomEnd)) { ServiceIcon(chats.account(chat.accountId)?.service.orEmpty(), 18.dp) }
                }
            }
            Column(Modifier.weight(1f)) {
                ChatRowTitle(chat, title)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        buildAnnotatedString {
                            when {
                                failed -> {
                                    append(chatText("failed"))
                                }

                                typing != null -> {
                                    append(chatText("someoneTyping"))
                                }

                                unsent.isNotEmpty() -> {
                                    withStyle(SpanStyle(color = MaterialTheme.colorScheme.error)) { append(tr("chat.draft")) }
                                    append(" $unsent")
                                }

                                else -> {
                                    append(chatPreviewText(chat).replace('\n', ' '))
                                }
                            }
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color =
                            when {
                                failed -> MaterialTheme.colorScheme.error
                                typing != null -> MaterialTheme.colorScheme.primary
                                else -> MaterialTheme.colorScheme.onSurfaceVariant
                            },
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (chat.unreadMentions > 0) {
                        Icon(
                            Icons.Filled.AlternateEmail,
                            contentDescription = chatText("mentioned"),
                            tint = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.size(16.dp),
                        )
                    }
                    if (chat.badge > 0) {
                        UnreadBadge(chat.badge, quiet = chat.news == 0L)
                    } else if (chat.pinned) {
                        Icon(
                            Icons.Filled.PushPin,
                            contentDescription = chatText("pinned"),
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(14.dp),
                        )
                    }
                }
            }
        }
        ChatActionsMenu(actions, menu) { menu = false }
    }
}

@Composable
private fun ChatRowTitle(
    chat: Chat,
    title: String,
) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            Modifier.weight(1f),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                title,
                fontWeight = if (chat.badge > 0) FontWeight.SemiBold else FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            val mark =
                when {
                    chat.muted -> Icons.Filled.NotificationsOff to "muted"
                    chat.mentionsOnly -> Icons.Filled.AlternateEmail to "mentionsOnly"
                    else -> null
                }
            mark?.let { (icon, key) ->
                Icon(
                    icon,
                    contentDescription = chatText(key),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(14.dp),
                )
            }
        }
        Text(
            formatInboxTimestamp(chat.lastDate / 1000),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
        )
    }
}

@Composable
private fun HitRow(
    chats: ChatsState,
    hit: ChatHit,
) {
    Column(
        Modifier
            .fillMaxWidth()
            .combinedClickable(onClick = { chats.open(ChatRef(hit.accountId, hit.chatId), hit.messageId) })
            .padding(horizontal = 16.dp, vertical = 8.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                chatTitle(chats.account(hit.accountId)?.service.orEmpty(), hit.chatTitle, hit.toSelf),
                fontWeight = FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Text(
                formatInboxTimestamp(hit.date / 1000),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Text(
            if (hit.senderName.isEmpty()) hit.text else "${hit.senderName}: ${hit.text}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** The drawer's rows for chats; none without an account. */
internal class DrawerChats(
    /** Whether there is a row for everybody's chats. */
    val showsAll: Boolean,
    val unread: Long,
    /** Those with a row of their own. */
    val accounts: List<ChatAccount>,
    /** The account whose chats are listed, or empty. */
    val listed: String,
    /** Lists an account's chats, or with an empty id everybody's. */
    val onSelect: (accountId: String) -> Unit,
)

/** Whether a row for all chats has a use: with several accounts, or where one
 *  has no row of its own. As on the desktop's rail. */
internal fun offersAllChats(
    accounts: List<ChatAccount>,
    hidden: Set<String>,
): Boolean = accounts.size > 1 || accounts.any { it.id in hidden }

internal fun MeronMobileState.drawerChats(drawerState: DrawerState): DrawerChats? {
    if (chats.accounts.isEmpty()) return null
    return DrawerChats(
        showsAll = offersAllChats(chats.accounts, hiddenNavigationAccountIds),
        unread = chats.unread,
        accounts = chats.accounts.filterNot { it.id in hiddenNavigationAccountIds },
        listed = chats.listedAccount?.id.orEmpty(),
    ) { accountId ->
        chats.showAccount(accountId)
        chatOpenedFrom = null
        screen = Screen.Chats
        scope.launch { drawerState.close() }
    }
}

internal fun LazyListScope.drawerChatRows(
    chats: DrawerChats,
    onChats: Boolean,
    showUnreadBadges: Boolean,
    colors: ChatColors,
) {
    if (chats.showsAll) {
        item {
            SidebarRow(
                // Also for an account without a row of its own.
                selected = onChats && chats.accounts.none { it.id == chats.listed },
                chat = colors,
                onClick = { chats.onSelect("") },
                leading = { Icon(Icons.AutoMirrored.Filled.Chat, contentDescription = null, modifier = Modifier.size(20.dp)) },
                title = chatText("title"),
                trailing = chats.unread.takeIf { showUnreadBadges && it > 0 }?.toString(),
            )
        }
    }
    items(chats.accounts, key = { "chat:${it.id}" }) { account ->
        SidebarRow(
            selected = onChats && account.id == chats.listed,
            chat = colors,
            onClick = { chats.onSelect(account.id) },
            leading = { ServiceBadgedAvatar(account, 24.dp, badge = 12.dp) },
            title = account.name,
            trailing =
                if (account.signedOut || account.problem.isNotEmpty()) {
                    "!"
                } else {
                    account.unread.takeIf { showUnreadBadges && it > 0 }?.toString()
                },
        )
    }
}
