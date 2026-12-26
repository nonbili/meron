package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatAccount
import jp.nonbili.meron.shared.protocol.ChatAnswerParams
import jp.nonbili.meron.shared.protocol.ChatDownloadParams
import jp.nonbili.meron.shared.protocol.ChatFolder
import jp.nonbili.meron.shared.protocol.ChatHits
import jp.nonbili.meron.shared.protocol.ChatJoinParams
import jp.nonbili.meron.shared.protocol.ChatLeaveParams
import jp.nonbili.meron.shared.protocol.ChatListParams
import jp.nonbili.meron.shared.protocol.ChatMedia
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatSaveDraftParams
import jp.nonbili.meron.shared.protocol.ChatSearchParams
import jp.nonbili.meron.shared.protocol.ChatSetAccountParams
import jp.nonbili.meron.shared.protocol.ChatSetParams
import jp.nonbili.meron.shared.protocol.ChatSignInParams
import jp.nonbili.meron.shared.protocol.ChatSignInStep
import jp.nonbili.meron.shared.protocol.ChatSignOutParams
import jp.nonbili.meron.shared.protocol.ChatWriteToParams
import jp.nonbili.meron.shared.protocol.CoreCommand
import jp.nonbili.meron.shared.protocol.CoreCommands
import jp.nonbili.meron.shared.protocol.NoParams
import jp.nonbili.meron.shared.protocol.call
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Where a chat is: its id is its account's own. */
internal data class ChatRef(
    val accountId: String,
    val id: Long,
)

internal val Chat.ref get() = ChatRef(accountId, id)

/** Whether it is up to the user to let a chat in: an invitation, or a stranger
 *  who wrote first. */
internal val Chat.waiting get() = invited || request

/** What a chat adds to its account's badge, where an invitation counts as one. */
internal val Chat.news: Long
    get() =
        when {
            invited -> 1
            muted -> 0
            mentionsOnly -> minOf(unread, unreadMentions)
            else -> unread
        }

/** Whether having its device verified is still to be done. */
internal val ChatAccount.canCompare get() = trust == "unverified" || trust == "asked"

private const val TYPING_MS = 6_000L

/** How long after the last change a draft is saved. */
private const val SAVE_AFTER_MS = 500L

@Serializable
private data class ChatEventDetail(
    @kotlinx.serialization.SerialName("account_id") val accountId: String = "",
    @kotlinx.serialization.SerialName("chat_ids") val chatIds: List<Long> = emptyList(),
    @kotlinx.serialization.SerialName("chat_id") val chatId: Long = 0,
    val name: String = "",
    val text: String = "",
    val reason: String = "",
)

private val eventJson =
    Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

/** Runs [work] one at a time. All who ask while it runs share the next run, so
 *  that results come in order, and come even while everything keeps changing. */
internal class OneAtATime(
    private val scope: CoroutineScope,
    private val work: suspend () -> Unit,
) {
    private var running: Deferred<Throwable?>? = null
    private var next: Deferred<Throwable?>? = null

    /** What went wrong, if anything did, once it has run. */
    fun ask(): Deferred<Throwable?> {
        next?.let { return it }
        val before = running
        val mine =
            scope.async(start = CoroutineStart.LAZY) {
                before?.join()
                running = next
                next = null
                try {
                    work()
                    null
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    error
                }
            }
        next = mine
        mine.start()
        return mine
    }
}

/** An attachment that isn't here yet: on its way, or why it can't be had. */
internal data class ChatDownload(
    val busy: Boolean,
    val error: String = "",
)

/** Chats on other services (Telegram, Signal, Matrix). Mail shown as a
 *  conversation has its own state, `MeronMobileState`. Only touched on the main
 *  thread. */
