package jp.nonbili.meron.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.threadIdIsRss

// How long after open the list keeps re-anchoring to the target message while
// asynchronously measured bubbles (HTML bodies in WebViews) settle.
internal const val THREAD_OPEN_ANCHOR_WINDOW_MS = 2_000L

/** How long a sent reply's end follow waits at most for the reply to settle
 *  (sent, and swapped for its stored copy) before it lets go. */
internal const val SEND_FOLLOW_MAX_MS = 30_000L

// A message to hold at the top of the conversation viewport while item sizes
// settle, held by id because list indices shift when an older page loads.
// `animated` distinguishes a move the reader asked for by tapping a message
// open, which reads better as a scroll, from the silent positioning done when a
// thread opens.
internal data class ThreadListAnchor(
    val messageId: String,
    val animated: Boolean,
)

// List index to land on when a thread opens: the first unread message, or the
// newest message when everything is read. The subject header is always item 0,
// followed by the load-older row when there is an older page. Returns null when
// the default top position is already correct.
internal fun threadOpenScrollIndex(
    messages: List<MessageBody>,
    hasLoadOlderRow: Boolean,
): Int? {
    if (messages.isEmpty()) return null
    val firstUnread = messages.indexOfFirst { it.unread }
    val target = if (firstUnread >= 0) firstUnread else messages.lastIndex
    // Nothing to scroll past: staying at the top leaves the full subject on
    // screen above the message. With an older page still to load, the
    // load-older row sits between them, so scroll past both headers instead —
    // landing on the row would auto-load the older page straight away.
    if (target == 0 && !hasLoadOlderRow) return null
    return target + threadHeaderItemCount(hasLoadOlderRow)
}

// List items rendered above the messages: the subject header, plus the
// load-older row when an older page can still be loaded.
internal fun threadHeaderItemCount(hasLoadOlderRow: Boolean): Int = if (hasLoadOlderRow) 2 else 1

// Where the load-older row sits when there is one: directly below the subject
// header. Scrolling far enough to bring it into view is what asks for the older
// page, so the watcher fires on any first-visible index at or above it.
internal const val THREAD_LOAD_OLDER_ITEM_INDEX = 1

// Geometry of one visible LazyColumn item, decoupled from compose types so the
// scroll-driven read marking below is unit-testable.
internal data class ListItemGeometry(
    val index: Int,
    val offset: Int,
    val size: Int,
)

internal data class BottomMessageAnchor(
    val messageIndex: Int,
    val bottomGapPx: Int,
)

/** The lowest message currently visible, plus its distance from the viewport
 * bottom. Captured before the keyboard resizes the conversation so that same
 * message can remain in the same bottom-relative position. */
internal fun bottomVisibleMessageAnchor(
    visible: List<ListItemGeometry>,
    headerItemCount: Int,
    messageCount: Int,
    viewportStartOffset: Int,
    viewportEndOffset: Int,
): BottomMessageAnchor? =
    visible
        .filter { item ->
            item.index in headerItemCount until (headerItemCount + messageCount) &&
                item.offset < viewportEndOffset &&
                item.offset + item.size > viewportStartOffset
        }.maxByOrNull { it.offset + it.size }
        ?.let { item ->
            BottomMessageAnchor(
                messageIndex = item.index - headerItemCount,
                bottomGapPx = (viewportEndOffset - (item.offset + item.size)).coerceAtLeast(0),
            )
        }

internal data class ThreadScrollSnapshot(
    val firstVisibleIndex: Int,
    val visible: List<ListItemGeometry>,
    val totalItemCount: Int,
    val viewportEndOffset: Int,
    // The list item keys of [visible], in the same order.
    val visibleKeys: List<Any> = emptyList(),
)

// Whether a measured layout is of these messages: a list just changed (an older
// page loaded, the load-older row gone) is observed before it is laid out
// again, and the old indices would then name different messages.
internal fun layoutMatchesMessages(
    snapshot: ThreadScrollSnapshot,
    headerItemCount: Int,
    messageIds: List<String>,
): Boolean {
    if (snapshot.totalItemCount != headerItemCount + messageIds.size + 1) return false
    return snapshot.visible.indices.all { i ->
        val messageIndex = snapshot.visible[i].index - headerItemCount
        messageIndex !in messageIds.indices || snapshot.visibleKeys.getOrNull(i) == messageIds[messageIndex]
    }
}

