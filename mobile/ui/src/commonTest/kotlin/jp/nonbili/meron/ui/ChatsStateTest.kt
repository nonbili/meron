package jp.nonbili.meron.ui

import androidx.compose.ui.text.input.TextFieldValue
import jp.nonbili.meron.shared.CloseableHandle
import jp.nonbili.meron.shared.CoreEvent
import jp.nonbili.meron.shared.CoreEventStream
import jp.nonbili.meron.shared.MeronCore
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatAccount
import jp.nonbili.meron.shared.protocol.ChatHit
import jp.nonbili.meron.shared.protocol.ChatMedia
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val TOTAL = 400L

class ChatsStateTest {
    /** A chat 1 with messages up to [newest], one a second. */
    private class FakeCore : MeronCore {
        val calls = mutableListOf<Pair<String, JsonObject>>()
        var newest = TOTAL
        var unread = 0
        var fails = ""
        var paused = false
        var gate: CompletableDeferred<Unit>? = null
        var draft = "null"

        fun count(command: String) = calls.count { it.first == command }

        fun last(command: String) = calls.last { it.first == command }.second

        override suspend fun invoke(
            command: String,
            payloadJson: String,
        ): String {
            val params = Json.parseToJsonElement(payloadJson).jsonObject
            synchronizedAdd(command to params)
            if (command == fails) return """{"error":{"message":"it broke"}}"""
            if (command == "chat.download" || command == "chat.list") gate?.await()
            val result =
                when (command) {
                    "chat.accounts" -> {
                        """{"services":["matrix"],"accounts":[{"id":"a","service":"matrix","name":"Ada","unread":3,"paused":$paused}]}"""
                    }

                    "chat.list" -> {
                        """{"chats":[$chat],"folders":[]}"""
                    }

                    "chat.messages" -> {
                        page(params)
                    }

                    "chat.download" -> {
                        """{"file":"chats/a/1.jpg"}"""
                    }

                    "chat.writeTo" -> {
                        """{"chat_id":1}"""
                    }

                    "chat.search" -> {
                        """{"hits":[],"more":false}"""
                    }

                    "chat.join" -> {
                        """{"chat_id":0}"""
                    }

                    else -> {
                        "{}"
                    }
                }
            return """{"ok":true,"result":$result}"""
        }

        private fun synchronizedAdd(call: Pair<String, JsonObject>) {
            calls += call
        }

        private val chat get() = """{"account_id":"a","id":1,"kind":"group","title":"Friends","can_send":true,"joined":true,"unread":$unread}"""

        private fun page(params: JsonObject): String {
            val before =
                params["before"]!!
                    .jsonPrimitive.content
                    .ifEmpty { "${newest + 1}" }
                    .toLong()
            val limit = params["limit"]!!.jsonPrimitive.long
            val ids = (before - 1 downTo maxOf(1, before - limit)).toList()
            val messages = ids.joinToString(",") { """{"id":$it,"date":${it * 1000},"state":"ok"}""" }
            val next = if (ids.last() > 1) "${ids.last()}" else ""
            return """{"messages":[$messages],"next":"$next","chat":$chat,"draft":$draft}"""
        }

        override suspend fun protocolVersion() = 1

        override fun events(): CoreEventStream =
            object : CoreEventStream {
                override fun subscribe(listener: (CoreEvent) -> Unit) = CloseableHandle {}
            }
    }

    private class Setup(
        scope: CoroutineScope,
    ) {
        val core = FakeCore()
        val said = mutableListOf<String>()
        val chats = ChatsState(core, scope, text = { key, _ -> key }, say = { said += it }, writeTemporary = { "/nowhere/file" })
        val ref = ChatRef("a", 1)

        suspend fun until(done: () -> Boolean) = withTimeout(5_000) { while (!done()) delay(5) }

        suspend fun opened(target: Long = 0): ChatTimeline {
            chats.loadAccounts()
            chats.loadList()
            chats.open(ref, target)
            val timeline = chats.timeline!!
            until { timeline.messages.isNotEmpty() && !timeline.loading }
            return timeline
        }
    }

    private fun test(work: suspend Setup.() -> Unit) =
        runBlocking {
            Setup(this).work()
            coroutineContext.cancelChildren()
        }

