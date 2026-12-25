package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatEditParams
import jp.nonbili.meron.shared.protocol.ChatFetchParams
import jp.nonbili.meron.shared.protocol.ChatMember
import jp.nonbili.meron.shared.protocol.ChatMention
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatMessageParams
import jp.nonbili.meron.shared.protocol.ChatMessagesParams
import jp.nonbili.meron.shared.protocol.ChatPage
import jp.nonbili.meron.shared.protocol.ChatSendFile
import jp.nonbili.meron.shared.protocol.ChatSendParams
import jp.nonbili.meron.shared.protocol.CoreCommands
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import jp.nonbili.meron.shared.protocol.ChatDraft as KeptDraft

private const val PAGE = 50
private const val MAX_PAGE = 200

/** Enough to fill a tall screen. */
private const val SCREENFUL = 30

/** How far back a search result is looked for: 10,000 messages. */
private const val TARGET_PAGES = 50
private const val WAIT_MS = 20L

/** The words of a message. */
internal val ChatMessage.words get() = runs.joinToString("") { it.text }

/** The same without what spoilers hide, for where they can't be uncovered. */
internal val ChatMessage.maskedWords
    get() =
        runs.joinToString("") { run ->
            if ("spoiler" in run.styles) run.text.replace(Regex("\\S"), "▒") else run.text
        }

