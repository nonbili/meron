package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import dev.chrisbanes.haze.rememberHazeState
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatSetAccountParams
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val HIGHLIGHT_MS = 2_000L

/** Messages of one sender this close together read as one turn. */
private const val TURN_MS = 5 * 60_000L

/** Ask for older messages this many before the oldest is in view. */
private const val NEAR_TOP = 10

/** How far from the end still counts as there. */
private const val AT_END_PX = 40

/** A chat in which nothing can be done but reading. */
private fun Chat.onlyRead() =
    copy(
        canSend = false,
        canSendFiles = false,
        canReply = false,
        canReact = false,
        canEdit = false,
        canDelete = false,
        canDeleteOthers = false,
        canDeleteForMe = false,
    )

/** An open chat, or a thread in one. */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun ChatScreen(
    state: MeronMobileState,
    timeline: ChatTimeline,
    onDialog: (ChatDialog) -> Unit,
) = key(timeline) {
    val chats = state.chats
    val paused = chats.paused(timeline.ref.accountId)
    val chat = timeline.chat?.let { if (paused) it.onlyRead() else it }
    var picture by remember { mutableStateOf<ChatPicture?>(null) }
    chats.sounds?.let { SoundEffects(it, timeline) }
    val search = rememberChatSearch(chats, timeline)
    BackHandler(enabled = search.open) { search.close() }
    Box(Modifier.fillMaxSize()) {
        Scaffold(
            containerColor = MaterialTheme.colorScheme.background,
            topBar = { ChatBar(chats, timeline, search, onDialog) },
        ) { padding ->
            ChatConversation(state, timeline, chat, paused, padding, onDialog) { picture = it }
        }
        picture?.let { ChatPictureViewer(state, it) { picture = null } }
    }
}

