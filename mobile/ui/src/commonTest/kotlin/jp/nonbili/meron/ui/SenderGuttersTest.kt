package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MessageBody
import kotlin.test.Test
import kotlin.test.assertEquals

class SenderGuttersTest {
    private fun message(
        id: String,
        from: String,
        name: String = from,
    ) = MessageBody(id = id, from = name, fromAddr = "$from@example.com", to = "", subject = "", body = "", dateEpochSeconds = 0)

    private fun gutters(vararg messages: MessageBody) = senderGutters(messages.toList(), "me@example.com")

    @Test
    fun noGutterWhileOnlyOneOtherPersonWrote() {
        assertEquals(emptyMap(), gutters(message("1", "ann"), message("2", "me"), message("3", "ann")))
    }

    @Test
    fun avatarIsOnTheFirstMessageOfEachRun() {
        val thread = arrayOf(message("1", "ann"), message("2", "ann"), message("3", "bob"), message("4", "me"), message("5", "bob"))
        assertEquals(
            mapOf("1" to SenderGutter.Avatar, "2" to SenderGutter.Empty, "3" to SenderGutter.Avatar, "5" to SenderGutter.Avatar),
            gutters(*thread),
        )
    }

    @Test
    fun peopleAServiceWritesForAreToldApart() {
        assertEquals(2, gutters(message("1", "notifications", "Ann"), message("2", "notifications", "Bob")).size)
    }
}