// Ids of messages that just went from read to unread — the reader picking
// "Mark as unread" on a message that is very likely still on screen. Scroll
// marking has to leave those alone until they scroll away, or the action undoes
// itself on the next layout change. A message first seen already unread (no
// entry in `previousUnread`) is not one of these: it is simply an unread
// message the thread arrived with, and reading it marks it read as usual.
// Mirrors collectManualUnreadIds on desktop.
internal fun manualUnreadIds(
    messages: List<MessageBody>,
    previousUnread: Map<String, Boolean>,
): List<String> = messages.filter { it.unread && previousUnread[it.id] == false }.map { it.id }

// Indices (into the message list) of the messages that count as read from where
// the list sits: their top has passed above the viewport, so the reader scrolled
// through them; their bottom came into view, so all of them has been on screen;
// or they fill at least half of the viewport, so they are what the reader is
// looking at — a message taller than the screen opened at its top. A bubble
// merely peeking in from the bottom is the next message waiting its turn, not
// one that was read. Mirrors isMessageRead on desktop.
//
// `headerItemCount` counts the list items above the messages (see
// threadHeaderItemCount). `topSlackPx` is the grace on the top edge: unlike desktop, which lands
// its open anchor 24px below the edge, mobile scrolls the anchored item flush
// to it, so a pixel of rounding must not read as "scrolled past".
internal fun readMessageIndices(
    visible: List<ListItemGeometry>,
    firstVisibleIndex: Int,
    headerItemCount: Int,
    messageCount: Int,
    topSlackPx: Int,
    viewportEndOffset: Int,
): List<Int> {
    val read = mutableListOf<Int>()
    for (messageIndex in 0 until messageCount) {
        val itemIndex = messageIndex + headerItemCount
        val geometry = visible.firstOrNull { it.index == itemIndex }
        val isRead =
            if (geometry != null) {
                val end = geometry.offset + geometry.size
                val shown = minOf(end, viewportEndOffset) - maxOf(geometry.offset, 0)
                geometry.offset < -topSlackPx ||
                    end <= viewportEndOffset ||
                    // A viewport covered entirely (by the reply card) shows nothing to fill.
                    (viewportEndOffset > 0 && shown * 2 >= viewportEndOffset)
            } else {
                // Not in the visible window: above it means read, below it means
                // the reader has not reached it yet.
                itemIndex < firstVisibleIndex
            }
        if (isRead) read += messageIndex
    }
    return read
}

// Index (into the message list) of the message whose header the conversation
// should pin at the top of the viewport: the expanded message the reader is in
// the middle of, i.e. the one whose card straddles the top edge. Reading a
// message taller than the screen otherwise hides the header that collapses it.
// `minRemainingPx` keeps the pin off a card that is all but scrolled away —
// pinning a header over the message below it would only mislead.
internal fun pinnedHeaderMessageIndex(
    visible: List<ListItemGeometry>,
    headerItemCount: Int,
    messageCount: Int,
    viewportStartOffset: Int,
    minRemainingPx: Int,
    expanded: (Int) -> Boolean,
): Int? {
    for (geometry in visible) {
        val messageIndex = geometry.index - headerItemCount
        if (messageIndex < 0 || messageIndex >= messageCount) continue
        if (geometry.offset >= viewportStartOffset) continue
        if (geometry.offset + geometry.size < viewportStartOffset + minRemainingPx) continue
        return if (expanded(messageIndex)) messageIndex else null
    }
    return null
}

// True when the last list item is visible with its bottom within
// `bottomSlackPx` of the viewport end — desktop's "remaining <= 160" rule for
// marking the whole thread read.
internal fun listViewedToBottom(
    visible: List<ListItemGeometry>,
    totalItemCount: Int,
    viewportEndOffset: Int,
    bottomSlackPx: Int,
): Boolean {
    if (totalItemCount <= 0) return false
    val last = visible.lastOrNull() ?: return false
    if (last.index != totalItemCount - 1) return false
    return last.offset + last.size <= viewportEndOffset + bottomSlackPx
}

// Move a card's unread count by `delta` messages, keeping `unread` in step.
// Thread summaries carry the authoritative unread-message count, including
// messages on older pages that are not loaded in the conversation, so the card
// moves relative to that count rather than being derived from the rendered
// messages.
internal fun threadWithUnreadDelta(
    thread: ThreadSummary,
    delta: Int,
): ThreadSummary {
    val current = if (thread.unread) thread.unreadCount.coerceAtLeast(1) else 0
    val next = (current + delta).coerceAtLeast(0)
    return thread.copy(unread = next > 0, unreadCount = next)
}