/** The messages, which scroll on behind the bar and what floats over their end. */
@Composable
private fun ChatConversation(
    state: MeronMobileState,
    timeline: ChatTimeline,
    chat: Chat?,
    paused: Boolean,
    padding: PaddingValues,
    onDialog: (ChatDialog) -> Unit,
    onPicture: (ChatPicture) -> Unit,
) {
    val chats = state.chats
    val density = LocalDensity.current
    val direction = LocalLayoutDirection.current
    val hazeState = rememberHazeState()
    val top = padding.calculateTopPadding()
    var footerPx by remember { mutableIntStateOf(0) }
    val footer = with(density) { footerPx.toDp() }
    val fadePx = with(density) { 16.dp.toPx() }
    Box(
        Modifier
            .fillMaxSize()
            .padding(start = padding.calculateStartPadding(direction), end = padding.calculateEndPadding(direction)),
    ) {
        val account = chats.account(timeline.ref.accountId)
        ChatWallpaperBackground(
            presetId = account.wallpaperPreset,
            customUrl = account.wallpaperUrl,
            modifier = Modifier.fillMaxSize().readerHazeSource(hazeState, zIndex = 0f),
        )
        if (chat != null) {
            Box(Modifier.fillMaxSize().readerHazeSource(hazeState, zIndex = 1f)) {
                ChatMessages(state, timeline, chat, PaddingValues(top = top, bottom = footer), onDialog, onPicture)
            }
        }
        FrostedBand(
            hazeState,
            heightPx = with(density) { top.roundToPx() },
            fadeAtBottomPx = fadePx,
            // A little heavier: the status bar's icons sit on it.
            tintAlpha = 0.4f,
            statusBarPx = statusBarHeightPx(),
            modifier = Modifier.align(Alignment.TopCenter),
        )
        FrostedBand(
            hazeState,
            // From a line that the card covers.
            heightPx = footerPx - with(density) { (REPLY_CARD_TOP_MARGIN + REPLY_CARD_RADIUS).roundToPx() },
            fadeAtTopPx = fadePx,
            modifier = Modifier.align(Alignment.BottomCenter),
        )
        if (timeline.error.isNotEmpty()) {
            FloatingCard(
                RoundedCornerShape(16.dp),
                Modifier.align(Alignment.TopCenter).padding(start = 12.dp, end = 12.dp, top = top + 4.dp).fillMaxWidth(),
            ) {
                Text(
                    timeline.error,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
        }
        Box(
            Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .onSizeChanged { footerPx = it.height }
                .navigationBarsPadding()
                .imePadding(),
        ) {
            if (chat != null) ChatFooter(state, timeline, chat, paused, onDialog)
        }
        // Not over what is being written.
        SnackbarHost(state.snackbarHost, Modifier.align(Alignment.BottomCenter).padding(bottom = footer))
    }
}

/** Where a message is written, or what stands in its place. */
@Composable
private fun ChatFooter(
    state: MeronMobileState,
    timeline: ChatTimeline,
    chat: Chat,
    paused: Boolean,
    onDialog: (ChatDialog) -> Unit,
) {
    val chats = state.chats
    when {
        paused -> {
            PausedBar(chats, chat)
        }

        chat.invited -> {
            InvitationBar(chats, chat)
        }

        chat.request -> {
            RequestBar(chats, chat, onDialog)
        }

        !chat.canSend -> {
            ChatFooterCard {
                Text(
                    chatText("readOnly"),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(16.dp),
                )
            }
        }

        else -> {
            ChatComposer(state, timeline, chat)
        }
    }
}

/** A card where mail has its reply card, and like it. */
@Composable
internal fun ChatFooterCard(content: @Composable () -> Unit) =
    FloatingCard(
        RoundedCornerShape(REPLY_CARD_RADIUS),
        Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = REPLY_CARD_TOP_MARGIN, bottom = 12.dp),
        content,
    )

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ChatBar(
    chats: ChatsState,
    timeline: ChatTimeline,
    search: ChatSearch,
    onDialog: (ChatDialog) -> Unit,
) {
    val chat = timeline.chat
    val service = chats.account(timeline.ref.accountId)?.service.orEmpty()
    val title = chatTitle(service, chat?.title.orEmpty(), chat?.toSelf == true)
    val typing = chats.typing[timeline.ref]
    TopAppBar(
        // See-through: the messages scroll on under it, between its floating chips.
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent, scrolledContainerColor = Color.Transparent),
        navigationIcon = {
            FloatingBarChip(CircleShape, Modifier.padding(start = 4.dp).width(FLOATING_BAR_CHIP_HEIGHT)) {
                // Searching, back leaves the search, as the system back does.
                IconButton(onClick = { if (search.open) search.close() else chats.back() }) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = chatText(if (search.open) "close" else "back"))
                }
            }
        },
        title = {
            if (search.open) {
                ChatSearchChip(search, Modifier.padding(end = 4.dp))
                return@TopAppBar
            }
            // Taller where the text is made large.
            FloatingCard(RoundedCornerShape(50), Modifier.padding(end = 8.dp).heightIn(min = FLOATING_BAR_CHIP_HEIGHT)) {
                Row(
                    Modifier.padding(start = 7.dp, end = 18.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    ChatAvatar(chat, service, title, 34.dp)
                    Column {
                        Text(title, fontSize = 17.sp, lineHeight = 20.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            when {
                                timeline.thread.isNotEmpty() -> chatText("thread")
                                typing == null -> serviceName(service)
                                typing.isEmpty() -> chatText("someoneTyping")
                                else -> chatText("typing", "name" to typing)
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        },
        actions = {
            if (chat == null || timeline.thread.isNotEmpty() || search.open) return@TopAppBar
            val actions = chatActions(chats, chat, onDialog)
            if (chat.invited && actions.isEmpty()) return@TopAppBar
            FloatingBarChip(RoundedCornerShape(50), Modifier.padding(end = 4.dp)) {
                if (!chat.invited) {
                    IconButton(onClick = search::begin) { Icon(Icons.Filled.Search, contentDescription = chatText("searchInChat")) }
                }
                if (actions.isNotEmpty()) {
                    var menu by remember { mutableStateOf(false) }
                    IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, contentDescription = chatText("more")) }
                    ChatActionsMenu(actions, menu) { menu = false }
                }
            }
        },
    )
}

@Composable
private fun ChatMessages(
    state: MeronMobileState,
    timeline: ChatTimeline,
    chat: Chat,
    /** What floats over either end. */
    covered: PaddingValues,
    onDialog: (ChatDialog) -> Unit,
    onPicture: (ChatPicture) -> Unit,
) {
    val chats = state.chats
    val scope = rememberCoroutineScope()
    val listState = rememberLazyListState()
    val messages = timeline.messages
    val atEnd by remember {
        derivedStateOf { listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset < AT_END_PX }
    }
    var highlighted by remember { mutableStateOf(0L) }
    val newest = messages.firstOrNull()?.id
    var shownNewest by remember { mutableStateOf(newest) }
    // Before the list is laid out, which would keep the message that was last.
    SideEffect {
        if (newest != shownNewest) {
            shownNewest = newest
            if (timeline.atEnd && timeline.target == 0L) listState.requestScrollToItem(0)
        }
    }
    LaunchedEffect(atEnd) { timeline.atEnd = atEnd }
    ReadMarks(timeline, chat, atEnd)
    OlderMessages(timeline, listState)

    val show: (Long) -> Unit = { id ->
        val index = messages.indexOfFirst { it.id == id }
        if (index < 0) {
            // Further back than what is loaded.
            chats.open(timeline.ref, id)
        } else {
            scope.launch {
                listState.scrollToItem(index, -listState.layoutInfo.viewportSize.height / 3)
                highlighted = id
            }
        }
    }
    LaunchedEffect(timeline.target) {
        if (timeline.target == 0L) return@LaunchedEffect
        show(timeline.target)
        timeline.target = 0
    }
    LaunchedEffect(highlighted) {
        if (highlighted == 0L) return@LaunchedEffect
        delay(HIGHLIGHT_MS)
        highlighted = 0
    }

    Box(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.fillMaxSize().appScrollbar(listState),
            state = listState,
            // It stays at the newest message, and older ones coming in don't
            // move the rest.
            reverseLayout = true,
            contentPadding =
                PaddingValues(
                    start = 12.dp,
                    end = 12.dp,
                    top = covered.calculateTopPadding() + 8.dp,
                    bottom = covered.calculateBottomPadding(),
                ),
        ) {
            itemsIndexed(messages, key = { _, message -> message.id }) { index, message ->
                val older = messages.getOrNull(index + 1)
                Column(Modifier.fillMaxWidth()) {
                    if (message.missingBefore && (older != null || !timeline.loading)) {
                        MissingMessages(timeline, message.id, chats.paused(chat.accountId))
                    }
                    if (older == null || !isSameLocalDate(older.date, message.date)) DayLabel(message.date)
                    ChatBubble(
                        state = state,
                        timeline = timeline,
                        chat = chat,
                        message = message,
                        startsTurn = message.startsTurn(older),
                        highlighted = highlighted == message.id,
                        onDialog = onDialog,
                        onPicture = onPicture,
                        onShow = show,
                    )
                    if (index == 0 && timeline.missingNewest) MissingMessages(timeline, 0, chats.paused(chat.accountId))
                }
            }
            if (timeline.loading) item(key = "loading") { ChatsNote(chatText("loadingMore")) }
        }
        if (messages.isEmpty() && !timeline.loading && timeline.error.isEmpty() && !chat.invited) {
            Box(Modifier.fillMaxSize().padding(covered), contentAlignment = Alignment.Center) { ChatsNote(chatText("noMessages")) }
        }
        if (!atEnd) {
            SmallFloatingActionButton(
                onClick = { scope.launch { listState.scrollToItem(0) } },
                shape = CircleShape,
                containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.align(Alignment.BottomEnd).padding(covered).padding(12.dp),
            ) {
                Icon(Icons.Filled.KeyboardArrowDown, contentDescription = tr("chat.scrollToLatest"))
            }
        }
    }
}

private fun ChatMessage.startsTurn(older: ChatMessage?): Boolean =
    older == null ||
        !isSameLocalDate(older.date, date) ||
        older.notice != null ||
        older.outgoing != outgoing ||
        older.senderId != senderId ||
        date - older.date > TURN_MS

/** Read means seen: at the end of the chat, in the app on screen. */
@Composable
private fun ReadMarks(
    timeline: ChatTimeline,
    chat: Chat,
    atEnd: Boolean,
) {
    val lifecycle by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val seen = atEnd && lifecycle == Lifecycle.State.RESUMED && !timeline.seeking && timeline.target == 0L
    // A thread isn't all there is to see.
    val inFront = seen && timeline.thread.isEmpty()
    DisposableEffect(inFront, timeline.ref) {
        if (inFront) ChatOnScreen.publish(timeline.ref)
        onDispose { ChatOnScreen.withdraw(timeline.ref) }
    }
    LaunchedEffect(seen, chat.unread, timeline.messages.firstOrNull()?.id) {
        if (seen) timeline.markRead()
    }
}

@Composable
private fun OlderMessages(
    timeline: ChatTimeline,
    listState: LazyListState,
) {
    val nearTop by remember {
        derivedStateOf {
            val info = listState.layoutInfo
            info.totalItemsCount > 0 && (info.visibleItemsInfo.lastOrNull()?.index ?: 0) >= info.totalItemsCount - NEAR_TOP
        }
    }
    LaunchedEffect(nearTop, timeline.messages.size, timeline.loading, timeline.error) {
        if (nearTop && !timeline.loading && timeline.error.isEmpty() && timeline.hasOlder) timeline.loadOlder()
    }
}

@Composable
private fun MissingMessages(
    timeline: ChatTimeline,
    before: Long,
    paused: Boolean,
) {
    if (paused) return
    val scope = rememberCoroutineScope()
    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
        OutlinedButton(onClick = { scope.launch { timeline.loadMissing(before) } }, enabled = !timeline.loading) {
            Text(chatText("loadMissing"))
        }
    }
}

