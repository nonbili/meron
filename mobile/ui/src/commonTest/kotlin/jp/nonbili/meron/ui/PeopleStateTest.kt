package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.ThreadGalleryImage
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.Correspondent
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val VIEW = "view:people"

class PeopleStateTest {
    /** [people] people, and messages up to [newest] with each, one a second. */
    private class FakeCore : MeronCore {
        val calls = Recorded<Pair<String, JsonObject>>()
        var people = 1
        var newest = 50L
        var fails = false

        /** Holds the next read of the list open. */
        var gate: CompletableDeferred<Unit>? = null

        fun last(command: String) = calls.last { it.first == command }.second

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            val params = Json.parseToJsonElement(payloadJson).jsonObject
            calls += command to params
            val failing = fails
            gate?.also { gate = null }?.await()
            if (failing) return """{"error":{"message":"it broke"}}"""
            val limit = params.getValue("limit").jsonPrimitive.long
            if (command == "mail.people") {
                val query = params.getValue("query").jsonPrimitive.content
                val rows = (1..minOf(limit, people.toLong())).joinToString { """{"addr":"$query$it@example.net","date":${1000 - it}}""" }
                return """{"people":[$rows],"unread":7,"more":${limit < people}}"""
            }
            val before = params["before_cursor"]?.jsonPrimitive?.contentOrNull?.toLong() ?: (newest + 1)
            val ids = (maxOf(1, before - limit) until before).toList()
            val rows = ids.joinToString { """{"id":"a#INBOX#$it","account_id":"a","thread_id":"a#INBOX#t.${it / 10}","folder_id":"INBOX","date":$it}""" }
            val cursor = if (ids.first() > 1) "\"${ids.first()}\"" else "null"
            return """{"accounts":["a"],"messages":[$rows],"next_cursor":$cursor}"""
        }

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit): CloseableHandle = CloseableHandle {}
            }

        override suspend fun protocolVersion(): Int = 0
    }

    private val linus = Correspondent(name = "Linus Field", addr = "linus@example.net")

    private suspend fun waitUntil(condition: () -> Boolean) =
        withTimeout(5_000) {
            while (!condition()) delay(5)
        }

    private fun PeopleState.shown() = messages.map { it.body.dateEpochSeconds }

    @Test
    fun aLaterReadOfTheListWins() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            val gate = CompletableDeferred<Unit>()
            core.gate = gate
            state.load(PeopleListKey(VIEW, "slow"))
            waitUntil { core.calls.isNotEmpty() }
            state.load(PeopleListKey(VIEW, "fast"))
            waitUntil { !state.loading }
            gate.complete(Unit)
            delay(50)
            assertEquals("fast", state.listed?.query)
            assertEquals(listOf("fast1@example.net"), state.list.map { it.addr })
            assertEquals(mapOf(VIEW to 7L), state.unread)
        }

    @Test
    fun moreOfTheListIsReadAsOneLongerList() =
        runBlocking {
            val core = FakeCore().apply { people = 300 }
            val state = PeopleState(core, this)
            state.load(PeopleListKey(VIEW))
            waitUntil { !state.loading }
            assertEquals(200, state.list.size)
            assertTrue(state.more)
            state.loadMore()
            waitUntil { !state.loading }
            assertEquals(300, state.list.size)
            assertFalse(state.more)
            // Another list starts over.
            state.load(PeopleListKey(VIEW, "x"))
            waitUntil { !state.loading }
            assertEquals(200, state.list.size)
        }

    @Test
    fun aFailedReadKeepsWhatIsListedOfTheSame() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            state.load(PeopleListKey(VIEW))
            waitUntil { !state.loading }
            core.fails = true
            state.load(PeopleListKey(VIEW))
            waitUntil { !state.loading }
            assertTrue(state.failed)
            assertEquals(1, state.list.size)
            state.load(PeopleListKey(VIEW, "x"))
            waitUntil { !state.loading }
            assertTrue(state.failed)
            assertEquals(emptyList(), state.list)
        }

    @Test
    fun aConversationIsReadFromItsEndAndOlderMessagesGoBefore() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            state.openPerson(VIEW, linus.copy(accountId = "a"))
            state.loadMessages()
            waitUntil { state.messagesRead }
            assertEquals((31L..50L).toList(), state.shown())
            assertEquals(
                "a",
                core
                    .last("mail.personMessages")
                    .getValue("only_account")
                    .jsonPrimitive.content,
            )
            state.loadOlderMessages()
            waitUntil { !state.loadingOlder }
            state.loadOlderMessages()
            waitUntil { !state.loadingOlder }
            assertEquals((1L..50L).toList(), state.shown())
            assertFalse(state.hasOlder)
        }

    @Test
    fun aConversationReadAgainKeepsTheOlderMessages() =
        runBlocking {
            val core = FakeCore().apply { newest = 500 }
            val state = PeopleState(core, this)
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { state.messagesRead }
            while (state.messages.size < 260) {
                state.loadOlderMessages()
                waitUntil { !state.loadingOlder }
            }
            core.newest = 501
            state.loadMessages()
            waitUntil { state.shown().last() == 501L }
            // All of them were read, for bodies that came in since.
            assertEquals((241L..501L).toList(), state.shown())
            state.loadOlderMessages()
            waitUntil { !state.loadingOlder }
            assertEquals((221L..501L).toList(), state.shown())
        }

    @Test
    fun moreNewMailThanAPageLeavesNoGap() =
        runBlocking {
            val core = FakeCore().apply { newest = 20 }
            val signedIn = Recorded<String>()
            val state = PeopleState(core, this, signIn = { signedIn += it.addr })
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { state.messagesRead }
            assertEquals(listOf(linus.addr), signedIn.toList())
            core.newest = 70
            state.loadMessages()
            waitUntil { state.shown().last() == 70L }
            assertEquals((1L..70L).toList(), state.shown())
        }

    @Test
    fun olderMessagesWaitForTheNewestToBeReadAgain() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { !state.refreshing }
            core.newest = 51
            state.loadMessages()
            state.loadOlderMessages()
            assertFalse(state.loadingOlder)
            waitUntil { !state.refreshing }
            assertEquals(51L, state.shown().last())
        }

    @Test
    fun aForgottenListIsGoneAndSoIsAReadOfIt() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            state.load(PeopleListKey(VIEW))
            waitUntil { !state.loading }
            state.forgetList(listOf("view:other"))
            assertEquals(1, state.list.size)
            state.load(PeopleListKey(VIEW, "x"))
            state.forgetList(listOf(VIEW))
            delay(50)
            assertEquals(emptyList(), state.list)
            assertNull(state.listed)
            assertFalse(state.loading)
        }

    @Test
    fun aBurstOfChangesCountsTheBadgesOnce() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            repeat(5) { state.recount { listOf(VIEW) } }
            waitUntil { state.unread.isNotEmpty() }
            assertEquals(1, core.calls.size)
        }

    @Test
    fun mailThatKeepsComingLetsAReadOfTheConversationFinish() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            state.openPerson(VIEW, linus)
            val gate = CompletableDeferred<Unit>()
            core.gate = gate
            state.loadMessages()
            waitUntil { core.calls.isNotEmpty() }
            state.messagesChanged()
            delay(700)
            assertEquals(1, core.calls.size)
            gate.complete(Unit)
            waitUntil { core.calls.size == 2 && !state.refreshing }
            assertEquals(50L, state.shown().last())
        }

    @Test
    fun mailThatKeepsComingLetsAReadOfTheListFinish() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            val gate = CompletableDeferred<Unit>()
            core.gate = gate
            state.load(PeopleListKey(VIEW))
            waitUntil { core.calls.isNotEmpty() }
            state.listChanged()
            repeat(3) { state.load(PeopleListKey(VIEW)) }
            delay(700)
            assertEquals(1, core.calls.size)
            gate.complete(Unit)
            waitUntil { core.calls.size == 2 && !state.loading }
        }

    @Test
    fun aMessageShowsAChangeBeforeItIsReadAgain() =
        runBlocking {
            val state = PeopleState(FakeCore(), this)
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { state.messagesRead }
            val id =
                state.messages
                    .last()
                    .body.id
            state.updateMessage(id) { it.copy(subject = "Changed") }
            assertEquals(listOf(id), state.messages.filter { it.body.subject == "Changed" }.map { it.body.id })
        }

    @Test
    fun startingOverLeavesNothingOfTheConversation() =
        runBlocking {
            val core = FakeCore()
            val state = PeopleState(core, this)
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { state.messagesRead }
            core.fails = true
            state.startOver()
            assertEquals(emptyList(), state.messages)
            waitUntil { state.messagesFailed }
            assertEquals(emptyList(), state.messages)
            assertEquals(linus.addr, state.open?.addr)
        }

    @Test
    fun someoneElsesMailDoesNotJoinTheOpenConversation() =
        runBlocking {
            val state = PeopleState(FakeCore(), this)
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { state.messagesRead }
            // Opened again, the messages stay up.
            state.openPerson(VIEW, linus)
            assertEquals(20, state.messages.size)
            // A read still out is of who was open.
            state.loadMessages()
            state.openPerson(VIEW, linus.copy(addr = "ada@example.com"))
            delay(50)
            assertEquals(emptyList(), state.messages)
            assertFalse(state.messagesRead)
            state.close()
            assertNull(state.open)
        }

    @Test
    fun aReplyInAnotherFolderIsOfTheSameThread() =
        runBlocking {
            val state = PeopleState(FakeCore(), this)
            state.openPerson(VIEW, linus)
            state.loadMessages()
            waitUntil { state.messagesRead }
            val message = state.messages.first()
            assertEquals(message.threadKey, message.copy(threadId = "a#Sent#t.3").threadKey)
            assertFalse(message.threadKey == message.copy(threadId = "a#INBOX#t.4").threadKey)
            assertFalse(message.threadKey == message.copy(accountId = "b").threadKey)
            // A bare number is of its folder only.
            assertFalse(threadKeyOf("a", "a#INBOX#7") == threadKeyOf("a", "a#Sent#7"))
        }

    @Test
    fun theOpenImageStaysWhenOlderOnesCome() {
        fun image(id: String) = ThreadGalleryImage(MessageAttachment(key = id, filename = id, mimeType = "image/png"), ref = "/media/$id", filename = id, messageId = "m$id")
        val before = listOf(image("c"), image("d"))
        val after = listOf(image("a"), image("b")) + before
        assertEquals(3, movedGalleryIndex(before, after, 1))
        assertNull(movedGalleryIndex(after, before, 0))
        // One from a body comes after them all.
        assertEquals(4, movedGalleryIndex(before, after, 2))
    }

    @Test
    fun chatsAreListedAmongPeopleByDate() {
        val people = listOf(linus.copy(date = 30), linus.copy(addr = "ada@example.com", date = 10))
        val chats = listOf(Chat(id = 1, accountId = "m", lastDate = 5_000), Chat(id = 2, accountId = "m", lastDate = 20_000))
        val keys = listOf("person:linus@example.net\n", "chat:m:2", "person:ada@example.com\n", "chat:m:1")
        assertEquals(keys, mixPeople(people, chats, hasMore = false).map { it.key })
        // An older chat waits for the people still to load.
        assertEquals(keys.dropLast(1), mixPeople(people, chats, hasMore = true).map { it.key })
    }
}
