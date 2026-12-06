package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.SendStatus
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class MessageSourceTest {
    private fun message(
        id: String = "a#INBOX#t.x#7",
        folderId: String = "INBOX",
        folderRole: String = "",
        sendStatus: SendStatus = SendStatus.None,
    ) = MessageBody(id = id, folderId = folderId, folderRole = folderRole, from = "", to = "", subject = "", body = "", sendStatus = sendStatus)

    @Test
    fun onlyServerCopiesHaveAnOriginal() {
        assertTrue(messageHasOriginal(message(), isRss = false))
        assertFalse(messageHasOriginal(message(), isRss = true))
        assertFalse(messageHasOriginal(message(folderId = "Drafts"), isRss = false))
        // A localized Drafts folder is known by its role.
        assertFalse(messageHasOriginal(message(folderId = "Entwürfe", folderRole = "drafts"), isRss = false))
        assertFalse(messageHasOriginal(message(id = "local-send-1-0"), isRss = false))
        assertFalse(messageHasOriginal(message(sendStatus = SendStatus.Failed), isRss = false))
    }

    @Test
    fun emlFilenameDropsWhatFileSystemsReject() {
        assertEquals("Re Invoice 12.eml", emlFilename("Re: Invoice <12>?"))
        assertEquals("message.eml", emlFilename(" ..\u0007/ "))
        assertEquals("a".repeat(120) + ".eml", emlFilename("a".repeat(200)))
        // 120 bytes of UTF-8, as on the desktop: 40 three-byte characters.
        assertEquals("あ".repeat(40) + ".eml", emlFilename("あ".repeat(100)))
        // A character never splits: 119 bytes, then one that doesn't fit.
        assertEquals("a".repeat(119) + ".eml", emlFilename("a".repeat(119) + "😀"))
    }
}
