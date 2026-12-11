package jp.nonbili.meron.shared.protocol

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class ProtocolJsonTest {
    @Test
    fun readsEveryReplyField() {
        val reply =
            decodeProtocol<MessageReply>(
                """{"to":"Ann <ann@example.com>","cc":"bob@example.com","all_to":"Ann <ann@example.com>",""" +
                    """"all_cc":"bob@example.com, cy@example.com","all_adds_recipients":true,"accepts_replies":false}""",
            )
        assertEquals(
            MessageReply(
                to = "Ann <ann@example.com>",
                cc = "bob@example.com",
                allTo = "Ann <ann@example.com>",
                allCc = "bob@example.com, cy@example.com",
                allAddsRecipients = true,
                acceptsReplies = false,
            ),
            reply,
        )
    }

    @Test
    fun missingAndNullFieldsTakeTheirDefaults() {
        assertEquals(MessageReply(to = "ann@example.com"), decodeProtocol<MessageReply>("""{"to":"ann@example.com"}"""))
        assertEquals(MessageReply(), decodeProtocol<MessageReply>("""{"to":null,"accepts_replies":null}"""))
    }

    @Test
    fun skipsFieldsItDoesNotKnow() {
        assertEquals(MessageReply(to = "ann@example.com"), decodeProtocol<MessageReply>("""{"to":"ann@example.com","later":1}"""))
    }

    @Test
    fun malformedRepliesReadAsNone() {
        assertNull(decodeProtocol<MessageReply>("""{"accepts_replies":"yes"}"""))
        assertNull(decodeProtocol<MessageReply>("not json"))
    }

    @Test
    fun enumValuesReadBackAsTheWordsTheCoreSends() {
        assertEquals("no_key", wireName(CryptoProblem.NO_KEY))
        assertEquals("unconfirmed", wireName(Trust.UNCONFIRMED))
    }
}
