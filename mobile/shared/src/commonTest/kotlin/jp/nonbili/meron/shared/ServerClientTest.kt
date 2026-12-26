package jp.nonbili.meron.shared

import kotlin.coroutines.Continuation
import kotlin.coroutines.EmptyCoroutineContext
import kotlin.coroutines.startCoroutine
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private class FakeTransport(
    val replies: MutableMap<String, ServerReply> = mutableMapOf(),
) : ServerTransport {
    val posts = mutableListOf<Triple<String, String?, String?>>()
    var streamed: ((String) -> Unit)? = null
    var streamedUrl: String? = null
    var ended: ((Throwable?) -> Unit)? = null

    override suspend fun post(
        url: String,
        bodyJson: String?,
        token: String?,
        slow: Boolean,
    ): ServerReply {
        posts += Triple(url, bodyJson, token)
        return replies[url] ?: ServerReply(404, "")
    }

    override suspend fun get(url: String): ServerReply = replies[url] ?: ServerReply(404, "")

    val files = mutableMapOf<String, ServerFile>()

    override suspend fun fetch(
        url: String,
        token: String,
    ): ServerFile = files[url] ?: ServerFile(404, ByteArray(0))

    override suspend fun upload(
        url: String,
        bytes: ByteArray,
        mime: String,
        token: String,
    ): ServerReply {
        posts += Triple(url, "$mime ${bytes.decodeToString()}", token)
        return replies[url] ?: ServerReply(404, "")
    }

    override fun stream(
        url: String,
        token: String,
        onData: (String) -> Unit,
        onEnd: (Throwable?) -> Unit,
    ): CloseableHandle {
        streamed = onData
        streamedUrl = url
        ended = onEnd
        return CloseableHandle {}
    }
}

/** Runs [block], whose fake transport never suspends, to its end. */
private fun <T> runServer(block: suspend () -> T): T {
    var outcome: Result<T>? = null
    block.startCoroutine(Continuation(EmptyCoroutineContext) { outcome = it })
    return outcome!!.getOrThrow()
}

