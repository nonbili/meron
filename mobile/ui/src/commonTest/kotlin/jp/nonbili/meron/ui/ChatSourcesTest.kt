package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatFolder
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ChatSourcesTest {
    private fun chat(
        id: Long,
        account: String = "a",
        seconds: Long = 0,
        unread: Long = 0,
    ) = Chat(accountId = account, id = id, title = "Chat $id", lastDate = seconds * 1000, unread = unread)

    private fun mail(
        id: String,
        seconds: Long,
    ) = ThreadSummary(id = id, accountId = "m", folder = "INBOX", subject = id, sender = "", preview = "", unread = false, dateEpochSeconds = seconds)

    private fun keys(rows: List<MixedRow>) = rows.map { if (it is MixedRow.OfChat) "chat ${it.chat.id}" else it.key }

    @Test
    fun aSourceListsAnAccountsChatsASpacesOrOne() {
        val chats = listOf(chat(1), chat(2), chat(1, account = "b"))
        val folders = listOf(ChatFolder(accountId = "a", id = 7, title = "Space", chatIds = listOf(2)))
        val ids = { account: String, folder: String -> chatsIn(account, folder, chats, folders).map { it.accountId to it.id } }
        assertEquals(listOf("a" to 1L, "a" to 2L), ids("chat:a", "all"))
        assertEquals(listOf("a" to 2L), ids("chat:a", "space-7"))
        assertEquals(listOf("a" to 1L), ids("chat:a", "chat-1"))
        // A space of another account, one that is gone, and a mail account of the same id.
        assertEquals(emptyList(), ids("chat:b", "space-7"))
        assertEquals(emptyList(), ids("chat:a", "space-8"))
        assertEquals(emptyList(), ids("a", "all"))
    }

    @Test
    fun chatsStandAmongMailByDateAndOlderOnesWaitForMoreMail() {
        val threads = listOf(mail("new", 30), mail("old", 10))
        val chats = listOf(chat(1, seconds = 5), chat(2, seconds = 20), chat(3, seconds = 40))
        assertEquals(listOf("chat 3", "new", "chat 2", "old", "chat 1"), keys(mixChats(threads, chats, hasMore = false)))
        assertEquals(listOf("chat 3", "new", "chat 2", "old"), keys(mixChats(threads, chats, hasMore = true)))
        assertEquals(listOf("chat 3", "chat 2", "chat 1"), keys(mixChats(emptyList(), chats, hasMore = true)))
    }

    @Test
    fun aNarrowedListKeepsOnlyChatsThatCanMatch() {
        assertTrue(chatPassesFilter(chat(1), FilterMode.All, attachmentsOnly = false))
        assertFalse(chatPassesFilter(chat(1), FilterMode.Unread, attachmentsOnly = false))
        assertTrue(chatPassesFilter(chat(1, unread = 2), FilterMode.Unread, attachmentsOnly = false))
        assertFalse(chatPassesFilter(chat(1, unread = 2), FilterMode.Starred, attachmentsOnly = false))
        assertFalse(chatPassesFilter(chat(1), FilterMode.All, attachmentsOnly = true))
    }

    @Test
    fun mailIsNotMovedIntoAColumnOfChats() {
        val move = resolveKanbanColumnMove(mail("t", 1), KanbanColumnSpec("m", "INBOX"), KanbanColumnSpec("chat:a", "all"), emptyList())
        assertEquals(KanbanColumnMoveResolution.Blocked("kanban.drop.chatTarget"), move)
    }
}
