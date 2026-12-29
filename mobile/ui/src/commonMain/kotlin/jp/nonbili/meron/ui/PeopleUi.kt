package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Contacts
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.MarkEmailRead
import androidx.compose.material.icons.filled.Report
import androidx.compose.material.icons.outlined.Group
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SmallFloatingActionButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.chrisbanes.haze.rememberHazeState
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.RemoteContentPolicy
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.Correspondent
import kotlinx.coroutines.launch

/** The people of the smart folders that list them, for their badges in the drawer. */
internal val LocalPeople = staticCompositionLocalOf<PeopleState?> { null }

/** Ask for older messages this many before the oldest is in view. */
private const val OLDER_MESSAGES_MARGIN = 5

/** How far from the end still counts as there. */
private const val PERSON_AT_END_PX = 40

private fun AccountSummary.badgeLabel(): String = displayName.ifBlank { email.ifBlank { id } }

/** A smart folder's people, with the chats it has too, in place of its threads. */
@Composable
internal fun MeronMobileState.PeopleList(
    chats: List<Chat>,
    chatRow: @Composable (Chat) -> Unit,
    position: MailListPosition,
) {
    val shown = listedPeople()
    // Not by the search field, which can be ahead of what was asked for.
    val asked = people.wanted?.takeIf { it.viewAccount == selectedCoreAccountId }
    val ready = asked != null && people.listed == asked
    val more = people.more && people.listed?.viewAccount == selectedCoreAccountId
    val rows = remember(shown, chats, more) { mixPeople(shown, chats, more) }
    var asking by remember(selectedCoreAccountId) { mutableStateOf<Pair<Correspondent, PersonTarget>?>(null) }
    asking?.let { (person, target) ->
        MovePersonQuestion(person, target, onDismiss = { asking = null }) {
            asking = null
            movePerson(person, target)
        }
    }
    if (rows.isEmpty()) {
        when {
            !ready || (people.loading && people.failed) -> {
                LoadingState()
            }

            people.failed -> {
                EmptyState(
                    icon = Icons.Outlined.Group,
                    title = tr("people.loadFailed"),
                    text = "",
                    actionLabel = tr("chat.retry"),
                    onAction = { reloadPeople() },
                )
            }

            else -> {
                val narrowed = asked != null && (asked.query.isNotEmpty() || asked.unreadOnly)
                EmptyState(
                    icon = Icons.Outlined.Group,
                    title = tr(if (narrowed) "people.noMatch" else "people.empty"),
                    text = tr(if (narrowed) "empty.adjustSearchFilter" else "people.emptyText"),
                )
            }
        }
        return
    }
    val listState = position.listState
    FollowNewRows(position, rows, mailListScrollToTopRequest)
    val rowCount by rememberUpdatedState(rows.size)
    val nearBottom by remember(listState) {
        derivedStateOf {
            threadListNearBottom(
                listState.layoutInfo.visibleItemsInfo
                    .lastOrNull()
                    ?.index,
                rowCount,
            )
        }
    }
    LaunchedEffect(nearBottom, more, people.loading, people.failed) {
        // After a failure it waits for the button.
        if (nearBottom && more && !people.loading && !people.failed) people.loadMore()
    }
    val accountsById = remember(coreAccounts) { coreAccounts.associateBy { it.id } }
    LazyColumn(
        Modifier.fillMaxSize().appScrollbar(listState),
        state = listState,
        contentPadding =
            PaddingValues(start = ViewCardMargin, end = ViewCardMargin, top = 4.dp, bottom = 88.dp + navigationBarInset()),
        verticalArrangement = Arrangement.spacedBy(GroupedRowGap),
    ) {
        // With chats alone in the list, nothing else tells that people are missing.
        if (people.failed && shown.isEmpty()) {
            item(key = "failed") { PeopleFailedRow(loading = people.loading) { reloadPeople() } }
        }
        itemsIndexed(rows, key = { _, row -> row.key }) { index, row ->
            Box(Modifier.clip(groupedRowShape(index, rows.size)).background(MaterialTheme.colorScheme.surface)) {
                when (row) {
                    is MixedRow.OfPerson -> {
                        var menuOpen by remember { mutableStateOf(false) }
                        PersonRow(
                            row.person,
                            row.person.accountId?.let(accountsById::get),
                            showSenderImages,
                            onOpen = { openPerson(row.person) },
                            onLongPress = { menuOpen = true },
                        )
                        PersonMenu(row.person, menuOpen, onDismiss = { menuOpen = false }) { target ->
                            if (target.asksFirst(row.person)) asking = row.person to target else movePerson(row.person, target)
                        }
                    }

                    is MixedRow.OfChat -> {
                        chatRow(row.chat)
                    }

                    is MixedRow.Mail -> {
                        Unit
                    }
                }
            }
        }
        if (more) {
            item(key = "more") { LoadMoreRow(loading = people.loading, onLoad = people::loadMore) }
        }
    }
}

