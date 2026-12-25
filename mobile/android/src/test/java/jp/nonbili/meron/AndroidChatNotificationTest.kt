package jp.nonbili.meron

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidChatNotificationTest {
    private val arrival =
        ChatArrival(
            accountId = "a",
            chatId = 7,
            title = "Friends",
            count = 2,
            messageId = 31,
            sender = "Ada",
            text = "Lunch?",
            kind = "",
            canSend = true,
        )

    @Test
    fun aChatIsNamedWithWhoWroteAndHowMuch() {
        assertEquals("Friends (2)", chatNotificationTitle(arrival, "Chats"))
        assertEquals("Ada: Lunch?", chatNotificationText(arrival, "", "Chats"))
        val direct = arrival.copy(title = "", count = 1, sender = "", text = "")
        assertEquals("Chats", chatNotificationTitle(direct, "Chats"))
        assertEquals("Photo", chatNotificationText(direct, "Photo", "Chats"))
        assertEquals("Chats", chatNotificationText(direct, "", "Chats"))
    }

    @Test
    fun aNotificationGoesOnceItsMessageWasRead() {
        fun covers(
            account: String,
            chat: Long,
            vararg left: Long,
        ) = ChatSettlement(account, chat, left.toList()).covers("a", 7, 31)
        assertTrue(covers("a", 7))
        assertTrue(covers("a", 7, 30))
        assertFalse(covers("a", 7, 30, 31))
        assertFalse(covers("a", 8))
        // The whole account was muted, paused or removed.
        assertTrue(covers("a", 0))
        assertFalse(covers("b", 0))
        // That a reply wasn't sent is for the user to dismiss.
        assertFalse(ChatSettlement("a", 7, emptyList()).covers("a", 7, 0))
        assertFalse(ChatSettlement("a", 0, emptyList()).covers("a", 7, 0))
    }

    @Test
    fun aLateSettlementLeavesWhatCameAfterIt() {
        assertFalse(ChatSettlement("a", 7, emptyList(), until = 30).covers("a", 7, 31))
        assertTrue(ChatSettlement("a", 7, emptyList(), until = 31).covers("a", 7, 31))
    }

    @Test
    fun aMessageIsUnreadIfAmongTheNewestOnes() {
        // The second is this account's own.
        val messages = listOf(33L to true, 32L to false, 31L to true)
        assertFalse(isChatMessageUnread(messages, 31, 1))
        assertTrue(isChatMessageUnread(messages, 31, 2))
        assertTrue(isChatMessageUnread(messages, 33, 1))
        assertTrue(isChatMessageUnread(messages, 9, 5))
    }
}