@Composable
private fun DayLabel(date: Long) {
    val style = if (isSameLocalYear(date, currentTimeMillis())) DateStyle.WeekdayDate else DateStyle.MonthDayYear
    Box(Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 4.dp), contentAlignment = Alignment.Center) {
        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
            Text(
                formatDate(date, style),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
            )
        }
    }
}

/** What stands in the composer's place: some words, and what can be done. */
@Composable
private fun AnswerBar(
    text: String,
    buttons: @Composable (busy: Boolean, run: (suspend () -> Unit) -> Unit) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    ChatFooterCard {
        Column(
            Modifier.fillMaxWidth().padding(16.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(text, style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.Center)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                buttons(busy) { work ->
                    busy = true
                    scope.launch {
                        try {
                            work()
                        } finally {
                            busy = false
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun InvitationBar(
    chats: ChatsState,
    chat: Chat,
) = AnswerBar(chatText("invitation", "name" to chat.invitedBy)) { busy, run ->
    OutlinedButton(onClick = { run { chats.answer(chat, accept = false) } }, enabled = !busy) { Text(chatText("decline")) }
    Button(onClick = { run { chats.answer(chat, accept = true) } }, enabled = !busy) { Text(chatText("accept")) }
}

/** The same for a chat that a stranger began. */
@Composable
private fun RequestBar(
    chats: ChatsState,
    chat: Chat,
    onDialog: (ChatDialog) -> Unit,
) {
    val group = chat.kind != "direct"
    val title = chats.titleOf(chat)
    AnswerBar(chatText(if (group) "requestGroup" else "requestDirect", "name" to title)) { busy, run ->
        OutlinedButton(onClick = { onDialog(ChatDialog.TurnDown(chat, block = true)) }, enabled = !busy) {
            Text(chatText("blockRequest"))
        }
        OutlinedButton(onClick = { onDialog(ChatDialog.TurnDown(chat, block = false)) }, enabled = !busy) {
            Text(chatText(if (group) "leaveRequest" else "deleteRequest"))
        }
        Button(onClick = { run { chats.answer(chat, accept = true) } }, enabled = !busy) { Text(chatText("acceptRequest")) }
    }
}

/** What was being written is still there afterwards. */
@Composable
private fun PausedBar(
    chats: ChatsState,
    chat: Chat,
) = AnswerBar(chatText("paused")) { busy, run ->
    FilledTonalButton(
        onClick = { run { chats.setAccount(ChatSetAccountParams(chat.accountId, paused = false)) } },
        enabled = !busy,
    ) { Text(chatText("resume")) }
}