/** One opening of a chat, or of a thread in it. */
internal class ChatTimeline(
    private val chats: ChatsState,
    val ref: ChatRef,
    /** The thread that is shown alone, as its messages name it, or empty. */
    val thread: String,
    /** The message it was opened from. */
    val threadFrom: Long,
    known: Chat?,
) {
    /** What the list says of it too, unless it is in the other one, archived or not. */
    var chat by mutableStateOf(known)
        private set

    /** Newest first. */
    var messages by mutableStateOf(emptyList<ChatMessage>())
        private set

    /** Asks for the page after them; empty at the oldest one stored. */
    var next by mutableStateOf("")
        private set
    var missingNewest by mutableStateOf(false)
        private set
    var loading by mutableStateOf(false)
        private set
    var error by mutableStateOf("")
        private set

    /** The message to bring into view, once it is here. */
    var target by mutableStateOf(0L)

    /** Whether one is still being looked for. */
    var seeking by mutableStateOf(false)
        private set

    /** Whether the chat is seen at its end, rather than scrolled back. */
    var atEnd = true

    val draft = chats.draft(ref, thread)

    /** How many of the newest messages to show, if there are that many. */
    private var depth = PAGE

    /** The oldest message shown when `depth` was last reached: how far back
     *  someone reading there needs. */
    private var floor: Pair<Int, ChatMessage?> = 0 to null

    private val isOpen get() = chats.timeline === this
    private val reader = OneAtATime(chats.scope) { read() }

    /** Whether there is anything older to show or fetch. */
    val hasOlder get() = next.isNotEmpty() || (!chats.paused(ref.accountId) && messages.lastOrNull()?.missingBefore == true)

    private suspend fun page(
        before: String,
        limit: Int,
        thread: String = this.thread,
    ): ChatPage = chats.run(CoreCommands.chatMessages, ChatMessagesParams(ref.accountId, ref.id, before, thread, limit.toLong()))

    private suspend fun read() {
        if (!isOpen) return
        val depth = depth
        // Someone reading further back must not lose their place to newer messages.
        val oldest = if (atEnd || depth > floor.first) null else floor.second
        val reached = { message: ChatMessage -> oldest == null || message.id == oldest.id || message.date < oldest.date }
        val found = mutableListOf<ChatMessage>()
        var first: ChatPage? = null
        var before = ""
        do {
            val left = depth - found.size
            val page = page(before, if (left > 0) minOf(left, MAX_PAGE) else PAGE)
            if (!isOpen) return
            if (first == null) first = page
            found += page.messages
            before = page.next
        } while (before.isNotEmpty() && (found.size < depth || found.none(reached)))
        if (oldest == null) floor = depth to found.lastOrNull()
        first.draft?.let(draft::restore)
        chat = first.chat ?: chat
        messages = found
        next = before
        missingNewest = first.missingNewest
        error = ""
    }

    private suspend fun reload(depth: Int = PAGE) {
        this.depth = maxOf(this.depth, depth)
        reader.ask().await()?.let { throw it }
    }

    /** Read the chat again after something happened in it. */
    @OptIn(ExperimentalCoroutinesApi::class)
    fun refresh() {
        val reading = reader.ask()
        reading.invokeOnCompletion { failed ->
            if (failed == null) reading.getCompleted()?.let { if (isOpen) error = it.message.orEmpty() }
        }
    }

    private suspend fun whileLoading(work: suspend () -> Unit) {
        if (loading || !isOpen) return
        loading = true
        try {
            work()
            error = ""
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            error = failure.message.orEmpty()
        } finally {
            loading = false
        }
    }

    suspend fun load(target: Long) {
        seeking = target > 0
        whileLoading {
            reload()
            if (target > 0 && thread.isEmpty()) seek(target) else fetchWhatShows()
        }
        seeking = false
    }

    private var going: Job? = null

    /** Bring a message of this chat into view, however far back it is. */
    fun goTo(wanted: Long) {
        val before = going
        going =
            chats.scope.launch {
                before?.cancelAndJoin()
                if (messages.any { it.id == wanted }) {
                    target = wanted
                    return@launch
                }
                seeking = true
                try {
                    // Older messages may be on their way.
                    while (loading) delay(WAIT_MS)
                    whileLoading { seek(wanted) }
                } finally {
                    seeking = false
                }
            }
    }

    private suspend fun seek(wanted: Long) {
        val isWanted = { message: ChatMessage -> message.id == wanted }
        if (messages.none(isWanted)) {
            // Count how far back it is, and then show everything up to there.
            var seen = messages.size
            var before = next
            var at = -1
            var pages = 0
            while (at < 0 && before.isNotEmpty() && pages < TARGET_PAGES && isOpen) {
                val page = page(before, MAX_PAGE)
                val index = page.messages.indexOfFirst(isWanted)
                if (index >= 0) at = seen + index
                seen += page.messages.size
                before = page.next
                pages++
            }
            if (at >= 0) reload(at + PAGE)
        }
        if (!isOpen) return
        if (messages.any(isWanted)) target = wanted else chats.say(chats.words("notFound"))
    }

    /** Get what should show at once and isn't here. */
    suspend fun fillIn() = whileLoading(::fetchWhatShows)

    private suspend fun fetchWhatShows() {
        if (chats.paused(ref.accountId)) return
        if (thread.isNotEmpty()) {
            // Some of it may be missing without a sign of it.
            chats.run(CoreCommands.chatFetch, ChatFetchParams(ref.accountId, ref.id, thread = thread))
            reload()
            return
        }
        if (missingNewest) fetchMissing(0)
        // A first sync brings each chat's last message only.
        val oldest = messages.lastOrNull()
        if (isOpen && messages.size < SCREENFUL && oldest?.missingBefore == true) fetchMissing(oldest.id)
    }

    private suspend fun fetchMissing(before: Long) {
        if (chats.paused(ref.accountId)) return
        chats.run(CoreCommands.chatFetch, ChatFetchParams(ref.accountId, ref.id, before))
        if (isOpen) reload(messages.size + PAGE)
    }

    suspend fun loadOlder() =
        whileLoading {
            val oldest = messages.lastOrNull()
            if (next.isNotEmpty()) {
                reload(messages.size + PAGE)
            } else if (oldest?.missingBefore == true) {
                fetchMissing(oldest.id)
            }
        }

    /** Fill the hole right before a message; 0 for the one at the end. */
    suspend fun loadMissing(before: Long) = whileLoading { fetchMissing(before) }

    /** Tell the service that the chat is read up to its newest message. */
    suspend fun markRead() {
        val chat = chat ?: return
        // A thread isn't all there is to read.
        if (chat.unread == 0L || thread.isNotEmpty() || chats.paused(ref.accountId)) return
        // One still being sent has no place in the chat yet.
        val newest = messages.firstOrNull { it.state == "ok" || it.state == "undecryptable" } ?: return
        try {
            chats.run(CoreCommands.chatMarkRead, ChatMessageParams(ref.accountId, newest.id))
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Log.w("MeronChats", "couldn't mark as read", error)
        }
    }

    /** Send what was written, or change the message being edited into it. */
    suspend fun submit() {
        if (!draft.ready) return
        val editing = draft.editing
        whileSending { if (editing != null) edit(editing) else send() }
    }

    /** Send the recording that was just added, also while a message is being
     *  edited, which goes on. */
    suspend fun submitVoice() {
        if (draft.sending || draft.files.none { it.voice }) return
        whileSending { send() }
    }

    private suspend fun whileSending(work: suspend () -> Unit) {
        val draft = draft
        draft.sending = true
        try {
            work()
        } finally {
            draft.sending = false
        }
    }

    private suspend fun edit(message: ChatMessage) {
        val text = draft.edit.text
        val params =
            ChatEditParams(
                accountId = ref.accountId,
                messageId = message.id,
                text = text,
                markup = message.canRetype,
                mentions = draft.mentionsIn(text),
            )
        if (chats.command(CoreCommands.chatEdit, params) && draft.editing === message) draft.editing = null
    }

    private suspend fun send() {
        val text = draft.text.text
        val reply = draft.reply
        val files = draft.files
        val staged = mutableListOf<ChatSendFile>()
        try {
            for (file in files) {
                staged += ChatSendFile(chats.stage(file), file.name, file.mimeType, file.width, file.height, file.voice, file.durationMs)
            }
            val params =
                ChatSendParams(
                    accountId = ref.accountId,
                    chatId = ref.id,
                    text = text,
                    replyTo = reply?.id ?: 0,
                    thread = thread,
                    files = staged,
                    markup = true,
                    mentions = draft.mentionsIn(text),
                )
            if (!chats.command(CoreCommands.chatSend, params)) return
            draft.sent(text)
            if (draft.reply === reply) draft.reply = null
            draft.files = draft.files.filter { it !in files }
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            chats.say(error.message.orEmpty())
        } finally {
            // The core has its own copies.
            chats.unstage(staged.map { it.path })
        }
    }
}