/** Someone, and the last mail with them, laid out as a row of a thread is. */
@Composable
private fun PersonRow(
    person: Correspondent,
    /** The account the row is of, where the smart folder keeps accounts apart. */
    account: AccountSummary?,
    showSenderImages: Boolean,
    onOpen: () -> Unit,
    onLongPress: () -> Unit,
) {
    val name = person.name.ifBlank { person.addr }
    val unread = person.unread > 0
    // As in lists of threads: a coloured account is a bar, any other its avatar.
    val accountColor = account?.let { accountColorOrNull(it.color) }
    val badgeAccount = account.takeIf { accountColor == null }
    val showAvatar = LocalShowThreadAvatars.current
    val text = person.preview.ifBlank { person.subject }.ifBlank { tr("threads.noSubject") }
    Row(
        Modifier
            .fillMaxWidth()
            .accountColorEdge(accountColor)
            .combinedClickable(onClick = onOpen, onLongClick = onLongPress)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (showAvatar) {
            ThreadAvatarWithAccountBadge(name, showSenderImages, badgeAccount, senderAddr = person.addr)
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (!showAvatar && badgeAccount != null) InlineAccountBadge(badgeAccount)
                Text(
                    name,
                    fontSize = 13.sp,
                    fontWeight = if (unread) FontWeight.SemiBold else FontWeight.Medium,
                    color = if (unread) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    formatInboxTimestamp(person.date),
                    fontSize = 11.sp,
                    color = if (unread) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 6.dp),
                )
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    if (person.outgoing) tr("people.you", mapOf("text" to text)) else text,
                    fontSize = 12.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).heightIn(min = 20.dp),
                )
                if (unread) UnreadBadge(person.unread)
            }
        }
    }
}

/** The long-press menu of someone in the list. What moves mail takes theirs in
 *  the smart folder's own folders, and leaves the rest of the conversation. */
@Composable
private fun MeronMobileState.PersonMenu(
    person: Correspondent,
    expanded: Boolean,
    onDismiss: () -> Unit,
    onMove: (PersonTarget) -> Unit,
) {
    val openContact = LocalOpenContact.current
    val services = LocalPlatformServices.current
    val copyLabel = tr("chat.copyEmailAddress")
    val contact = ContactSuggestion(name = person.name, addr = person.addr)

    @Composable
    fun Item(
        label: String,
        icon: ImageVector,
        danger: Boolean = false,
        action: () -> Unit,
    ) {
        DropdownMenuItem(
            text = { Text(label, color = if (danger) MaterialTheme.colorScheme.error else Color.Unspecified) },
            leadingIcon = {
                Icon(icon, contentDescription = null, tint = if (danger) MaterialTheme.colorScheme.error else LocalContentColor.current)
            },
            onClick = {
                onDismiss()
                action()
            },
        )
    }
    MeronDropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        if (person.unread > 0) {
            Item(tr("threads.actions.markAsRead"), Icons.Filled.MarkEmailRead) { markPeopleRead(person) }
            HorizontalDivider(Modifier.padding(vertical = 4.dp))
        }
        Item(tr("composer.actions.newMessage"), Icons.Filled.Edit) {
            writeToPerson(person)
        }
        if (openContact != null) {
            Item(tr("contacts.open"), Icons.Filled.Contacts) { openContact(contact) }
        }
        Item(copyLabel, Icons.Filled.ContentCopy) { services.copyText(copyLabel, person.addr) }
        // Without any there, only replies in Sent list them.
        if (person.placed > 0) {
            HorizontalDivider(Modifier.padding(vertical = 4.dp))
            Item(tr(PersonTarget.Archive.label), Icons.Filled.Archive) { onMove(PersonTarget.Archive) }
            Item(tr(PersonTarget.Junk.label), Icons.Filled.Report) { onMove(PersonTarget.Junk) }
            Item(tr(PersonTarget.Trash.label), Icons.Filled.Delete, danger = true) { onMove(PersonTarget.Trash) }
        }
    }
}