class ServerClientTest {
    @Test
    fun leavesFilesWithTheServer() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        val url = "https://example.org/composer/upload?name=my%20oars.png"
        transport.replies[url] = ServerReply(200, """{"key":"outgoing/ab.png","size":4}""")
        assertEquals("outgoing/ab.png", runServer { core.stageFile("oars".encodeToByteArray(), "my oars.png", "image/png") })
        assertEquals(Triple(url, "image/png oars", "t0k"), transport.posts.last())
        transport.replies[url] = ServerReply(413, "oars.png is larger than 25 MB\n")
        val refused = assertFailsWith<ServerException> { runServer { core.stageFile(ByteArray(1), "my oars.png", "image/png") } }
        assertEquals("oars.png is larger than 25 MB", refused.message)
    }

    @Test
    fun asksWhetherTheServerHasChats() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        val url = "https://example.org/api/info"
        assertEquals(null, runServer { core.offersChat() })
        transport.replies[url] = ServerReply(200, """{"server":"meron","api":1,"commands":["account.list"]}""")
        assertEquals(false, runServer { core.offersChat() })
        transport.replies[url] = ServerReply(200, """{"server":"meron","api":1,"commands":["chat.accounts"]}""")
        assertEquals(true, runServer { RemoteMeronCore("https://example.org", "t0k", transport).offersChat() })
    }

    @Test
    fun asksWhereMailboxesMayBe() {
        val transport = FakeTransport()
        val url = "https://example.org/api/info"
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        assertEquals(null, runServer { core.mailServersFixed() })
        transport.replies[url] = ServerReply(200, """{"server":"meron","api":1,"mailbox_hosts":"configured"}""")
        assertEquals(true, runServer { core.mailServersFixed() })
        transport.replies[url] = ServerReply(200, """{"server":"meron","api":1,"mailbox_hosts":"any"}""")
        assertEquals(false, runServer { RemoteMeronCore("https://example.org", "t0k", transport).mailServersFixed() })
    }

    @Test
    fun normalizesServerUrls() {
        assertEquals("https://mail.example.org", normalizeServerUrl(" mail.example.org/ "))
        assertEquals("http://192.168.1.2:8090", normalizeServerUrl("http://192.168.1.2:8090"))
        assertEquals("https://example.org/meron", normalizeServerUrl("https://example.org/meron/"))
    }

    @Test
    fun readsServerInfoAndRefusesOtherServers() {
        val transport = FakeTransport()
        val api = ServerApi("example.org", transport)
        transport.replies["https://example.org/api/info"] =
            ServerReply(200, """{"server":"meron","api":1,"sign_in":"local","mailbox_hosts":"any","commands":["account.list"],"later":true}""")
        val info = runServer { api.info() }
        assertTrue(info.signsInWithUserName)
        assertTrue(info.mailboxesAnywhere)
        assertEquals(listOf("account.list"), info.commands)

        transport.replies["https://example.org/api/info"] = ServerReply(200, """{"server":"meron","api":2}""")
        assertFailsWith<ServerException> { runServer { api.info() } }
        transport.replies["https://example.org/api/info"] = ServerReply(200, "<html></html>")
        assertFailsWith<ServerException> { runServer { api.info() } }
    }

    @Test
    fun signsInAndTellsTheServersRefusal() {
        val transport = FakeTransport()
        val api = ServerApi("https://example.org", transport)
        transport.replies["https://example.org/api/sign-in"] = ServerReply(200, """{"token":"t0k","name":"ada"}""")
        assertEquals(ServerSignIn("t0k", "ada"), runServer { api.signIn("ADA", "pw \"quoted\"", "Pixel") })
        assertEquals("""{"name":"ADA","password":"pw \"quoted\"","device":"Pixel"}""", transport.posts.last().second)

        transport.replies["https://example.org/api/sign-in"] = ServerReply(401, """{"error":"Wrong user name or password."}""")
        val refused = assertFailsWith<ServerException> { runServer { api.signIn("ada", "x", "Pixel") } }
        assertEquals("Wrong user name or password.", refused.message)
        assertEquals(401, refused.status)
    }

    @Test
    fun remoteCoreAnswersAsTheLocalCore() {
        val transport = FakeTransport()
        var signedOut = 0
        val core = RemoteMeronCore("https://example.org", "t0k", transport) { signedOut++ }
        transport.replies["https://example.org/api/call"] = ServerReply(200, """{"result":{"accounts":[]}}""")
        val reply = runServer { core.invoke("account.list", "") }
        assertEquals("""{"id":1,"result":{"accounts":[]}}""", reply)
        assertEquals(Triple("https://example.org/api/call", """{"method":"account.list","params":{}}""", "t0k"), transport.posts.last())

        transport.replies["https://example.org/api/call"] = ServerReply(422, """{"error":"No such account."}""")
        assertEquals("No such account.", assertFailsWith<ServerException> { runServer { core.invoke("account.remove", """{"id":"x"}""") } }.message)

        transport.replies["https://example.org/api/call"] = ServerReply(401, """{"error":"signed out"}""")
        assertFailsWith<ServerSignedOutException> { runServer { core.invoke("account.list") } }
        assertEquals(1, signedOut)
    }

    @Test
    fun remoteCoreOffersTheCommandsTheServerLists() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        // Unknown until the server answers: each command is tried.
        assertTrue(runServer { core.offers("pgp.reply.encrypted") })
        transport.replies["https://example.org/api/info"] =
            ServerReply(200, """{"server":"meron","api":1,"commands":["mail.send"]}""")
        assertTrue(runServer { core.offers("mail.send") })
        assertFalse(runServer { core.offers("pgp.reply.encrypted") })
        assertTrue(runServer { core.offers(MobileCommand.AttachmentRead) })
    }

    @Test
    fun remoteCoreSendsFeedCommandsUnderTheSharedNames() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        transport.replies["https://example.org/api/call"] = ServerReply(200, """{"result":{"ok":true}}""")
        transport.replies["https://example.org/api/info"] =
            ServerReply(200, """{"server":"meron","api":1,"commands":["account.addRSS","rss.addFeed"]}""")
        val client = MobileMailCommandClient(core)

        runServer { client.addRssFeed(AddRssFeedParams(accountId = "rss-1", feedUrl = "https://example.com/feed.xml")) }
        assertEquals(
            """{"method":"rss.addFeed","params":{"feed_url":"https://example.com/feed.xml","account_id":"rss-1"}}""",
            transport.posts.last().second,
        )
        runServer { client.syncRss(SyncRssParams(accountId = "rss-1")) }
        assertEquals("""{"method":"mail.sync","params":{"account_id":"rss-1"}}""", transport.posts.last().second)
        runServer { client.markRssStarred(RssMarkStarredParams("rss-1#rss#feed-1", starred = true, itemKeys = listOf("a"))) }
        assertEquals(
            """{"method":"mail.markStarred","params":{"thread_id":"rss-1#rss#feed-1","starred":true,"item_keys":["a"]}}""",
            transport.posts.last().second,
        )
        assertTrue(runServer { core.offers(MobileCommand.AccountAddRss) })
        assertFalse(runServer { core.offers(MobileCommand.FeedRemove) })
    }

    @Test
    fun sendLaterMayBeOffForOneUser() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        transport.replies["https://example.org/api/info"] =
            ServerReply(200, """{"server":"meron","api":1,"commands":["scheduled.create"]}""")
        transport.replies["https://example.org/api/call"] = ServerReply(200, """{"result":{"send_later":true}}""")
        assertTrue(runServer { core.sendsLater() })
        transport.replies["https://example.org/api/call"] = ServerReply(200, """{"result":{"send_later":false}}""")
        assertFalse(runServer { core.sendsLater() })
    }

    @Test
    fun feedsAreTheServersToFetchOnlyWhereItSaysSo() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        // A server from before, or with background work off for the user.
        transport.replies["https://example.org/api/call"] = ServerReply(200, """{"result":{"feeds":true}}""")
        assertFalse(runServer { core.schedulesFeeds() })
        transport.replies["https://example.org/api/call"] = ServerReply(200, """{"result":{"feeds_scheduled":true}}""")
        assertTrue(runServer { core.schedulesFeeds() })
    }

    @Test
    fun remoteCoreReadsAttachmentsFromTheServersMedia() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        transport.files["https://example.org/media/mail-1/a%20b%C3%A9.png"] = ServerFile(200, byteArrayOf(1, 2, 3))
        assertEquals(
            """{"id":1,"result":{"data":"AQID"}}""",
            runServer { core.invoke(MobileCommand.AttachmentRead, """{"key":"mail-1/a bé.png"}""") },
        )
        assertFailsWith<ServerException> { runServer { core.invoke(MobileCommand.AttachmentRead, """{"key":"gone"}""") } }
    }

    @Test
    fun remoteCoreRelaysTheServersEvents() {
        val transport = FakeTransport()
        val core = RemoteMeronCore("https://example.org", "t0k", transport)
        val events = mutableListOf<CoreEvent>()
        core.events().subscribe { events += it }
        transport.streamed!!("""{"event":"mail.newMessages","detail":{"account":"a","folder":"INBOX"}}""")
        transport.streamed!!("not json")
        assertEquals(listOf(CoreEvent("mail.newMessages", """{"account":"a","folder":"INBOX"}""")), events)
        assertEquals("https://example.org/api/events", transport.streamedUrl)

        RemoteMeronCore("https://example.org", "t0k", transport, showsReminders = { true }).events().subscribe {}
        assertEquals("https://example.org/api/events?reminders=1", transport.streamedUrl)
    }

    @Test
    fun plainHttpToAnotherMachineIsFlagged() {
        listOf("http://mail.example.org", " HTTP://192.168.1.5:8080/meron", "http://localhost.example.org").forEach {
            assertTrue(sendsPlainText(it), it)
        }
        listOf(
            "",
            "mail.example.org",
            "https://mail.example.org",
            "http://localhost:8080",
            "http://127.0.0.1",
            "http://[::1]:8080/",
        ).forEach { assertFalse(sendsPlainText(it), it) }
    }
}