internal fun threadMessageSearchText(message: MessageBody): String =
    listOf(
        message.subject,
        message.from,
        message.fromAddr,
        message.to,
        message.cc,
        message.body,
        message.bodyHtml.replace(Regex("<[^>]+>"), " "),
        message.attachments.joinToString(" ") { it.filename },
    ).joinToString(" ").lowercase()

/** The catalog key naming what deleting a thread in a folder of [folderRole]
 * does. The core gives the drafts and trash roles only to the folders its
 * delete empties in place, localized names included, so a folder's name is no
 * guide: "Projects/Trash" is plain, and deleting there moves to Trash. */
internal fun threadDeleteActionKey(folderRole: String): String =
    when (folderRole) {
        "drafts" -> "threads.actions.discardDraft"
        "trash" -> "threads.actions.deleteForever"
        else -> "threads.actions.moveToTrash"
    }

/** The catalog key naming what deleting all of [threads] does, or null when
 * there is nothing to delete (deleting skips feeds). Drafts and Trash both go
 * for good, so a mix of them is "Delete forever"; plain "Delete" is for some
 * going to Trash and some going for good. */
internal fun threadsDeleteActionKey(threads: List<ThreadSummary>): String? {
    val keys =
        threads
            .filterNot { threadIdIsRss(it.backendThreadId()) }
            .map { threadDeleteActionKey(it.folderRole) }
            .toSet()
    return when {
        keys.isEmpty() -> null
        keys.size == 1 -> keys.single()
        "threads.actions.moveToTrash" in keys -> "buttons.delete"
        else -> "threads.actions.deleteForever"
    }
}

/** The catalog key for having deleted a thread in a folder of [folderRole];
 * takes a `count`. */
internal fun threadDeletedStatusKey(folderRole: String): String =
    when (threadDeleteActionKey(folderRole)) {
        "threads.actions.discardDraft" -> "mail.toast.draftDiscarded"
        "threads.actions.deleteForever" -> "mail.toast.deletedCount"
        else -> "mail.toast.threadMovedToTrash"
    }

internal fun messagePlainText(message: MessageBody): String =
    message.body
        .ifBlank {
            message.bodyHtml
                .replace(Regex("<br\\s*/?>", RegexOption.IGNORE_CASE), "\n")
                .replace(Regex("</p>", RegexOption.IGNORE_CASE), "\n")
                .replace(Regex("<[^>]+>"), " ")
                .replace(Regex("[ \\t]+"), " ")
                .trim()
        }.ifBlank { "(no content)" }

internal fun conversationParticipants(
    messages: List<MessageBody>,
    ownEmail: String,
    isRss: Boolean,
): List<ConversationParticipant> {
    if (isRss) return emptyList()

    data class MutableParticipant(
        var name: String,
        val email: String,
        var count: Int,
        val isSelf: Boolean,
    )
    val own = ownEmail.trim().lowercase()
    val byEmail = linkedMapOf<String, MutableParticipant>()

    fun add(
        name: String,
        email: String,
    ) {
        val normalized = email.trim().trim('<', '>', ',', ';').lowercase()
        if (normalized.isBlank() || !normalized.contains("@")) return
        val existing = byEmail[normalized]
        if (existing != null) {
            existing.count += 1
            if ((existing.name.isBlank() || existing.name == existing.email) && name.isNotBlank() && name != email) {
                existing.name = name
            }
        } else {
            byEmail[normalized] =
                MutableParticipant(
                    name = name.takeIf { it.isNotBlank() && it != email } ?: normalized,
                    email = normalized,
                    count = 1,
                    isSelf = normalized == own,
                )
        }
    }

    messages.forEach { message ->
        add(message.from, message.fromAddr.ifBlank { message.from })
        parseAddressList(message.to).forEach { (name, email) -> add(name, email) }
        parseAddressList(message.cc).forEach { (name, email) -> add(name, email) }
    }
    return byEmail.values
        .map { ConversationParticipant(it.name, it.email, it.count, it.isSelf) }
        .sortedWith(compareBy<ConversationParticipant> { it.isSelf }.thenByDescending { it.count })
}