@Composable
private fun MovePersonQuestion(
    person: Correspondent,
    target: PersonTarget,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr(target.label)) },
        text = { Text(tr("people.moveConfirm", mapOf("name" to person.name.ifBlank { person.addr }, "count" to person.placed))) },
        confirmButton = {
            TextButton(onClick = onConfirm) { Text(tr(target.label), color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

@Composable
private fun PeopleFailedRow(
    loading: Boolean,
    onRetry: () -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().padding(start = 12.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            tr("people.loadFailed"),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.weight(1f),
        )
        TextButton(onClick = onRetry, enabled = !loading) { Text(tr("chat.retry")) }
    }
}

@Composable
private fun LoadMoreRow(
    loading: Boolean,
    onLoad: () -> Unit,
) {
    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
        if (loading) {
            CircularProgressIndicator(Modifier.size(24.dp))
        } else {
            OutlinedButton(onClick = onLoad) { Text(tr("threads.actions.loadMore")) }
        }
    }
}

/** The Person route: the mail with whoever was picked from a list of people. */
@Composable
internal fun PersonRouteContent(
    state: MeronMobileState,
    popAppBack: () -> Unit,
) {
    val person = state.people.open
    // Without anyone there is nothing to show: the smart folder is gone, or the
    // route was restored without its person.
    LaunchedEffect(person == null, state.screen) {
        if (person == null && state.screen == Screen.Person) state.screen = Screen.Mail
    }
    if (person == null) {
        Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background))
    } else {
        key(person, state.people.conversation) { MessageTranslationScope { PersonScreen(state, person, popAppBack) } }
    }
}

@Composable
private fun PersonScreen(
    state: MeronMobileState,
    person: OpenPerson,
    onBack: () -> Unit,
) {
    val people = state.people
    val accountsById = remember(state.coreAccounts) { state.coreAccounts.associateBy { it.id } }
    val messages = people.messages
    val bodies = remember(messages) { messages.map { it.body } }
    val ui = remember { ThreadScreenUi() }
    val policy = RemoteContentPolicy(allowedSenders = state.remoteImageSenders)
    val allowed =
        remember(messages, accountsById) {
            messages.filter { accountsById[it.accountId]?.loadRemoteImages == true }.map { it.body.id }.toSet()
        }
    val base = state.personMessageActions(onBack)
    val media =
        rememberThreadMedia(
            ui = ui,
            messages = bodies,
            isRss = false,
            remoteContentPolicy = policy,
            onAllowRemoteSender = { state.setRemoteImageSender(it, true) },
            onOpenAttachment = base.onOpenAttachment,
            allowedMessages = allowed,
        )
    val actions =
        base.copy(
            remoteContentFor = media.remoteContentFor,
            onOpenImageAttachment = media.openAttachment,
            onOpenHtmlImage = media.openHtmlImage,
        )
    CompositionLocalProvider(
        LocalShowSenderImages provides state.showSenderImages,
        // It is read for the open thread, which this has none of.
        LocalShowMessageSource provides null,
    ) {
        Box(Modifier.fillMaxSize()) {
            Scaffold(
                containerColor = MaterialTheme.colorScheme.background,
                topBar = { PersonBar(person, person.accountId?.let(accountsById::get), state.showSenderImages, onBack) },
                snackbarHost = { MeronSnackbarHost(state.snackbarHost) },
            ) { padding ->
                PersonConversation(state, person, messages, accountsById, ui, actions, padding)
            }
            // By its id, as the message can leave the conversation while it is read.
            val reading = ui.readerMessage?.let { accountOfMessage(it.id) }
            ThreadOverlays(
                ui = ui,
                thread = null,
                messages = bodies,
                mediaItems = media.mediaItems,
                galleryImages = media.galleryImages,
                isRss = false,
                accountEmail = accountsById[reading]?.email.orEmpty(),
                preferHtml = accountsById[reading]?.conversationHtml ?: true,
                actions = reading?.let { actions.composingFrom(state, it) } ?: actions,
                mailActions = false,
            )
        }
    }
}

