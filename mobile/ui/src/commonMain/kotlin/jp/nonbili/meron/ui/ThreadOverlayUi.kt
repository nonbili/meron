package jp.nonbili.meron.ui

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.backhandler.BackHandler
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import jp.nonbili.meron.shared.DraftAttachment
import jp.nonbili.meron.shared.RemoteContentPolicy
import jp.nonbili.meron.shared.threadIdIsAllFeeds
import jp.nonbili.meron.shared.threadIdIsRss
import kotlin.io.encoding.ExperimentalEncodingApi

/** The open conversation, with the ones beside it in its list a page to either side. */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalEncodingApi::class, ExperimentalComposeUiApi::class)
@Composable
internal fun OpenThreadPager(
    state: MeronMobileState,
    threadOpen: Boolean,
    popAppBack: () -> Unit,
    pickAttachmentInto: ((DraftAttachment) -> Unit) -> Unit,
    pull: PullToDismissState,
) {
    with(state) {
        // Still here while it fades out: a second Back then would leave the app.
        BackHandler { if (threadOpen) popAppBack() }
        // Without a summary there is nothing to show and nothing to
        // load, so leave rather than sit on an endless spinner (the
        // thread was moved away, or the route was restored without it).
        LaunchedEffect(selectedCoreThread == null) {
            if (selectedCoreThread == null && threadOpen) popAppBack()
        }
        val threadSwipe = rememberThreadSwipeState()
        // Pages beside the open one never show a snackbar; theirs goes nowhere.
        val previewSnackbarHost = remember { SnackbarHostState() }
        val (newerThread, olderThread) = threadBrowseNeighbors()
        LaunchedEffect(newerThread?.id, newerThread?.dateEpochSeconds, olderThread?.id, olderThread?.dateEpochSeconds) {
            prefetchThreadPreviews(listOfNotNull(newerThread, olderThread))
        }
        // Swiping away would drop what is typed in the reply bar, which
        // only saves once its debounce runs, or a voice note being recorded.
        val swipeable = quickReplyIsBlank() && voiceNotes?.recording != true
        val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
        // The open conversation, with the ones beside it in its list a
        // page to either side: newer towards the start, older towards
        // the end. Keyed by thread, so the page swiped over to keeps its
        // composition (scroll, loaded bodies) as it becomes the open one.
        val pages =
            listOfNotNull(
                newerThread?.let { it to if (rtl) 1 else -1 },
                selectedCoreThread to 0,
                olderThread?.let { it to if (rtl) -1 else 1 },
            )
        Box(
            Modifier
                .fillMaxSize()
                // Covers the screen underneath to its touches too.
                .pointerInput(Unit) { detectTapGestures { } }
                .pullToDismissLayer(pull)
                .onSizeChanged { threadSwipe.pageWidthPx = it.width.toFloat() },
        ) {
            for ((pageThread, slot) in pages) {
                key(pageThread?.id) {
                    MessageTranslationScope {
                        val active = slot == 0
                        val pageAccount = pageThread?.accountId?.let { accountId -> coreAccounts.firstOrNull { it.id == accountId } }
                        val ownSignature =
                            remember(pageAccount?.signature, appSignatureHtml) { pageAccount?.let { signatureTextFor(it.id) }.orEmpty() }
                        val pagePreferHtml = pageThread?.let { conversationHtmlOverrides[it.id] } ?: pageAccount?.conversationHtml ?: true
                        val preview = pageThread?.let { threadPreviews[it.id]?.page }
                        // Whether the feed's "Move to" dialog is open.
                        var feedMoveOpen by remember(pageThread?.id) { mutableStateOf(false) }
                        val pageMessages = if (active) visibleThreadMessages() else preview?.messages.orEmpty()
                        val pageCursor = if (active) messageCursor else preview?.nextCursor.orEmpty()
                        // Only the open conversation quotes into a reply; the pages beside
                        // it are previews.
                        CompositionLocalProvider(
                            LocalSelectionQuoter provides
                                pageThread
                                    ?.takeIf { active && !threadIdIsRss(it.id) }
                                    ?.let { SelectionQuoter { message, selection, fromReader -> quoteSelectionInReply(message, selection, fromReader) } },
                            LocalReplyFromBar provides
                                pageThread?.takeIf { active && !threadIdIsRss(it.id) }?.let { ::chooseReplyTarget },
                            LocalSwipeMessageToReply provides swipeMessageToReply,
                            LocalShowSenderImages provides showSenderImages,
                            LocalQuickReplyFocusRequest provides quickReplyFocusRequest.takeIf { active },
                            LocalOwnSignature provides ownSignature,
                        ) {
                            ThreadScreen(
                                active = active,
                                markAsReadAfter = markAsReadAfter,
                                autoReadActive = threadOpen && active,
                                modifier = Modifier.graphicsLayer { translationX = threadSwipe.offsetPx + slot * size.width },
                                thread = pageThread,
                                messages = pageMessages,
                                accountEmail = pageAccount?.email.orEmpty(),
                                wallpaperPresetId = pageAccount?.chatWallpaperPresetId.orEmpty(),
                                wallpaperCustomUrl =
                                    pageAccount
                                        ?.takeIf { it.chatWallpaperKind == "custom" }
                                        ?.chatWallpaperUrl
                                        .orEmpty(),
                                preferHtml = pagePreferHtml,
                                onPreferHtmlChange = { preferHtml ->
                                    // This conversation only: the account's setting stays
                                    // the default for the others.
                                    pageThread?.id?.let { threadId ->
                                        conversationHtmlOverrides = conversationHtmlOverrides + (threadId to preferHtml)
                                    }
                                },
                                onBack = popAppBack,
                                toolbarCallbacks = threadToolbarCallbacks(pageThread, active, popAppBack),
                                feed = threadFeedActions(pageThread, active, tr("feeds.allFeeds"), feedMoveOpen, { feedMoveOpen = it }, popAppBack),
                                // The "All" card is no feed either: its archive would remove nothing.
                                isRssArticle =
                                    pageThread?.let { threadIdIsRss(it.id) && (it.rssItemKeys().isNotEmpty() || threadIdIsAllFeeds(it.id)) } == true,
                                starrable = pageThread?.let { threadIdIsAllFeeds(it.id) } != true,
                                toolbar = conversationToolbar,
                                transfers = threadTransfers(active, popAppBack),
                                quickReply = quickReplyBar(pageThread, pageMessages, active, pickAttachmentInto),
                                canLoadOlder = pageCursor.isNotBlank(),
                                loadingOlder = active && loadingMoreMessages,
                                onLoadOlder = ::loadMoreThreadMessages,
                                conversationLayout = conversationLayout,
                                conversationFooter = if (active) effectiveConversationFooter() else conversationFooter,
                                conversationReplyTarget = conversationActionTarget(pageThread, pageMessages),
                                messageActions = threadMessageActions(popAppBack),
                                remoteContentPolicy =
                                    RemoteContentPolicy(
                                        // Feed accounts load remote content by definition —
                                        // a feed item is little else — which is what the
                                        // core defaults them to (see `load_remote_images`).
                                        accountAllows = pageAccount?.loadRemoteImages ?: false,
                                        allowedSenders = remoteImageSenders,
                                    ),
                                onAllowRemoteSender = { addr -> setRemoteImageSender(addr, true) },
                                onMessagesRead = ::markMessagesReadOnScroll,
                                onViewedToBottom = ::markThreadReadOnScroll,
                                snackbarHost = if (active) snackbarHost else previewSnackbarHost,
                                swipe = threadSwipe,
                                pull = pull,
                                onSwipeToPrevious = newerThread?.takeIf { swipeable }?.let { thread -> { browseToThread(thread) } },
                                onSwipeToNext = olderThread?.takeIf { swipeable }?.let { thread -> { browseToThread(thread) } },
                            )
                        }
                    }
                }
            }
        }
    }
}
