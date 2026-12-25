package jp.nonbili.meron.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import jp.nonbili.meron.shared.protocol.ChatHit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

private const val SEARCH_DELAY_MS = 250L
private const val SEARCH_AGAIN_MS = 1_000L

/** What was found for [query]. */
internal class FoundMessages(
    val query: String = "",
    val hits: List<ChatHit> = emptyList(),
    /** Whether there are older ones that were left out. */
    val more: Boolean = false,
    val error: String = "",
)

/** Messages with the words typed, looked up once the typing pauses, and again
 *  now and then while something changes. */
@Composable
internal fun rememberHits(
    chats: ChatsState,
    query: String,
    account: String,
    chat: Long = 0,
): FoundMessages {
    var found by remember { mutableStateOf(FoundMessages()) }
    LaunchedEffect(query, account, chat) {
        if (query.isEmpty()) {
            found = FoundMessages()
            return@LaunchedEffect
        }
        delay(SEARCH_DELAY_MS)
        while (true) {
            val changes = chats.changes
            found =
                try {
                    val page = chats.search(query, account, chat)
                    FoundMessages(query, page.hits, page.more)
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    FoundMessages(query, error = error.message.orEmpty())
                }
            do delay(SEARCH_AGAIN_MS) while (chats.changes == changes)
        }
    }
    return found
}

/** Going through the messages of a chat that have the words looked for, from
 *  the newest one up. */
internal class ChatSearch(
    private val onShow: (Long) -> Unit,
) {
    var open by mutableStateOf(false)
        private set
    var typed by mutableStateOf("")
    val query get() = typed.trim()

    private var found by mutableStateOf(FoundMessages())
    private var current by mutableStateOf(0L)

    /** The query whose first message was shown. */
    private var answered = ""

    /** None while they are of an earlier query. */
    private val hits get() = if (query.isNotEmpty() && found.query == query) found.hits else emptyList()
    private val at get() = hits.indexOfFirst { it.messageId == current }

    val canStep get() = hits.isNotEmpty()
    val label get() = if (query.isEmpty() || found.query != query) "" else "${at + 1}/${hits.size}${if (found.more) "+" else ""}"

    fun begin() {
        open = true
    }

    fun close() {
        open = false
        typed = ""
        startOver()
    }

    private fun startOver() {
        answered = ""
        current = 0
    }

    fun take(found: FoundMessages) {
        this.found = found
        if (query.isEmpty()) startOver()
        // Once for each query: what comes in later must not move the chat.
        if (query.isEmpty() || found.query != query || answered == query) return
        answered = query
        // More letters of the same word can still be in the same message.
        if (at < 0) hits.firstOrNull()?.let { go(it.messageId) }
    }

    /** Go to an older message, or with -1 to a newer one, and around at the end. */
    fun step(by: Int) {
        if (hits.isEmpty()) return
        go(hits[if (at < 0) 0 else (at + by).mod(hits.size)].messageId)
    }

    private fun go(id: Long) {
        current = id
        onShow(id)
    }
}

/** The search of an open chat, which reads what it finds while it is open. */
@Composable
internal fun rememberChatSearch(
    chats: ChatsState,
    timeline: ChatTimeline,
): ChatSearch {
    val search = remember(timeline) { ChatSearch(timeline::goTo) }
    val found = rememberHits(chats, search.query, timeline.ref.accountId, timeline.ref.id)
    LaunchedEffect(found, search.query) {
        search.take(found)
        if (found.error.isNotEmpty() && found.query == search.query) chats.say(found.error)
    }
    return search
}

@Composable
internal fun ChatSearchChip(
    search: ChatSearch,
    modifier: Modifier = Modifier,
) = ConversationSearchChip(
    query = search.typed,
    onQueryChange = { search.typed = it },
    matchLabel = search.label,
    canNavigate = search.canStep,
    onPrevious = { search.step(1) },
    onNext = { search.step(-1) },
    modifier = modifier,
    placeholder = chatText("searchInChat"),
    onSearch = { search.step(1) },
)
