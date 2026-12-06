package jp.nonbili.meron.shared

import kotlin.test.Test
import kotlin.test.assertEquals

class MessageSourceParsersTest {
    @Test
    fun parsesTheSummaryFromTheProtocolEnvelope() {
        // The source spells out keys of its own; only the top-level ones count.
        val answer =
            """{"id":1,"result":{"size":5000,"source":"Subject: \"lossy\":true, \"size\":1\r\n\r\nBody","truncated":true,""" +
                """"shown":2048,"lossy":false,"headers":[{"name":"From","value":"Alice <alice@example.org>"},""" +
                """{"name":"Subject","value":"Hi"}],"auth":[{"method":"spf","result":"pass","domain":"example.org"},""" +
                """{"method":"dkim","result":"none"}],"authServer":"mx.example.net"}}"""
        val source = parseMessageSourceResponse(answer)
        assertEquals(5000, source.size)
        assertEquals(2048, source.shown)
        assertEquals(true, source.truncated)
        assertEquals(false, source.lossy)
        assertEquals("Subject: \"lossy\":true, \"size\":1\r\n\r\nBody", source.source)
        assertEquals(
            listOf(MessageSourceHeader("From", "Alice <alice@example.org>"), MessageSourceHeader("Subject", "Hi")),
            source.headers,
        )
        assertEquals(
            listOf(MessageAuthResult("spf", "pass", "example.org"), MessageAuthResult("dkim", "none")),
            source.auth,
        )
        assertEquals("mx.example.net", source.authServer)
    }

    @Test
    fun parsesTheRawMessage() {
        assertEquals("SGk=", parseMessageRawResponse("""{"id":1,"result":{"size":2,"data":"SGk="}}"""))
        assertEquals("", parseMessageRawResponse("""{"id":1,"result":{}}"""))
    }

    @Test
    fun asksForOneMessageInItsFolder() {
        assertEquals(
            """{"thread_id":"a#INBOX#t.x","message_ids":["a#INBOX#t.x#7"],"folder":"INBOX","raw":true}""",
            MessageSourceParams("a#INBOX#t.x", "a#INBOX#t.x#7", "INBOX", raw = true).toJson(),
        )
    }
}