// One entry of an address header: the name a chip shows, the address shown
// under it (blank when the name already is the address), and the full
// `Name <addr>` text tapping it copies.
internal data class AddressChipItem(
    val display: String,
    val email: String,
    val full: String,
)

internal fun addressChipItems(rawList: String): List<AddressChipItem> =
    jp.nonbili.meron.shared.splitAddressList(rawList, allowSemicolon = true).mapNotNull { raw ->
        val entry = raw.trim()
        if (entry.isBlank()) return@mapNotNull null
        val bracket = Regex("""^(.*)<([^>]+)>$""").matchEntire(entry)
        if (bracket == null) return@mapNotNull AddressChipItem(entry, "", entry)
        val address = bracket.groupValues[2].trim()
        val name =
            jp.nonbili.meron.shared
                .unquoteDisplayName(bracket.groupValues[1])
        if (name.isBlank() || name.equals(address, ignoreCase = true)) {
            AddressChipItem(address, "", entry)
        } else {
            AddressChipItem(name, address, entry)
        }
    }

// The sender as a single address header, so it renders like To/Cc do.
internal fun fullFromAddress(message: MessageBody): String {
    val name = message.from.trim()
    val addr = message.fromAddr.trim()
    return when {
        addr.isBlank() -> name
        name.isBlank() || name.equals(addr, ignoreCase = true) -> addr
        name.contains('<') -> name
        else -> "$name <$addr>"
    }
}

internal fun parseAddressList(value: String): List<Pair<String, String>> {
    if (value.isBlank()) return emptyList()
    return jp.nonbili.meron.shared.splitAddressList(value, allowSemicolon = true).mapNotNull { raw ->
        val entry = raw.trim()
        if (entry.isBlank()) return@mapNotNull null
        val bracket = Regex("""^(.*)<([^>]+)>$""").matchEntire(entry)
        if (bracket != null) {
            val name =
                jp.nonbili.meron.shared
                    .unquoteDisplayName(bracket.groupValues[1])
            val email = bracket.groupValues[2].trim()
            return@mapNotNull name to email
        }
        entry to entry
    }
}

internal fun highlightedMessageText(
    text: String,
    query: String,
    active: Boolean,
): AnnotatedString {
    if (query.isBlank()) return AnnotatedString(text)
    val lower = text.lowercase()
    val needle = query.lowercase()
    return buildAnnotatedString {
        var start = 0
        while (start < text.length) {
            val index = lower.indexOf(needle, start)
            if (index < 0) {
                append(text.substring(start))
                break
            }
            append(text.substring(start, index))
            withStyle(
                SpanStyle(
                    background = if (active) Color(0xFFFFD54F) else Color(0xFFFFECB3),
                    color = Color.Black,
                    fontWeight = FontWeight.SemiBold,
                ),
            ) {
                append(text.substring(index, index + needle.length))
            }
            start = index + needle.length
        }
    }
}

// Prefixed to the oldest and newest message ids, stands for "the view reached the bottom of
// the thread" among message ids in [ReadDwell], so marking the whole thread
// read waits out the delay too.
internal const val VIEWED_TO_BOTTOM_KEY = "\u0000viewed-to-bottom"

// The mark-as-read delay, per message: each id has to stay readable for
// `delayMs` in a row before it is due. Skimming past a message does not mark
// it, however long the thread has been open, and one that stops being readable
// before its time is up starts over the next time it is. Mirrors desktop's
// useAutoRead.ts.
internal class ReadDwell(
    private val delayMs: Long,
) {
    private val since = mutableMapOf<String, Long>()

    // The ids due to be marked now; each is returned once while it stays readable.
    fun update(
        readable: Collection<String>,
        nowMs: Long,
    ): List<String> {
        since.keys.retainAll(readable.toSet())
        val due = mutableListOf<String>()
        for (id in readable) {
            val start = since.getOrPut(id) { nowMs }
            if (start != DONE && nowMs - start >= delayMs) {
                due += id
                since[id] = DONE
            }
        }
        return due
    }

    // How long until the next pending id is due, or null when none is waiting.
    fun nextDueInMs(nowMs: Long): Long? =
        since.values
            .filter { it != DONE }
            .minOfOrNull { (it + delayMs - nowMs).coerceAtLeast(0) }

    private companion object {
        const val DONE = Long.MIN_VALUE
    }
}