    @Test
    fun aSearchLooksForTheWordsInTheAccount() =
        test {
            chats.search("lunch", "a")
            assertEquals("a", core.last("chat.search")["account_id"]!!.jsonPrimitive.content)
            assertEquals("lunch", core.last("chat.search")["query"]!!.jsonPrimitive.content)
        }

    @Test
    fun aSearchCanBeOfOneChat() =
        test {
            chats.search("lunch", "a", 1)
            assertEquals(1, core.last("chat.search")["chat_id"]!!.jsonPrimitive.long)
        }

    @Test
    fun goingToAMessageLoadsTheChatUpToIt() =
        test {
            val timeline = opened()
            timeline.goTo(390)
            until { timeline.target == 390L }
            assertEquals(50, timeline.messages.size)
            // The last one asked for wins.
            timeline.goTo(20)
            timeline.goTo(120)
            until { timeline.target == 120L && !timeline.seeking }
            assertTrue(timeline.messages.any { it.id == 120L })
            assertTrue(chats.timeline === timeline)
        }

    @Test
    fun aSearchGoesThroughWhatItFound() {
        val shown = mutableListOf<Long>()
        val search = ChatSearch { shown += it }

        fun found(
            query: String,
            vararg ids: Long,
        ) = FoundMessages(query, ids.map { ChatHit(accountId = "a", chatId = 1, messageId = it) })
        search.begin()
        search.typed = "tea"
        search.take(found("te", 9))
        assertEquals("", search.label)
        search.take(found("tea", 9, 5, 2))
        assertEquals("1/3", search.label)
        search.step(1)
        assertEquals("2/3", search.label)
        // A new message with the words doesn't move the chat.
        search.take(found("tea", 11, 9, 5, 2))
        assertEquals("3/4", search.label)
        search.step(1)
        search.step(1)
        search.step(-1)
        assertEquals(listOf(9L, 5, 2, 11, 2), shown)
        search.typed = "teapot"
        search.take(found("teapot"))
        assertEquals("0/0", search.label)
        assertFalse(search.canStep)
        // Begun again, it shows the newest one again.
        search.close()
        search.begin()
        search.typed = "tea"
        search.take(found("tea", 11, 9, 5, 2))
        assertEquals("1/4", search.label)
        assertEquals(11, shown.last())
        assertEquals(6, shown.size)
    }

    @Test
    fun writingToSomebodyOpensTheChatWithThem() =
        test {
            chats.writeTo(ChatPerson("a", "@grace:example.org", "Grace"))
            assertEquals("@grace:example.org", core.last("chat.writeTo")["actor"]!!.jsonPrimitive.content)
            assertEquals(ChatRef("a", 1), chats.timeline?.ref)
        }

    @Test
    fun onlyPeopleCanBeWrittenTo() {
        assertTrue(canWriteTo("telegram", "u5") && canWriteTo("telegram", "@ada_l") && canWriteTo("signal", "c5"))
        assertFalse(canWriteTo("telegram", "c5") || canWriteTo("matrix", ""))
    }

    @Test
    fun aChatOpensAtItsNewestMessagesAndLoadsOlderOnes() =
        test {
            val timeline = opened()
            assertEquals((400L downTo 351L).toList(), timeline.messages.map { it.id })
            timeline.loadOlder()
            assertEquals((400L downTo 301L).toList(), timeline.messages.map { it.id })
        }

    @Test
    fun aMessageFarBackIsFoundWithEverythingAfterIt() =
        test {
            val timeline = opened(target = 20)
            assertEquals(20, timeline.target)
            assertTrue(timeline.messages.any { it.id == 20L })
            assertEquals(400, timeline.messages.first().id)
            assertEquals(
                timeline.messages
                    .map { it.id }
                    .distinct()
                    .size,
                timeline.messages.size,
            )
        }

    @Test
    fun aMessageThatIsGoneIsSaidToBe() =
        test {
            val timeline = opened(target = 9_999)
            assertEquals(listOf("chats.notFound"), said)
            assertEquals(0, timeline.target)
            assertEquals(false, timeline.seeking)
        }

    @Test
    fun newMessagesDontTakeAwayWhatIsBeingReadFurtherBack() =
        test {
            val timeline = opened()
            timeline.atEnd = false
            core.newest += 80
            chats.on(CoreEvent("chat.changed", """{"account_id":"a","chat_ids":[1]}"""))
            until { timeline.messages.first().id == 480L }
            assertTrue(timeline.messages.last().id <= 351)
        }

