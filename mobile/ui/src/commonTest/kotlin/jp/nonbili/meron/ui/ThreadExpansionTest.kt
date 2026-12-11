package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MessageBody
import kotlin.test.Test
import kotlin.test.assertEquals

class ThreadExpansionTest {
    private fun message(
        id: String,
        date: Long,
        unread: Boolean = false,
    ) = MessageBody(id = id, from = "Sender", to = "me@mail.localhost", subject = id, body = id, dateEpochSeconds = date, unread = unread)

    private fun ThreadScreenUi.collapsed(messages: List<MessageBody>): List<String> {
        noteMessages(messages)
        return messages.filterNot { isExpanded(it, activeSearchId = "", searchMatches = emptyList()) }.map { it.id }
    }

    @Test
    fun unreadMessagesFromAnOlderPageArriveCollapsed() {
        val ui = ThreadScreenUi()
        val shown = listOf(message("read", 20), message("unread", 30, unread = true), message("newest", 40))
        assertEquals(listOf("read"), ui.collapsed(shown))

        // Scrolling up loads history: unread or not, it is older than what showed.
        val older = listOf(message("old-1", 5, unread = true), message("old-2", 10, unread = true))
        assertEquals(listOf("old-1", "old-2", "read"), ui.collapsed(older + shown))

        // New mail arriving unread still opens, not only the newest of it.
        val replies = listOf(message("reply-1", 50, unread = true), message("reply-2", 60, unread = true))
        assertEquals(listOf("old-1", "old-2", "read"), ui.collapsed(older + shown + replies))
    }

    @Test
    fun anOlderPageSharingTheOldestShownDateArrivesCollapsed() {
        val ui = ThreadScreenUi()
        // A feed batch stamped the same second, split across pages.
        val shown = listOf(message("shown", 10, unread = true), message("newest", 10, unread = true))
        assertEquals(emptyList(), ui.collapsed(shown))
        val older = listOf(message("older", 10, unread = true))
        assertEquals(listOf("older"), ui.collapsed(older + shown))
    }
}
