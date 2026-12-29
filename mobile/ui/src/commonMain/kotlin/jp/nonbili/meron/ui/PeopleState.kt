package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.protocol.CoreCommands
import jp.nonbili.meron.shared.protocol.Correspondent
import jp.nonbili.meron.shared.protocol.MailPeopleParams
import jp.nonbili.meron.shared.protocol.MailPersonMessagesParams
import jp.nonbili.meron.shared.protocol.PersonPage
import jp.nonbili.meron.shared.protocol.ThreadMessage
import jp.nonbili.meron.shared.protocol.call
import jp.nonbili.meron.shared.toBody
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Smart folders that list people: the people, and the mail with the open one as
// one conversation. It is only read here; a thread opens to be answered.
// Desktop's states/people.ts does the same.

private const val PEOPLE_PAGE = 200L

/** The most the core gives in one read of the list, and of a conversation. */
private const val PEOPLE_MAX = 2000L
private const val PERSON_MESSAGES_MAX = 200
private const val PERSON_MESSAGES_PAGE = 20

/** Events arriving within this long are answered by one read. */
private const val PEOPLE_EVENT_WINDOW_MS = 300L
private const val PEOPLE_COUNT_WINDOW_MS = 500L

/** What a list of people is of: a smart folder, by its account id, and how it is narrowed. */
internal data class PeopleListKey(
    val viewAccount: String,
    val query: String = "",
    val unreadOnly: Boolean = false,
)

/** Whom a conversation is with, and the smart folder they were picked in; in
 *  one account only, if it has [accountId]. */
internal data class OpenPerson(
    val viewAccount: String,
    val addr: String,
    val name: String,
    val accountId: String?,
)

/** A message of a conversation that spans threads and accounts. */
internal data class PersonMessage(
    val body: MessageBody,
    val accountId: String,
    val threadId: String,
    val tags: List<String> = emptyList(),
) {
    /** Tells its thread from the others. */
    val threadKey: String get() = threadKeyOf(accountId, threadId)
}

/** What tells a thread from the others whatever folder it is seen in: its id
 *  names that too, and a reply lies in another one than what it answers. Mail
 *  known by its number only has one that means something in its folder. */
internal fun threadKeyOf(
    accountId: String,
    threadId: String,
): String {
    val key = threadId.substringAfterLast('#')
    return "$accountId\n${if (key.startsWith("t.")) key else threadId}"
}

/** What tells a row of the list from the others: someone can have several. */
internal val Correspondent.rowKey: String get() = "$addr\n${accountId.orEmpty()}"

