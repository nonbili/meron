package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Report
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Scaffold
import androidx.compose.material3.ScaffoldDefaults
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import dev.chrisbanes.haze.rememberHazeState
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.RemoteContentPolicy
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.threadIdIsRss

@Composable
internal fun MarkAsSpamMenuItem(onClick: () -> Unit) {
    DropdownMenuItem(
        text = { Text(tr("threads.actions.markAsSpam")) },
        leadingIcon = { Icon(Icons.Filled.Report, contentDescription = null) },
        onClick = onClick,
    )
}

@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun ThreadScreen(
    thread: ThreadSummary?,
    messages: List<MessageBody>,
    accountEmail: String,
    wallpaperPresetId: String,
    wallpaperCustomUrl: String,
    preferHtml: Boolean,
    onPreferHtmlChange: (Boolean) -> Unit,
    onBack: () -> Unit,
    toolbarCallbacks: ThreadToolbarCallbacks,
    /** A feed's own actions; null where the thread is not a feed's own page. */
    feed: ThreadFeedActions? = null,
    /** A feed's article opened on its own (a starred one), not the feed's page. */
    isRssArticle: Boolean = false,
    /** False for an RSS account's "All" thread, whose items are starred one by one. */
    starrable: Boolean = true,
    /** The actions pinned to the top bar, in order; the rest are in its ⋯ menu. */
    toolbar: List<ConversationToolbarAction> = DEFAULT_CONVERSATION_TOOLBAR,
    transfers: ThreadTransfers,
    quickReply: QuickReplyBar,
    canLoadOlder: Boolean,
    loadingOlder: Boolean,
    onLoadOlder: () -> Unit,
    conversationLayout: ConversationLayout,
    // What sits at the bottom of the conversation, and the message its
    // buttons reply to and forward: the one the reply bar would answer.
    conversationFooter: ConversationFooter,
    conversationReplyTarget: MessageBody?,
    messageActions: ThreadMessageActions,
    remoteContentPolicy: RemoteContentPolicy,
    onAllowRemoteSender: (String) -> Unit,
    markAsReadAfter: Int,
    autoReadActive: Boolean,
    onMessagesRead: (List<String>) -> Unit,
    onViewedToBottom: () -> Unit,
    snackbarHost: SnackbarHostState,
    swipe: ThreadSwipeState,
    /** Pulling the conversation down from its top closes it, as pulling the
     *  message reader down does. Held above the pages, which it moves together. */
    pull: PullToDismissState,
    /** The conversations beside this one in the list it was opened from, null
     *  where there is none (or swiping away is not safe right now). */
    onSwipeToPrevious: (() -> Unit)? = null,
    onSwipeToNext: (() -> Unit)? = null,
    /** False for a conversation laid out beside the open one, to be swiped over
     *  to: it shows as it would open, but takes no input, handles no back, and
     *  neither marks anything read nor loads older mail. */
    active: Boolean = true,
    modifier: Modifier = Modifier,
) {
    val isRss = thread?.let { threadIdIsRss(it.id) } ?: false
    val ui = remember(thread?.id) { ThreadScreenUi() }
    val filedIn = thread?.folder?.takeUnless { it.equals(INBOX_FOLDER, ignoreCase = true) }.orEmpty()
    val bar = rememberThreadToolbar(ui, thread, isRss, isRssArticle, starrable, preferHtml, toolbar, toolbarCallbacks, transfers.loadFolders)
    ThreadDialogs(ui, thread, bar.deleteLabel, filedIn, feed, toolbarCallbacks, transfers)
    // The pickers list recent destinations, opened from the menu or the bar.
    LaunchedEffect(ui.overflowOpen || ui.moveDialogOpen || ui.copyDialogOpen, thread?.accountId) {
        if (ui.overflowOpen || ui.moveDialogOpen || ui.copyDialogOpen) transfers.loadRecent()
    }
    val media = rememberThreadMedia(ui, messages, isRss, remoteContentPolicy, onAllowRemoteSender, messageActions.onOpenAttachment)
    val normalizedSearch = ui.threadSearch.trim().lowercase()
    val searchMatches = remember(messages, normalizedSearch) { threadSearchMatches(messages, normalizedSearch) }
    val activeSearchId = searchMatches.getOrNull(ui.activeSearchIndex).orEmpty()
    // Before the bubbles compose, so the one the search lands in sees it moved.
    remember(activeSearchId) { LongBodyFoldMemory.searchMoved() }
    ui.noteMessages(messages)
    val isMessageExpanded = { message: MessageBody -> ui.isExpanded(message, activeSearchId, searchMatches) }
    val listState = rememberLazyListState()
    // The conversation, captured for the frosted bands at either end of it.
    val hazeState = rememberHazeState()
    val showFooter = thread != null && !isRss && messages.isNotEmpty() && conversationFooter != ConversationFooter.None
    val replyOverlayPx = if (showFooter) ui.replyBarHeightPx else 0
    // Expanding or collapsing a card can dispose the view that holds focus (the
    // tapped card, or its web view), and focus then falls to the next focusable
    // thing, the quick reply, which opens the keyboard. Drop focus first, unless
    // the reply is what the reader is typing in.
    val focusManager = LocalFocusManager.current
    val releaseFocusBeforeToggle = { if (ui.keyboardAnchor == null) focusManager.clearFocus() }
    ThreadScrollEffects(
        ui = ui,
        threadId = thread?.id,
        active = active,
        listState = listState,
        messages = messages,
        canLoadOlder = canLoadOlder,
        loadingOlder = loadingOlder,
        onLoadOlder = onLoadOlder,
        replyOverlayPx = replyOverlayPx,
        normalizedSearch = normalizedSearch,
        searchMatchCount = searchMatches.size,
        activeSearchId = activeSearchId,
    )
    BackHandler(
        enabled = active && ui.searchOpen && !ui.detailsOpen && ui.readerMessage == null && ui.galleryIndex == null,
        onBack = ui::closeSearch,
    )
    if (thread != null && active) {
        MarkReadOnScroll(
            threadId = thread.id,
            messages = messages,
            listState = listState,
            headerItemCount = threadHeaderItemCount(canLoadOlder || loadingOlder),
            replyOverlayPx = replyOverlayPx,
            markAsReadAfter = markAsReadAfter,
            autoReadActive = autoReadActive,
            onMessagesRead = onMessagesRead,
            onViewedToBottom = onViewedToBottom,
        )
    }
    val actions =
        messageActions.copy(
            remoteContentFor = media.remoteContentFor,
            onOpenImageAttachment = media.openAttachment,
            onOpenHtmlImage = media.openHtmlImage,
        )
    Box(modifier.fillMaxSize().then(if (active) Modifier else Modifier.blockPointerInput())) {
        Scaffold(
            topBar = {
                ThreadTopBar(ui, normalizedSearch, searchMatches.size, onBack) {
                    ThreadBarActions(
                        ui = ui,
                        thread = thread,
                        toolbar = bar,
                        feed = feed,
                        filedIn = filedIn,
                        expandAllAction = expandAllAction(messages, conversationLayout, isMessageExpanded),
                        onExpandAll = { expand ->
                            releaseFocusBeforeToggle()
                            ui.expandAllMessages(expand, atEnd = !listState.canScrollForward)
                        },
                        conversationFooter = conversationFooter,
                        conversationReplyTarget = conversationReplyTarget,
                        onReplyToMessage = messageActions.onReplyToMessage,
                        quickReply = quickReply,
                        preferHtml = preferHtml,
                        onPreferHtmlChange = onPreferHtmlChange,
                    )
                }
            },
            snackbarHost = {
                // Above the reply bar or the actions card, not over its buttons,
                // and above the keyboard when that is up. The scaffold already
                // keeps it off the navigation bar, which the footer's measured
                // height takes in.
                val insets = ScaffoldDefaults.contentWindowInsets
                val lift = with(LocalDensity.current) { (replyOverlayPx - insets.getBottom(this)).coerceAtLeast(0).toDp() }
                MeronSnackbarHost(snackbarHost, Modifier.consumeWindowInsets(insets).imePadding().padding(bottom = lift))
            },
        ) { innerPadding ->
            ThreadConversation(
                ui = ui,
                thread = thread,
                innerPadding = innerPadding,
                wallpaperPresetId = wallpaperPresetId,
                wallpaperCustomUrl = wallpaperCustomUrl,
                hazeState = hazeState,
                listState = listState,
                active = active,
                swipe = swipe,
                pull = pull,
                onSwipeToPrevious = onSwipeToPrevious,
                onSwipeToNext = onSwipeToNext,
                onBack = onBack,
                messages = messages,
                accountEmail = accountEmail,
                preferHtml = preferHtml,
                isRss = isRss,
                conversationLayout = conversationLayout,
                canLoadOlder = canLoadOlder,
                loadingOlder = loadingOlder,
                onLoadOlder = onLoadOlder,
                replyOverlayPx = replyOverlayPx,
                normalizedSearch = normalizedSearch,
                activeSearchId = activeSearchId,
                isMessageExpanded = isMessageExpanded,
                onToggleExpanded = { message, expanded ->
                    releaseFocusBeforeToggle()
                    ui.toggleExpanded(message, expanded)
                },
                actions = actions,
                showFooter = showFooter,
                showReplyBar = showFooter && conversationFooter == ConversationFooter.Reply,
                deleteLabel = bar.deleteLabel,
                conversationReplyTarget = conversationReplyTarget,
                onDeleteThread = { bar.run(ConversationToolbarAction.Delete) },
                quickReply = quickReply,
            )
        }
        ThreadOverlays(
            ui = ui,
            thread = thread,
            messages = messages,
            mediaItems = media.mediaItems,
            galleryImages = media.galleryImages,
            isRss = isRss,
            accountEmail = accountEmail,
            preferHtml = preferHtml,
            actions = actions,
        )
    }
}