/** A message's id starts with its account's. */
private fun accountOfMessage(id: String): String = id.substringBefore('#')

/** Writing to an address on a message is from [accountId], the one it is in. */
private fun ThreadMessageActions.composingFrom(
    state: MeronMobileState,
    accountId: String,
): ThreadMessageActions = copy(onComposeTo = { email -> state.openComposeTo(email, accountId, returnScreen = Screen.Person) })

/** The actions of a message read here: those that need no open thread. */
private fun MeronMobileState.personMessageActions(onBack: () -> Unit): ThreadMessageActions {
    fun placed(id: String) = people.messages.firstOrNull { it.body.id == id }
    return threadMessageActions(onBack).copy(
        onRetryLoad = people::loadMessages,
        onRespondToInvite = { message, response ->
            scope.launch {
                respondToInvite(message, response, placed(message.id)?.threadId.orEmpty())
                people.loadMessages()
            }
        },
        onRemoveInviteEvent = { message ->
            scope.launch {
                removeInviteFromCalendar(message)
                people.loadMessages()
            }
        },
        onAddInviteToCalendar = { message ->
            scope.launch {
                addInviteToCalendar(message, placed(message.id)?.threadId.orEmpty())
                people.loadMessages()
            }
        },
    )
}

/** Back, and whom the conversation is with, floating on the messages. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PersonBar(
    person: OpenPerson,
    account: AccountSummary?,
    showSenderImages: Boolean,
    onBack: () -> Unit,
) {
    val name = person.name.ifBlank { person.addr }
    val details = listOfNotNull(person.addr.takeIf { it != name }, account?.badgeLabel()).joinToString(" · ")
    TopAppBar(
        colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent, scrolledContainerColor = Color.Transparent),
        navigationIcon = {
            FloatingBarChip(CircleShape, Modifier.padding(start = 4.dp).width(FLOATING_BAR_CHIP_HEIGHT)) {
                IconButton(onClick = onBack) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = tr("buttons.back"))
                }
            }
        },
        title = {
            FloatingCard(RoundedCornerShape(50), Modifier.padding(end = 8.dp).heightIn(min = FLOATING_BAR_CHIP_HEIGHT)) {
                Row(
                    Modifier.padding(start = 7.dp, end = 18.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    SenderAvatar(label = name, enabled = showSenderImages, size = 34.dp, email = person.addr)
                    Column {
                        Text(name, fontSize = 17.sp, lineHeight = 20.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (details.isNotEmpty()) {
                            Text(
                                details,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        },
    )
}

/** The messages, which scroll on behind the bar. */
@Composable
private fun PersonConversation(
    state: MeronMobileState,
    person: OpenPerson,
    messages: List<PersonMessage>,
    accountsById: Map<String, AccountSummary>,
    ui: ThreadScreenUi,
    actions: ThreadMessageActions,
    padding: PaddingValues,
) {
    val people = state.people
    val density = LocalDensity.current
    val direction = LocalLayoutDirection.current
    val hazeState = rememberHazeState()
    val top = padding.calculateTopPadding()
    val bottom = padding.calculateBottomPadding()
    val fadePx = with(density) { 16.dp.toPx() }
    Box(
        Modifier
            .fillMaxSize()
            .padding(start = padding.calculateStartPadding(direction), end = padding.calculateEndPadding(direction)),
    ) {
        val wallpaper = accountsById[person.accountId ?: people.accounts.firstOrNull()]
        ChatWallpaperBackground(
            presetId = wallpaper?.chatWallpaperPresetId.orEmpty(),
            customUrl = wallpaper?.takeIf { it.chatWallpaperKind == "custom" }?.chatWallpaperUrl.orEmpty(),
            modifier = Modifier.fillMaxSize().readerHazeSource(hazeState, zIndex = 0f),
        )
        when {
            messages.isNotEmpty() -> {
                Box(Modifier.fillMaxSize().readerHazeSource(hazeState, zIndex = 1f)) {
                    PersonMessages(state, messages, accountsById, ui, actions, PaddingValues(top = top, bottom = bottom))
                }
            }

            people.messagesFailed -> {
                EmptyState(
                    icon = Icons.Outlined.Group,
                    title = tr("chat.threadLoadFailed"),
                    text = "",
                    actionLabel = tr("chat.retry"),
                    onAction = people::loadMessages,
                )
            }

            !people.messagesRead -> {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
            }

            // All of it was moved out or deleted since they were listed.
            else -> {
                EmptyState(icon = Icons.Outlined.Group, title = tr("people.empty"), text = "")
            }
        }
        FrostedBand(
            hazeState,
            heightPx = with(density) { top.roundToPx() },
            fadeAtBottomPx = fadePx,
            tintAlpha = 0.4f,
            statusBarPx = statusBarHeightPx(),
            modifier = Modifier.align(Alignment.TopCenter),
        )
        FrostedBand(
            hazeState,
            heightPx = with(density) { bottom.roundToPx() },
            fadeAtTopPx = fadePx,
            modifier = Modifier.align(Alignment.BottomCenter),
        )
    }
}