/** A file to go with the next message. */
internal class ChatDraftFile(
    val name: String,
    val mimeType: String,
    val bytes: ByteArray,
    /** In pixels, or 0 for what is no picture. */
    val width: Int = 0,
    val height: Int = 0,
    /** Whether it was recorded here, to go as a voice message. */
    val voice: Boolean = false,
    val durationMs: Long = 0,
)

/** Some messages can't be typed again with all their formatting: only their
 *  words are changed then. */
internal val ChatMessage.canRetype get() = source.isNotEmpty() || words.isEmpty()

/** What is being written in a chat or a thread. */
internal class ChatDraft(
    private val onChange: () -> Unit = {},
) {
    var text by mutableStateOf(TextFieldValue())
        private set

    /** The same for the message being edited. */
    var edit by mutableStateOf(TextFieldValue())
        private set

    private var answered by mutableStateOf<ChatMessage?>(null)

    /** The message it is a reply to. */
    var reply: ChatMessage?
        get() = answered
        set(message) {
            if (message === answered) return
            answered = message
            changed()
        }
    var files by mutableStateOf(emptyList<ChatDraftFile>())
    var sending by mutableStateOf(false)

    /** Whom the names in the text mean. */
    private var mentions = emptyList<ChatMention>()

    /** Whether it is newer here than what the core has. */
    private var known by mutableStateOf(false)

    /** Its words, or null while only the core has them. */
    val words get() = if (known) text.text else null

    private fun changed() {
        known = true
        onChange()
    }

    /** Take up what the core kept, unless something was written here since. */
    fun restore(kept: KeptDraft) {
        if (known) return
        known = true
        text = TextFieldValue(kept.text, TextRange(kept.text.length))
        mentions = kept.mentions
        answered = kept.replyTo
    }

    private var edited by mutableStateOf<ChatMessage?>(null)
    var editing: ChatMessage?
        get() = edited
        set(message) {
            edited = message
            val text = message?.source?.ifEmpty { message.words }.orEmpty()
            edit = TextFieldValue(text, TextRange(text.length))
        }

    val shown get() = if (editing == null) text else edit

    /** Whether there is nothing to send or change yet. */
    val isEmpty get() = editing == null && shown.text.isBlank() && files.isEmpty()

    val ready
        get() = !sending && (shown.text.isNotBlank() || (editing == null && files.isNotEmpty()))

    fun write(value: TextFieldValue) {
        val before = text.text
        if (editing == null) text = value else edit = value
        // A name that was taken out again doesn't mean anybody when typed later.
        mentions = mentions.filter { it.text in text.text || it.text in edit.text }
        // The caret alone is nothing to keep.
        if (text.text != before) changed()
    }

    /** Take out what was sent; more may have been typed meanwhile. */
    fun sent(words: String) {
        val rest = text.text.removePrefix(words)
        if (rest != text.text || words.isEmpty()) text = TextFieldValue(rest, TextRange(rest.length))
        mentions = mentions.filter { it.text in edit.text }
        changed()
    }

    /** Put a member's name where it was being typed, from [start] on. */
    fun mention(
        member: ChatMember,
        start: Int,
    ) {
        if (member.id.isNotEmpty()) mentions = mentions.filter { it.text != member.text } + ChatMention(member.text, member.id)
        val now = shown
        val end = now.selection.start.coerceAtLeast(start)
        val put = "${member.text} "
        val changed = now.text.replaceRange(start, end, put)
        val kept = mentions
        write(TextFieldValue(changed, TextRange(start + put.length)))
        mentions = kept
    }

    fun mentionsIn(text: String): List<ChatMention> = mentions.filter { it.text in text }
}

private val typedMention = Regex("""(?:^|[\s(\[{<"'*_~|\u2E80-\uFFFF])@([^\s@]{0,40})$""")

/** The name being typed at the caret, and where its `@` is. */
internal fun mentionAt(value: TextFieldValue): Pair<Int, String>? {
    if (!value.selection.collapsed) return null
    val typed = typedMention.find(value.text.take(value.selection.start))?.groupValues?.get(1) ?: return null
    return value.selection.start - typed.length - 1 to typed
}
