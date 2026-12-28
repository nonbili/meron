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
    var ended: ((Throwable?) -> Unit)? = null

    override suspend fun post(
        url: String,
        bodyJson: String?,
        token: String?,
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

    override fun stream(
        url: String,
        token: String,
        onData: (String) -> Unit,
        onEnd: (Throwable?) -> Unit,
    ): CloseableHandle {
        streamed = onData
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
    fun signsInThroughTheBrowser() {
        val transport = FakeTransport()
        val api = ServerApi("https://example.org", transport)
        transport.replies["https://example.org/api/info"] = ServerReply(200, """{"server":"meron","api":1,"sign_in":"oidc"}""")
        assertTrue(runServer { api.info() }.signsInWithBrowser)
        assertEquals(
            "https://example.org/sign-in/app?redirect_uri=http%3A%2F%2F127.0.0.1%3A4567&state=st-1&code_challenge=c_h&device=Ada%27s%20%26%20phone",
            api.browserSignInUrl("http://127.0.0.1:4567", "st-1", "c_h", "Ada's & phone"),
        )

        transport.replies["https://example.org/api/sign-in/code"] = ServerReply(200, """{"token":"t0k","name":"ada@example.org"}""")
        assertEquals(ServerSignIn("t0k", "ada@example.org"), runServer { api.signInWithCode("c0de", "secret") })
        assertEquals("""{"code":"c0de","code_verifier":"secret"}""", transport.posts.last().second)

        transport.replies["https://example.org/api/sign-in/code"] = ServerReply(400, """{"error":"This sign-in expired. Try again."}""")
        val refused = assertFailsWith<ServerException> { runServer { api.signInWithCode("c0de", "secret") } }
        assertEquals("This sign-in expired. Try again.", refused.message)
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
    }
}