    @Test
    fun anEventForAnotherChatLeavesTheOpenOneAlone() =
        test {
            opened()
            val before = core.count("chat.messages")
            chats.on(CoreEvent("chat.changed", """{"account_id":"a","chat_ids":[2]}"""))
            chats.loadList()
            assertEquals(before, core.count("chat.messages"))
        }

    @Test
    fun manyEventsAtOnceReadTheListOnlyOnceMore() =
        test {
            chats.loadList()
            val gate = CompletableDeferred<Unit>()
            core.gate = gate
            val before = core.count("chat.list")
            chats.reload()
            until { core.count("chat.list") == before + 1 }
            repeat(20) { chats.reload() }
            gate.complete(Unit)
            chats.loadList()
            assertTrue(core.count("chat.list") <= before + 3)
        }

    @Test
    fun onlyUnreadChatsAreMarkedAndUpToTheNewest() =
        test {
            opened().markRead()
            assertEquals(0, core.count("chat.markRead"))
            core.unread = 2
            val timeline = opened()
            timeline.markRead()
            assertEquals(400, core.last("chat.markRead")["message_id"]!!.jsonPrimitive.long)
        }

    @Test
    fun whatWasNotAcceptedStaysInTheComposer() =
        test {
            val timeline = opened()
            timeline.draft.write(TextFieldValue("hello"))
            core.fails = "chat.send"
            timeline.submit()
            assertEquals("hello", timeline.draft.text.text)
            assertEquals(listOf("it broke"), said)
            core.fails = ""
            timeline.submit()
            assertEquals("", timeline.draft.text.text)
            assertEquals("hello", core.last("chat.send")["text"]!!.jsonPrimitive.content)
            assertEquals(false, timeline.draft.sending)
        }

    @Test
    fun aRecordingGoesAsAVoiceMessage() =
        test {
            val timeline = opened()
            assertTrue(timeline.draft.isEmpty)
            timeline.draft.files += ChatDraftFile("note.m4a", "audio/mp4", byteArrayOf(1), voice = true, durationMs = 1_500)
            assertFalse(timeline.draft.isEmpty)
            // It can be sent again.
            core.fails = "chat.send"
            timeline.submit()
            assertEquals(1, timeline.draft.files.size)
            core.fails = ""
            timeline.submit()
            assertTrue(timeline.draft.isEmpty)
            val file =
                core
                    .last("chat.send")["files"]!!
                    .jsonArray
                    .single()
                    .jsonObject
            assertEquals("true", file["voice"]!!.jsonPrimitive.content)
            assertEquals(1_500, file["duration_ms"]!!.jsonPrimitive.long)
        }

    @Test
    fun aVoiceMessageGoesWhileAnotherMessageIsEdited() =
        test {
            val timeline = opened()
            val edited = timeline.messages.first()
            timeline.draft.editing = edited
            timeline.draft.files += ChatDraftFile("note.m4a", "audio/mp4", byteArrayOf(1), voice = true, durationMs = 1_500)
            timeline.submitVoice()
            assertEquals(1, core.count("chat.send"))
            assertEquals(0, core.count("chat.edit"))
            assertEquals(edited, timeline.draft.editing)
            assertTrue(timeline.draft.files.isEmpty())
        }

    @Test
    fun aDraftOutlivesItsChatBeingClosed() =
        test {
            val chat = Chat(accountId = "a", id = 1, canSend = true, draft = "older")
            // Until it is opened, what the core has.
            assertEquals("older", chats.unsent(chat))
            opened().draft.write(TextFieldValue("later"))
            assertEquals("later", chats.unsent(chat))
            chats.back()
            assertEquals(null, chats.timeline)
            assertEquals("later", opened().draft.text.text)
        }