@Composable
private fun PersonMessages(
    state: MeronMobileState,
    messages: List<PersonMessage>,
    accountsById: Map<String, AccountSummary>,
    ui: ThreadScreenUi,
    actions: ThreadMessageActions,
    covered: PaddingValues,
) {
    val people = state.people
    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val newestFirst = remember(messages) { messages.asReversed() }
    val atEnd by remember {
        derivedStateOf { listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset < PERSON_AT_END_PX }
    }
    StayAtNewest(listState, newestFirst.first().body.id, atEnd)
    val count by rememberUpdatedState(newestFirst.size)
    val nearOldest by remember {
        derivedStateOf {
            val last =
                listState.layoutInfo.visibleItemsInfo
                    .lastOrNull()
                    ?.index
            last != null && last >= count - OLDER_MESSAGES_MARGIN
        }
    }
    LaunchedEffect(nearOldest, people.hasOlder, people.loadingOlder, people.refreshing, people.messagesFailed) {
        // After a failure it waits for the button.
        if (nearOldest && people.hasOlder && !people.loadingOlder && !people.refreshing && !people.messagesFailed) people.loadOlderMessages()
    }
    Box(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.fillMaxSize().appScrollbar(listState),
            state = listState,
            // It opens at the newest message, and older ones coming in don't move the rest.
            reverseLayout = true,
            contentPadding =
                PaddingValues(
                    start = 12.dp,
                    end = 12.dp,
                    top = covered.calculateTopPadding() + 8.dp,
                    bottom = covered.calculateBottomPadding() + 16.dp,
                ),
        ) {
            itemsIndexed(newestFirst, key = { _, message -> message.body.id }) { index, message ->
                val older = newestFirst.getOrNull(index + 1)
                val date = message.body.dateEpochSeconds * 1000
                Column(Modifier.fillMaxWidth().padding(top = 10.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (older == null || !isSameLocalDate(older.body.dateEpochSeconds * 1000, date)) DayLabel(date)
                    if (older == null || older.threadKey != message.threadKey) {
                        ThreadChip(message, accountsById[message.accountId].takeIf { people.accounts.size > 1 }) { state.openPersonThread(message) }
                    }
                    PersonBubble(state, message, accountsById[message.accountId], ui, actions)
                }
            }
            if (people.hasOlder) {
                item(key = "older") { LoadMoreRow(loading = people.loadingOlder || people.refreshing, onLoad = people::loadOlderMessages) }
            }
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

/** Follows a message that arrives while the list is at the newest one. */
@Composable
private fun StayAtNewest(
    listState: LazyListState,
    newest: String,
    atEnd: Boolean,
) {
    var shownNewest by remember { mutableStateOf(newest) }
    // Before the list is laid out, which would keep the message that was last.
    SideEffect {
        if (newest != shownNewest) {
            shownNewest = newest
            if (atEnd) listState.requestScrollToItem(0)
        }
    }
}

/** Where the thread changes: its subject, which opens it to be answered. */
@Composable
private fun ThreadChip(
    message: PersonMessage,
    /** The account it is in, if the conversation spans several. */
    account: AccountSummary?,
    onOpen: () -> Unit,
) {
    val label = tr("people.openThread")
    Box(Modifier.fillMaxWidth(), contentAlignment = if (message.body.outgoing) Alignment.CenterEnd else Alignment.CenterStart) {
        Surface(
            shape = CircleShape,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
            modifier = Modifier.widthIn(max = 320.dp).clip(CircleShape).clickable(onClickLabel = label, role = Role.Button, onClick = onOpen),
        ) {
            Row(
                Modifier.heightIn(min = 32.dp).padding(start = 12.dp, end = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (account != null) AccountBadgeAvatar(account.badgeLabel(), account.avatarUrl, 18.dp, accountAvatarFallbackIcon(account))
                Text(
                    message.body.subject.ifBlank { tr("threads.noSubject") },
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                Icon(
                    Icons.AutoMirrored.Filled.KeyboardArrowRight,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@Composable
private fun PersonBubble(
    state: MeronMobileState,
    message: PersonMessage,
    account: AccountSummary?,
    ui: ThreadScreenUi,
    actions: ThreadMessageActions,
) {
    val services = LocalPlatformServices.current
    val body = message.body
    val signature = remember(account?.signature, state.appSignatureHtml) { account?.let { state.signatureTextFor(it.id) }.orEmpty() }
    CompositionLocalProvider(LocalOwnSignature provides signature) {
        MessageBubble(
            message = body,
            outgoing = body.outgoing,
            senderGutter = null,
            chat = LocalChatColors.current,
            preferHtml = account?.conversationHtml ?: true,
            searchQuery = "",
            activeSearchMatch = false,
            // It is only read here; its thread opens to be answered.
            actionsEnabled = false,
            itemActionsEnabled = false,
            showSubject = false,
            isRss = false,
            remoteContent = actions.remoteContentFor(body),
            onForward = actions.onForward,
            onReplyAllToMessage = actions.onReplyAllToMessage,
            canReplyAllToMessage = { false },
            onEditAsNew = actions.onEditAsNew,
            onOpenDraft = actions.onOpenDraft,
            onToggleRead = actions.onToggleRead,
            onToggleStarred = actions.onToggleStarred,
            onDelete = actions.onDelete,
            onOpenAttachment = actions.onOpenAttachment,
            onSaveAttachment = actions.onSaveAttachment,
            loadImageAttachment = actions.loadImageAttachment,
            onOpenImageAttachment = actions.onOpenImageAttachment,
            onOpenHtmlImage = { actions.onOpenHtmlImage(it, body) },
            onCopyMessageText = actions.onCopyMessageText,
            onComposeTo = actions.composingFrom(state, message.accountId).onComposeTo,
            onOpenMessage = { ui.readerMessage = it },
            onOpenUrl = services::openUrl,
            onRetryLoad = actions.onRetryLoad,
            onRespondToInvite = actions.onRespondToInvite,
            onRemoveInviteEvent = actions.onRemoveInviteEvent,
            onAddInviteToCalendar = actions.onAddInviteToCalendar,
        )
    }
}
