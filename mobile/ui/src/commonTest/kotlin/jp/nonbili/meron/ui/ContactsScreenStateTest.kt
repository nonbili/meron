package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ContactsScreenStateTest {
    private val alice = ContactSuggestion("Alice", "Alice@Example.com")
    private val bob = ContactSuggestion("Bob", "bob@example.com")

    @Test
    fun preferencesAndHistoryReadNativeJsonRpcEnvelopes() =
        runBlocking {
            val core =
                object : MeronCore {
                    override suspend fun invoke(
                        command: String,
                        payloadJson: String,
                    ): String =
                        when (command) {
                            "app.prefsGet" -> """{"id":1,"result":{"prefs":{"contacts_sort":"name","pinned_contacts":[{"name":"Alice","addr":"alice@example.com"}],"contact_note:alice@example.com":"saved note"}}}"""
                            "mail.contactThreads" -> """{"id":1,"result":{"threads":[],"next_cursor":"opaque-next"}}"""
                            else -> """{"id":1,"result":{"ok":true}}"""
                        }

                    override fun events() =
                        object : CoreEventStream {
                            override fun subscribe(listener: (CoreEvent) -> Unit) = CloseableHandle {}
                        }

                    override suspend fun protocolVersion() = 1
                }
            val state = ContactsScreenState(core)
            state.loadPins()
            state.select(alice)
            state.loadNote(alice.addr)
            state.loadHistory()
            assertTrue(state.isPinned(alice))
            assertEquals("name", state.sort)
            assertEquals("saved note", state.note(alice.addr).text)
            assertEquals("opaque-next", state.cursor)
        }

    @Test
    fun contactIdentityIsTrimmedAndCaseInsensitive() {
        assertEquals("alice@example.com", contactAddressKey(" Alice@Example.COM "))
        val state = ContactsScreenState(ContactsTestCore())
        state.select(ContactSuggestion("Alice", " Alice@Example.COM "))
        assertEquals("alice@example.com", state.selected?.addr)
        state.note(" Alice@Example.COM ").text = "draft"
        assertEquals("draft", state.note("alice@example.com").text)
    }

    @Test
    fun directoryRequestsAcrossAccountsWithDirectoryFiltersAndSort() =
        runBlocking {
            var request = ""
            val core =
                object : MeronCore {
                    override suspend fun invoke(
                        command: String,
                        payloadJson: String,
                    ): String {
                        assertEquals("mail.suggestContacts", command)
                        request = payloadJson
                        return """{"contacts":[{"name":"Alice","addr":"alice@example.com"}]}"""
                    }

                    override fun events() =
                        object : CoreEventStream {
                            override fun subscribe(listener: (CoreEvent) -> Unit) = CloseableHandle {}
                        }

                    override suspend fun protocolVersion() = 1
                }
            val state = ContactsScreenState(core)
            state.loadDirectory("ali", "recent", 200)
            val params = Json.parseToJsonElement(request).jsonObject
            assertEquals("", params["account"]?.jsonPrimitive?.content)
            assertEquals("ali", params["query"]?.jsonPrimitive?.content)
            assertEquals("recent", params["sort"]?.jsonPrimitive?.content)
            assertEquals("true", params["directory"]?.jsonPrimitive?.content)
            assertEquals("200", params["limit"]?.jsonPrimitive?.content)
            assertEquals("alice@example.com", state.contacts.single().addr)
            assertFalse(state.directoryLoading)
            assertFalse(state.directoryError)
        }

    @Test
    fun sortLoadsPersistsAndFailedWriteDoesNotConfirm() =
        runBlocking {
            val core = ContactsTestCore()
            core.prefsResponse = """{"prefs":{"contacts_sort":"recent"}}"""
            val state = ContactsScreenState(core)
            state.loadPins()
            assertEquals("recent", state.sort)
            state.query = "Alice"
            state.limit = 200
            core.failWrites = true
            state.setSort("name")
            assertEquals("recent", state.sort)
            assertTrue(state.sortError)
            assertEquals(200, state.limit)
            core.failWrites = false
            state.retrySort()
            assertEquals("name", state.sort)
            assertEquals("contacts_sort", core.lastWriteKey)
            assertEquals(100, state.limit)
            assertEquals("Alice", state.query)
        }

    @Test
    fun failedPinIsNotConfirmedAndCanBeRetried() =
        runBlocking {
            val core = ContactsTestCore()
            val state = ContactsScreenState(core)
            state.loadPins()
            core.failWrites = true
            state.togglePin(alice)
            assertFalse(state.isPinned(alice))
            assertTrue(state.pinsError)
            core.failWrites = false
            state.retryPin()
            assertTrue(state.isPinned(alice))
            assertEquals("alice@example.com", state.pins.single().addr)
            state.togglePin(alice)
            assertTrue(state.pins.isEmpty())
        }

    @Test
    fun draftsSurviveContactSwitchesAndFailedSaves() =
        runBlocking {
            val core = ContactsTestCore()
            val state = ContactsScreenState(core)
            state.select(alice)
            state.loadNote(alice.addr)
            state.note(alice.addr).text = "private draft"
            state.select(bob)
            state.loadNote(bob.addr)
            state.select(alice)
            core.failWrites = true
            state.saveNote(alice.addr)
            assertEquals("private draft", state.note(alice.addr).text)
            assertEquals("", state.note(alice.addr).saved)
            assertTrue(state.note(alice.addr).error)
            core.failWrites = false
            state.saveNote(alice.addr)
            assertEquals("private draft", state.note(alice.addr).saved)
            assertFalse(state.note(alice.addr).dirty)
            assertEquals("contact_note:alice@example.com", core.lastWriteKey)
        }

    @Test
    fun lateHistoryCannotPopulateAnotherContact() =
        runBlocking {
            val core = ContactsTestCore()
            val oldResponse = CompletableDeferred<String>()
            val started = CompletableDeferred<Unit>()
            core.history = { addr, _ ->
                if (addr.startsWith("alice")) {
                    started.complete(Unit)
                    oldResponse.await()
                } else {
                    """{"threads":[],"next_cursor":"bob-next"}"""
                }
            }
            val state = ContactsScreenState(core)
            state.select(alice)
            val old = launch { state.loadHistory() }
            started.await()
            state.select(bob)
            state.loadHistory()
            oldResponse.complete("""{"threads":[],"next_cursor":"alice-next"}""")
            old.join()
            assertEquals("bob-next", state.cursor)
            assertEquals("bob@example.com", state.selected?.addr)
        }

    @Test
    fun historyUsesOpaqueCursorAndStopsRepeatedCursor() =
        runBlocking {
            val core = ContactsTestCore()
            val cursors = mutableListOf<String>()
            core.history = { _, cursor ->
                cursors += cursor
                """{"threads":[],"next_cursor":"opaque:cursor/50"}"""
            }
            val state = ContactsScreenState(core)
            state.select(alice)
            state.loadHistory()
            state.loadHistory(more = true)
            assertEquals(listOf("", "opaque:cursor/50"), cursors)
            assertEquals("", state.cursor)
        }

    @Test
    fun equalFolderScopedUidsRemainSeparateActionableRows() =
        runBlocking {
            val core = ContactsTestCore()
            core.history = { _, _ ->
                """{"threads":[{"id":"a:INBOX:42","account_id":"a","folder":"INBOX","thread_id":"uid:42","subject":"Inbox"},{"id":"a:Archive:42","account_id":"a","folder":"Archive","thread_id":"uid:42","subject":"Archive"}]}"""
            }
            val state = ContactsScreenState(core)
            state.select(alice)
            state.loadHistory()
            assertEquals(listOf("a:INBOX:42", "a:Archive:42"), state.threads.map { it.id })
        }

    @Test
    fun refreshDropsDeletedConversationAndKeepsPendingRemovalHidden() =
        runBlocking {
            val core = ContactsTestCore()
            var rows = listOf("a:INBOX:1", "a:INBOX:2", "a:INBOX:3")
            core.history = { _, _ ->
                rows.joinToString(",", """{"threads":[""", "]}") { """{"id":"$it","account_id":"a","folder":"INBOX","subject":"$it"}""" }
            }
            val state = ContactsScreenState(core)
            state.select(alice)
            state.loadHistory()
            assertEquals(3, state.threads.size)

            // A delete already done is gone from the core's next read.
            rows = listOf("a:INBOX:2", "a:INBOX:3")
            state.refreshHistory()
            assertEquals(listOf("a:INBOX:2", "a:INBOX:3"), state.threads.map { it.id })

            // One still under way is hidden at once and kept off the read.
            val guard = ThreadRemovalGuard()
            state.removalGuard = guard
            val removal = guard.suppress("a:INBOX:3")
            state.refreshHistory()
            assertEquals(listOf("a:INBOX:2"), state.threads.map { it.id })
            // Undone: it is read back once the removal settles.
            val settled = guard.settled
            removal.rollback()
            assertTrue(guard.settled > settled)
            state.refreshHistory()
            assertEquals(listOf("a:INBOX:2", "a:INBOX:3"), state.threads.map { it.id })

            // A first read of the history keeps a pending removal off too.
            guard.suppress("a:INBOX:2")
            state.select(alice)
            state.loadHistory()
            assertEquals(listOf("a:INBOX:3"), state.threads.map { it.id })
        }

    @Test
    fun refreshSupersedesAFirstReadUnderWayAndKeepsTheListWhenItFails() =
        runBlocking {
            val core = ContactsTestCore()
            val firstAnswer = CompletableDeferred<String>()
            val firstStarted = CompletableDeferred<Unit>()
            var reads = 0
            var failRefresh = false
            core.history = { _, _ ->
                reads++
                when {
                    reads == 1 -> {
                        firstStarted.complete(Unit)
                        firstAnswer.await()
                    }

                    failRefresh -> {
                        error("read failed")
                    }

                    else -> {
                        """{"threads":[{"id":"a:Archive:1","account_id":"a","folder":"Archive","subject":"moved"}]}"""
                    }
                }
            }
            val state = ContactsScreenState(core)
            state.select(alice)
            val first = launch { state.loadHistory() }
            firstStarted.await()
            // A move settles while the first read, from before it, is under way.
            state.refreshHistory()
            firstAnswer.complete("""{"threads":[{"id":"a:INBOX:1","account_id":"a","folder":"INBOX","subject":"old"}]}""")
            first.join()
            assertEquals(listOf("a:Archive:1"), state.threads.map { it.id })
            assertFalse(state.historyLoading)

            failRefresh = true
            state.refreshHistory()
            assertEquals(listOf("a:Archive:1"), state.threads.map { it.id })
            assertFalse(state.historyError)
        }

    @Test
    fun cancelledRefreshOfAFirstReadLeavesTheNextRefreshToRead() =
        runBlocking {
            val core = ContactsTestCore()
            val hang = CompletableDeferred<String>()
            val started = Channel<Unit>(Channel.UNLIMITED)
            var reads = 0
            core.history = { _, _ ->
                reads++
                started.send(Unit)
                if (reads <= 2) {
                    hang.await()
                } else {
                    """{"threads":[{"id":"a:INBOX:1","account_id":"a","folder":"INBOX","subject":"one"}]}"""
                }
            }
            val state = ContactsScreenState(core)
            state.select(alice)
            val first = launch { state.loadHistory() }
            started.receive()
            val refresh = launch { state.refreshHistory() }
            started.receive()
            refresh.cancelAndJoin()
            state.refreshHistory()
            assertEquals(listOf("a:INBOX:1"), state.threads.map { it.id })
            first.cancelAndJoin()
        }
}

private class ContactsTestCore : MeronCore {
    var prefsResponse = """{"prefs":{}}"""
    var failWrites = false
    var lastWriteKey = ""
    var history: suspend (String, String) -> String = { _, _ -> """{"threads":[]}""" }

    override suspend fun invoke(
        command: String,
        payloadJson: String,
    ): String {
        val payload = Json.parseToJsonElement(payloadJson).jsonObject
        return when (command) {
            "app.prefsGet" -> {
                prefsResponse
            }

            "app.prefsSet" -> {
                if (failWrites) error("write failed")
                lastWriteKey = payload.getValue("key").jsonPrimitive.content
                "{}"
            }

            "mail.contactThreads" -> {
                history(payload.getValue("addr").jsonPrimitive.content, payload["before_cursor"]?.jsonPrimitive?.content.orEmpty())
            }

            else -> {
                error(command)
            }
        }
    }

    override fun events() =
        object : CoreEventStream {
            override fun subscribe(listener: (CoreEvent) -> Unit) = CloseableHandle {}
        }

    override suspend fun protocolVersion() = 1
}