    @Test
    fun aDraftIsSavedAndComesBackWithItsChat() =
        test {
            core.draft = """{"text":"Hi @Bob","mentions":[{"text":"@Bob","id":"u5"}],"reply_to":{"id":399}}"""
            val draft = opened().draft
            assertEquals("Hi @Bob", draft.text.text)
            assertEquals(399, draft.reply?.id)
            draft.write(TextFieldValue("Hi @Bob!"))
            draft.write(TextFieldValue("Hi @Bob!!"))
            until { core.count("chat.saveDraft") > 0 }
            assertEquals(1, core.count("chat.saveDraft"))
            val saved = core.last("chat.saveDraft")
            assertEquals("Hi @Bob!!", saved["text"]!!.jsonPrimitive.content)
            assertEquals(399, saved["reply_to"]!!.jsonPrimitive.long)
            assertTrue("u5" in saved["mentions"].toString())

            // The old one still comes with each reading.
            draft.write(TextFieldValue(""))
            draft.reply = null
            assertEquals("", opened().draft.text.text)
            assertEquals(null, opened().draft.reply)
            until { core.count("chat.saveDraft") > 1 }
            assertEquals("", core.last("chat.saveDraft")["text"]!!.jsonPrimitive.content)
        }

    @Test
    fun aMessageIsForwarded() =
        test {
            val timeline = opened()
            val message = timeline.messages.first()
            // Once from each list, archived or not.
            val target = chats.forwardTargets(message).first()
            chats.forward(timeline.chat!!, message, target, "Friends")
            assertEquals(1, core.last("chat.forward")["to_chat_id"]!!.jsonPrimitive.long)
            assertEquals(400, core.last("chat.forward")["message_id"]!!.jsonPrimitive.long)
            assertEquals(listOf("chats.forwardedTo"), said)
        }

    @Test
    fun anAttachmentAskedForTwiceIsFetchedOnce() =
        test {
            val gate = CompletableDeferred<Unit>()
            core.gate = gate
            val media = ChatMedia(id = "m", kind = "photo")
            val key = chats.downloadKey("a", 5, 0, media)
            val both = List(2) { chats.scope.async { chats.download("a", 5, 0, media) } }
            until { chats.downloads[key]?.busy == true }
            gate.complete(Unit)
            assertEquals(listOf("chats/a/1.jpg", "chats/a/1.jpg"), both.map { it.await() })
            assertEquals(1, core.count("chat.download"))
            assertEquals(null, chats.downloads[key])
            core.fails = "chat.download"
            assertEquals("", chats.download("a", 6, 0, media))
            assertEquals("it broke", chats.downloads[chats.downloadKey("a", 6, 0, media)]?.error)
        }

    @Test
    fun aPausedAccountIsOnlyRead() =
        test {
            core.paused = true
            core.unread = 2
            val timeline = opened()
            timeline.markRead()
            assertEquals(0, core.count("chat.markRead"))
            assertEquals(0, core.count("chat.fetch"))
        }

    @Test
    fun typingEndsWithAMessage() =
        test {
            chats.on(CoreEvent("chat.typing", """{"account_id":"a","chat_id":1,"name":"Bob"}"""))
            assertEquals("Bob", chats.typing[ref])
            chats.on(CoreEvent("chat.changed", """{"account_id":"a","chat_ids":[1]}"""))
            assertEquals(null, chats.typing[ref])
        }

    @Test
    fun badgesCountWhatIsAnnounced() {
        assertEquals(1, Chat(invited = true, muted = true).news)
        assertEquals(0, Chat(unread = 4, muted = true).news)
        assertEquals(1, Chat(unread = 4, unreadMentions = 1, mentionsOnly = true).news)
        assertEquals(4, Chat(unread = 4).news)
    }

    @Test
    fun saysWhySigningInFailed() {
        assertEquals("chats.codeExpired", signInFailureKey("request error: rpc error 400: PHONE_CODE_EXPIRED caused by auth.signIn"))
        assertEquals("chats.tooManyTries", signInFailureKey("rpc error 420: FLOOD_WAIT (value: 300)"))
        assertEquals("errors.timeout", signInFailureKey("request error: timed out"))
        assertEquals(null, signInFailureKey("the account has no password"))
    }

    @Test
    fun offersAllChatsWhereAnAccountHasNoRow() {
        val one = ChatAccount(id = "a")
        assertEquals(false, offersAllChats(listOf(one), emptySet()))
        assertEquals(true, offersAllChats(listOf(one), setOf("a")))
        assertEquals(true, offersAllChats(listOf(one, ChatAccount(id = "b")), emptySet()))
    }
}