internal class PeopleState(
    private val core: MeronCore,
    private val scope: CoroutineScope,
    /** Sees to it that bodies can be fetched from the accounts of a conversation. */
    private val signIn: suspend (OpenPerson) -> Unit = {},
) {
    /** What [list] is of; null until a list was read. */
    var listed by mutableStateOf<PeopleListKey?>(null)
        private set
    var list by mutableStateOf<List<Correspondent>>(emptyList())
        private set
    var more by mutableStateOf(false)
        private set
    var loading by mutableStateOf(false)
        private set
    var failed by mutableStateOf(false)
        private set

    /** Unread mail from the people of each smart folder, by its account id. */
    var unread by mutableStateOf<Map<String, Long>>(emptyMap())
        private set

    var open by mutableStateOf<OpenPerson?>(null)
        private set
    var messages by mutableStateOf<List<PersonMessage>>(emptyList())
        private set

    /** Another one whenever the conversation starts over. */
    var conversation by mutableIntStateOf(0)
        private set

    /** The accounts the conversation has mail in, loaded or not. */
    var accounts by mutableStateOf<List<String>>(emptyList())
        private set
    var messagesFailed by mutableStateOf(false)
        private set

    /** Whether the conversation was read, so that no messages means there are none. */
    var messagesRead by mutableStateOf(false)
        private set
    var loadingOlder by mutableStateOf(false)
        private set

    /** Whether the messages are being read again. Older ones wait for it, as
     *  what it finds would be dropped for theirs. */
    var refreshing by mutableStateOf(false)
        private set
    private var cursor by mutableStateOf("")
    val hasOlder: Boolean get() = cursor.isNotEmpty()

    /** What was last asked for, whether or not it was read yet. */
    var wanted by mutableStateOf<PeopleListKey?>(null)
        private set
    private var limit = PEOPLE_PAGE
    private var loadAgain = false
    private var listRequest = 0
    private var messagesRequest = 0
    private var listEvent: Job? = null
    private var messagesEvent: Job? = null
    private var counting: Job? = null
    private var countAgain = false

    /** Those whose mail is being moved out of a smart folder, kept out of its
     *  list and badge until that is done. */
    private class Leaving(
        val viewAccount: String,
        val person: Correspondent,
    )

    private var leaving = emptyList<Leaving>()

    /** Counts the reads that tell a smart folder's unread mail: the last begun is right. */
    private val unreadReads = mutableMapOf<String, Int>()

    /** Read the people [key] asks for, or again those that are here. A read of
     *  the same that is under way finishes first: while mail keeps coming in,
     *  none would otherwise. */
    fun load(key: PeopleListKey) {
        loadAgain = loading && key == wanted
        if (loadAgain) return
        if (key != wanted) limit = PEOPLE_PAGE
        wanted = key
        val request = ++listRequest
        loading = true
        scope.launch {
            try {
                val page = readPeople(key, limit)
                if (request != listRequest) return@launch
                listed = key
                // Rows are keyed by person, where a repeat would crash the list.
                list = page.people.distinctBy { it.rowKey }
                more = page.more && limit < PEOPLE_MAX
                failed = false
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Throwable) {
                if (request != listRequest) return@launch
                Log.w("People", "list failed", failure)
                // What is listed stays, if it is of this.
                if (listed != key) {
                    listed = key
                    list = emptyList()
                    more = false
                }
                failed = true
            } finally {
                if (request == listRequest) {
                    loading = false
                    if (loadAgain) load(key)
                }
            }
        }
    }

    /** Drop the list of a smart folder that now lists other rows. */
    fun forgetList(viewAccounts: Collection<String>) {
        if (wanted?.viewAccount !in viewAccounts && listed?.viewAccount !in viewAccounts) return
        listRequest += 1
        wanted = null
        listed = null
        loadAgain = false
        list = emptyList()
        more = false
        failed = false
        loading = false
    }

    fun loadMore() {
        val key = wanted ?: return
        if (loading) return
        limit = (limit + PEOPLE_PAGE).coerceAtMost(PEOPLE_MAX)
        load(key)
    }

    /** Count the unread mail of [viewAccounts] for their badges, once for a
     *  burst of changes, and again for those that come in meanwhile. */
    fun recount(viewAccounts: () -> List<String>) {
        countAgain = true
        if (counting?.isActive == true) return
        counting =
            scope.launch {
                while (countAgain) {
                    delay(PEOPLE_COUNT_WINDOW_MS)
                    countAgain = false
                    viewAccounts().forEach { countUnread(it) }
                }
            }
    }

    private suspend fun countUnread(viewAccount: String) {
        try {
            readPeople(PeopleListKey(viewAccount), limit = 1)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Throwable) {
            Log.w("People", "count failed", failure)
        }
    }

    private suspend fun readPeople(
        key: PeopleListKey,
        limit: Long,
    ) = run {
        val read = (unreadReads[key.viewAccount] ?: 0) + 1
        unreadReads[key.viewAccount] = read
        // Also those that are gone by the time it answers: it was asked before.
        val before = leaving
        val page =
            withContext(ioDispatcher) {
                core.call(
                    CoreCommands.mailPeople,
                    MailPeopleParams(accountId = key.viewAccount, query = key.query, limit = limit, unreadOnly = key.unreadOnly),
                )
            }
        val gone = (before + leaving).distinct().filter { it.viewAccount == key.viewAccount }.map { it.person }
        if (unreadReads[key.viewAccount] == read) showUnread(key.viewAccount, page.unread - gone.sumOf { it.unread })
        val rows = gone.map { it.rowKey }
        page.copy(people = page.people.filterNot { it.rowKey in rows })
    }

    private fun showUnread(
        viewAccount: String,
        count: Long,
    ) {
        unread = unread + (viewAccount to count.coerceAtLeast(0))
    }

    /** Take [person] out of the smart folder [viewAccount] while their mail is
     *  moved out of it: until what this gives is called, no read shows them. */
    fun leave(
        viewAccount: String,
        person: Correspondent,
    ): () -> Unit {
        val gone = Leaving(viewAccount, person)
        leaving = leaving + gone
        if (open?.let { it.viewAccount == viewAccount && it.addr == person.addr && it.accountId == person.accountId } == true) close()
        if (listed?.viewAccount == viewAccount) list = list.filterNot { it.rowKey == person.rowKey }
        unread[viewAccount]?.let { showUnread(viewAccount, it - person.unread) }
        return { leaving = leaving - gone }
    }

    /** Show the mail of the smart folder [viewAccount] as read, or only that
     *  with [person], until it is read again. */
    fun showRead(
        viewAccount: String,
        person: Correspondent?,
    ) {
        var cleared = 0L
        if (listed?.viewAccount == viewAccount) {
            list =
                list.map {
                    if (person != null && it.rowKey != person.rowKey) return@map it
                    cleared += it.unread
                    it.copy(unread = 0)
                }
        }
        // The badge counts those not listed too.
        showUnread(viewAccount, if (person == null) 0 else (unread[viewAccount] ?: 0) - cleared)
    }

    /** Open the conversation with [person], picked in the smart folder [viewAccount]. */
    fun openPerson(
        viewAccount: String,
        person: Correspondent,
    ) {
        val before = open
        // Someone opened again has their messages up while they are read again.
        if (before == null || before.viewAccount != viewAccount || before.addr != person.addr || before.accountId != person.accountId) close()
        open = OpenPerson(viewAccount, person.addr, person.name, person.accountId)
    }

    fun close() {
        open = null
        clearMessages()
    }

    /** Read the conversation anew, with nothing of it left on screen: some of
     *  its mail is no longer the smart folder's. */
    fun startOver() {
        clearMessages()
        conversation += 1
        loadMessages()
    }

    private fun clearMessages() {
        messagesRequest += 1
        messages = emptyList()
        accounts = emptyList()
        cursor = ""
        messagesFailed = false
        messagesRead = false
        loadingOlder = false
        refreshing = false
    }

    private suspend fun readMessages(
        person: OpenPerson,
        size: Int,
        before: String? = null,
    ): PersonPage =
        withContext(ioDispatcher) {
            signIn(person)
            core.call(
                CoreCommands.mailPersonMessages,
                MailPersonMessagesParams(
                    accountId = person.viewAccount,
                    addr = person.addr,
                    onlyAccount = person.accountId,
                    limit = size.toLong(),
                    beforeCursor = before,
                ),
            )
        }

    /** Read the open person's newest messages, or again those that are here. */
    fun loadMessages() {
        val person = open ?: return
        val request = ++messagesRequest
        // A page on its way belongs before messages that are being replaced.
        loadingOlder = false
        refreshing = true
        scope.launch {
            try {
                val page = readAgain(person, request)
                if (request != messagesRequest) return@launch
                messages = page.toMessages()
                cursor = page.nextCursor.orEmpty()
                accounts = page.accounts
                messagesRead = true
                messagesFailed = false
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Throwable) {
                if (request != messagesRequest) return@launch
                Log.w("People", "conversation failed", failure)
                messagesFailed = true
            } finally {
                if (request == messagesRequest) refreshing = false
            }
        }
    }

    /** The newest messages, back to the oldest that is here: mail that came in
     *  between leaves no gap, and bodies fetched since are in all of them. */
    private suspend fun readAgain(
        person: OpenPerson,
        request: Int,
    ): PersonPage {
        val held = messages.size
        val oldest = messages.firstOrNull()?.body
        var page = readMessages(person, held.coerceIn(PERSON_MESSAGES_PAGE, PERSON_MESSAGES_MAX))
        while (request == messagesRequest && oldest != null && !page.nextCursor.isNullOrEmpty() && !page.reaches(oldest)) {
            // Just those that are here, or the conversation grows with each mail.
            val first = page.messages.firstOrNull()?.id
            val left = messages.indexOfFirst { it.body.id == first }
            val size = if (left > 0) left.coerceAtMost(PERSON_MESSAGES_MAX) else PERSON_MESSAGES_PAGE
            val older = readMessages(person, size, page.nextCursor)
            page = older.copy(messages = older.messages + page.messages)
        }
        return page
    }

    /** Show a message as it is about to be, until it is read again. */
    fun updateMessage(
        id: String,
        change: (MessageBody) -> MessageBody,
    ) {
        if (messages.none { it.body.id == id }) return
        messages = messages.map { if (it.body.id == id) it.copy(body = change(it.body)) else it }
    }

    fun loadOlderMessages() {
        val person = open ?: return
        if (cursor.isEmpty() || loadingOlder || refreshing) return
        val request = ++messagesRequest
        loadingOlder = true
        scope.launch {
            try {
                val page = readMessages(person, PERSON_MESSAGES_PAGE, cursor)
                if (request != messagesRequest) return@launch
                val known = messages.map { it.body.id }.toSet()
                messages = page.toMessages().filter { it.body.id !in known } + messages
                cursor = page.nextCursor.orEmpty()
                accounts = page.accounts
                messagesFailed = false
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Throwable) {
                if (request != messagesRequest) return@launch
                Log.w("People", "older messages failed", failure)
                messagesFailed = true
            } finally {
                if (request == messagesRequest) loadingOlder = false
            }
        }
    }

    /** Mail came or changed: read the list again, once for a burst of events. */
    fun listChanged() {
        if (listEvent?.isActive == true) return
        listEvent =
            scope.launch {
                delay(PEOPLE_EVENT_WINDOW_MS)
                wanted?.let(::load)
            }
    }

    /** The same for the open conversation. */
    fun messagesChanged() {
        if (messagesEvent?.isActive == true) return
        messagesEvent =
            scope.launch {
                delay(PEOPLE_EVENT_WINDOW_MS)
                // A read on its way would be dropped for this, and none come
                // through while mail keeps coming in.
                while (loadingOlder || refreshing) delay(PEOPLE_EVENT_WINDOW_MS)
                loadMessages()
            }
    }
}

/** Whether [message] is on the page, or would be had it not been moved or deleted. */
private fun PersonPage.reaches(message: MessageBody): Boolean = messages.any { it.id == message.id || it.date < message.dateEpochSeconds }

private fun PersonPage.toMessages(): List<PersonMessage> = messages.filter { it.id.isNotBlank() }.map(ThreadMessage::toPersonMessage).distinctBy { it.body.id }

private fun ThreadMessage.toPersonMessage() = PersonMessage(body = toBody(), accountId = accountId, threadId = threadId, tags = tags)