internal class ChatsState(
    private val core: MeronCore,
    val scope: CoroutineScope,
    private val text: (String, Map<String, Any?>) -> String,
    /** Tells the user something in passing. */
    val say: (String) -> Unit,
    /** Plays the sounds in messages; null where only other apps can. */
    val sounds: SoundPlayback? = null,
    private val writeTemporary: (ByteArray) -> String = ::writeTemporaryBytes,
) {
    /** The services an account can be added on; none where chat isn't available. */
    var services by mutableStateOf(emptyList<String>())
    var accounts by mutableStateOf(emptyList<ChatAccount>())

    /** The account whose chats are listed, or empty for all of them. */
    var account by mutableStateOf("")
        private set

    /** Every account's chats, or null until loaded. */
    var list by mutableStateOf<List<Chat>?>(null)
        private set
    var folders by mutableStateOf(emptyList<ChatFolder>())
        private set
    var folder by mutableStateOf<ChatRef?>(null)
    var archived by mutableStateOf(false)
        private set

    /** Whether only the chats that wait for an answer are listed. */
    var requests by mutableStateOf(false)
    var loadError by mutableStateOf("")
        private set

    /** The open chat. */
    var timeline by mutableStateOf<ChatTimeline?>(null)
        private set

    /** Counts the times something changed in any chat. */
    var changes by mutableStateOf(0)
        private set

    /** Who is typing in each chat; empty for somebody without a name. */
    val typing = mutableStateMapOf<ChatRef, String>()
    private val typingEnds = mutableMapOf<ChatRef, Job>()

    /** What is being written in each chat. The core keeps it for the next start,
     *  except for files. */
    private val drafts = mutableStateMapOf<String, ChatDraft>()

    /** The drafts about to be saved. */
    private val saves = mutableMapOf<String, Job>()

    /** One after the other, so that an older text never replaces a newer one. */
    private val saving = Mutex()

    val downloads = mutableStateMapOf<String, ChatDownload>()
    private val running = mutableMapOf<String, CompletableDeferred<String>>()

    private val accountsReader =
        OneAtATime(scope) {
            val paused = accounts.filter { it.paused }.map { it.id }
            val found = run(CoreCommands.chatAccounts, NoParams)
            services = found.services
            accounts = found.accounts
            if (accounts.none { it.id == account }) account = ""
            for (one in accounts) if (!one.paused && one.id in paused) resumed(one.id)
        }

    private val listReader =
        OneAtATime(scope) {
            val wanted = archived
            try {
                val found = run(CoreCommands.chatList, ChatListParams(archived = wanted))
                if (archived == wanted) {
                    list = found.chats
                    folders = found.folders
                    loadError = ""
                }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                if (archived == wanted) loadError = error.message.orEmpty()
            }
        }

    /** Put a file where the core can send it from: what it goes by there. A
     *  server takes it first. */
    suspend fun stage(file: ChatDraftFile): String = withContext(ioDispatcher) { core.remote?.stageFile(file.bytes, file.name, file.mimeType) ?: writeTemporary(file.bytes) }

    /** Files that [stage] put somewhere are done with. */
    suspend fun unstage(files: List<String>) {
        if (files.isEmpty()) return
        withContext(ioDispatcher + NonCancellable) {
            val remote = core.remote
            // A server drops them by itself after a while.
            if (remote != null) runCatching { remote.releaseFiles(files) } else files.forEach(::deleteTemporaryBytes)
        }
    }

    suspend fun <P, R> run(
        command: CoreCommand<P, R>,
        params: P,
    ): R = withContext(ioDispatcher) { core.call(command, params) }

    fun words(
        key: String,
        args: Map<String, Any?> = emptyMap(),
    ): String = text("chats.$key", args)

    /** A string by its whole key. */
    fun phrase(key: String): String = text(key, emptyMap())

    fun account(id: String): ChatAccount? = accounts.firstOrNull { it.id == id }

    /** Whether the user has disconnected an account: it can only be read. */
    fun paused(accountId: String): Boolean = account(accountId)?.paused == true

    /** The one account whose chats are listed, or null for several. */
    val listedAccount: ChatAccount?
        get() = accounts.singleOrNull() ?: account(account)

    /** What the drawer shows. */
    val unread: Long get() = accounts.filterNot { it.muted }.sumOf { it.unread }

    fun reload() {
        accountsReader.ask()
        listReader.ask()
    }

    /** Read again what events that were missed may have changed. */
    fun catchUp() {
        reload()
        changes++
        timeline?.refresh()
    }

    /** Wait for the accounts to be read. */
    suspend fun loadAccounts() {
        accountsReader.ask().await()
    }

    suspend fun loadList() {
        listReader.ask().await()
    }

    fun showAccount(id: String) {
        if (id == account) return
        account = id
        folder = null
        requests = false
        if (archived) showArchived(false)
    }

    fun showArchived(on: Boolean) {
        archived = on
        list = null
        listReader.ask()
    }

    fun draft(
        chat: ChatRef,
        thread: String,
    ): ChatDraft {
        val key = "${chat.accountId}:${chat.id}#$thread"
        return drafts.getOrPut(key) { ChatDraft { save(key, chat, thread) } }
    }

    /** What was written in a chat and not sent, for a line in a list. */
    fun unsent(chat: Chat): String = if (chat.canSend) (drafts["${chat.accountId}:${chat.id}#"]?.words ?: chat.draft).trim().replace('\n', ' ') else ""

    /** Save a draft that was changed, in a moment. */
    private fun save(
        key: String,
        chat: ChatRef,
        thread: String,
    ) {
        saves[key]?.cancel()
        saves[key] =
            scope.launch {
                delay(SAVE_AFTER_MS)
                // Once begun it is finished: a later one waits for it.
                saves.remove(key)
                saving.withLock {
                    val draft = drafts[key] ?: return@withLock
                    val text = draft.text.text
                    val params = ChatSaveDraftParams(chat.accountId, chat.id, thread, text, draft.reply?.id ?: 0, draft.mentionsIn(text))
                    try {
                        run(CoreCommands.chatSaveDraft, params)
                    } catch (error: CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        // It is still here, and saved again with the next change.
                        Log.w("MeronChats", "couldn't save a draft", error)
                    }
                }
            }
    }

    /** Open a chat, at its newest message or at [target], or only the thread
     *  that a message is in or begins. */
    fun open(
        chat: ChatRef,
        target: Long = 0,
        within: ChatMessage? = null,
    ) {
        val known = timeline?.takeIf { it.ref == chat }?.chat ?: list?.firstOrNull { it.ref == chat }
        val opened = ChatTimeline(this, chat, within?.thread.orEmpty(), within?.id ?: 0, known)
        timeline = opened
        scope.launch { opened.load(target) }
    }

    /** Leave the thread for its chat, or the chat. */
    fun back() {
        val open = timeline ?: return
        if (open.thread.isEmpty()) timeline = null else open(open.ref, open.threadFrom)
    }

    fun close(chat: ChatRef) {
        if (timeline?.ref == chat) timeline = null
    }

    /** Go on where pausing an account left off. */
    private fun resumed(accountId: String) {
        downloads.keys.filter { it.startsWith("$accountId:") && downloads[it]?.busy == false }.forEach(downloads::remove)
        timeline?.takeIf { it.ref.accountId == accountId }?.let { open -> scope.launch { open.fillIn() } }
    }

    /** Send a command, and show its outcome at once. Whether it was accepted. */
    suspend fun <P, R> command(
        command: CoreCommand<P, R>,
        params: P,
    ): Boolean {
        try {
            run(command, params)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            say(error.message.orEmpty())
            return false
        }
        timeline?.refresh()
        return true
    }

    /** Change where a chat is listed, or whether it is announced. */
    suspend fun set(params: ChatSetParams) {
        command(CoreCommands.chatSet, params)
        loadList()
    }

    suspend fun leave(chat: Chat) {
        if (!command(CoreCommands.chatLeave, ChatLeaveParams(chat.accountId, chat.id))) return
        close(chat.ref)
        loadList()
    }

    /** Join a chat this account was invited to or take up one that a stranger
     *  began, or turn it down. */
    suspend fun answer(
        chat: Chat,
        accept: Boolean,
        block: Boolean = false,
    ) {
        if (!command(CoreCommands.chatAnswerInvitation, ChatAnswerParams(chat.accountId, chat.id, accept, block))) return
        loadList()
        // A space is no chat once joined.
        if (!accept || list.orEmpty().none { it.ref == chat.ref }) close(chat.ref)
    }

    /** Join a chat by its address or a link to it, or begin one with a person
     *  by theirs, and open it. False for a space, which isn't one. */
    suspend fun join(
        accountId: String,
        address: String,
    ): Boolean {
        val joined = run(CoreCommands.chatJoin, ChatJoinParams(accountId, address)).chatId
        loadList()
        if (joined != 0L) open(ChatRef(accountId, joined))
        return joined != 0L
    }

    /** Show the chat with somebody, and begin it if there is none. */
    suspend fun writeTo(person: ChatPerson) {
        val found = run(CoreCommands.chatWriteTo, ChatWriteToParams(person.accountId, person.actor)).chatId
        loadList()
        open(ChatRef(person.accountId, found))
    }

    /** Whether a chat has members to list: those of a channel only its admins see. */
    fun hasMembers(chat: Chat): Boolean = chat.kind == "group" && chat.joined && !chat.invited && !paused(chat.accountId)

    /** Change how Meron treats an account, on this device only. */
    suspend fun setAccount(params: ChatSetAccountParams) {
        command(CoreCommands.chatSetAccount, params)
        loadAccounts()
    }

    suspend fun signOut(
        accountId: String,
        anyway: Boolean,
    ) {
        run(CoreCommands.chatSignOut, ChatSignOutParams(accountId, anyway))
        if (timeline?.ref?.accountId == accountId) timeline = null
        drafts.keys.filter { it.startsWith("$accountId:") }.forEach(drafts::remove)
        loadAccounts()
        loadList()
    }

    suspend fun signIn(
        input: String,
        service: String = "",
        attempt: String = "",
        value: String = "",
    ): ChatSignInStep = run(CoreCommands.chatSignIn, ChatSignInParams(input, service, attempt, value))

    /** Give a sign-in up; nothing waits for it. */
    fun abandon(attempt: String) {
        if (attempt.isEmpty()) return
        scope.launch { runCatching { signIn("cancel", attempt = attempt) } }
    }

    /** Find messages in an account's chats, in all without one, or only in one chat. */
    suspend fun search(
        query: String,
        accountId: String,
        chatId: Long = 0,
    ): ChatHits = run(CoreCommands.chatSearch, ChatSearchParams(accountId = accountId, chatId = chatId, query = query))

    fun downloadKey(
        accountId: String,
        messageId: Long,
        index: Int,
        media: ChatMedia,
    ): String = "$accountId:$messageId:$index:${media.id}"

    /** Fetch an attachment. What it is found under in `/media/`, or empty if it
     *  can't be had, which [downloads] says why. */
    suspend fun download(
        accountId: String,
        messageId: Long,
        index: Int,
        media: ChatMedia,
    ): String {
        if (media.file.isNotEmpty()) return media.file
        val key = downloadKey(accountId, messageId, index, media)
        running[key]?.let { return it.await() }
        val done = CompletableDeferred<String>()
        running[key] = done
        downloads[key] = ChatDownload(busy = true)
        // Goes on when the message is scrolled out of view.
        scope.launch {
            var file = ""
            try {
                file = run(CoreCommands.chatDownload, ChatDownloadParams(accountId, messageId, index.toLong(), media.id)).file
                downloads.remove(key)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                downloads[key] = ChatDownload(busy = false, error = error.message.orEmpty())
            } finally {
                running.remove(key)
                done.complete(file)
            }
        }
        return done.await()
    }

    /** Take in a `chat.*` event of the core. */
    fun on(event: CoreEvent) {
        val detail = runCatching { eventJson.decodeFromString<ChatEventDetail>(event.detailJson) }.getOrNull() ?: return
        when (event.name) {
            "chat.changed" -> {
                reload()
                changes++
                // What was being typed has likely arrived.
                detail.chatIds.forEach { stopTyping(ChatRef(detail.accountId, it)) }
                val open = timeline ?: return
                if (open.ref.accountId == detail.accountId && (detail.chatIds.isEmpty() || open.ref.id in detail.chatIds)) open.refresh()
            }

            "chat.typing" -> {
                val chat = ChatRef(detail.accountId, detail.chatId)
                typingEnds.remove(chat)?.cancel()
                typing[chat] = detail.name
                typingEnds[chat] =
                    scope.launch {
                        delay(TYPING_MS)
                        stopTyping(chat)
                    }
            }

            "chat.refused" -> {
                val args = mapOf("text" to detail.text, "reason" to detail.reason)
                say(words(if (detail.text.isEmpty()) "refused" else "editRefused", args))
            }
        }
    }

    private fun stopTyping(chat: ChatRef) {
        typing.remove(chat)
        typingEnds.remove(chat)?.cancel()
    }
}
