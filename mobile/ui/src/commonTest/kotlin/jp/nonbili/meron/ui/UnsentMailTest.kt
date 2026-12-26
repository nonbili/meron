package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.DraftAttachment
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class UnsentMailTest {
    private val mail =
        UnsentMail(
            key = "compose:1",
            accountId = "account",
            to = "Ann <ann@example.com>",
            subject = "Plans",
            body = "Hello\nthere",
            encrypt = true,
            attachments = listOf(DraftAttachment("1", "a.txt", "text/plain", 5, "aGVsbG8=")),
        )

    @Test
    fun aMailComesBackAsItWasKept() {
        assertEquals(mail, UnsentMail.fromJson(mail.toJson()))
    }

    @Test
    fun aForwardKeepsItsFormattingAndPictures() {
        val forward =
            mail.copy(
                quote = ReplyQuote("", "<p>Original</p>", "marker", listOf(DraftAttachment("2", "logo.png", "image/png", 3, "AAAA", "logo"))),
                forwards =
                    jp.nonbili.meron.shared.protocol
                        .DraftForwards(messageId = "original@example.com"),
            )
        assertEquals(forward, UnsentMail.fromJson(forward.toJson()))
    }

    @Test
    fun filesTooLargeToKeepDoNotCostTheText() {
        val large = mail.copy(attachments = listOf(DraftAttachment("1", "a.bin", dataBase64 = "a".repeat(9 * 1024 * 1024))))
        assertEquals(large.copy(attachments = emptyList(), filesLeftOut = true), UnsentMail.fromJson(large.toJson()))
    }

    @Test
    fun onlyChangesAreWritten() =
        runBlocking {
            val store = UnsentMailStore()
            val written = mutableListOf<List<UnsentMail>>()
            val read: suspend () -> List<UnsentMail> = { listOf(mail) }
            store.change(read, { written += it }) { it.filterNot { kept -> kept.key == "other" } }
            assertEquals(0, written.size)
            store.change(read, { written += it }) { emptyList() }
            assertEquals(listOf(emptyList()), written)
            assertEquals(emptyList(), store.all(read))
        }

    @Test
    fun recipientsWithNoAtSignAreFound() {
        assertEquals(listOf("botest", "bob"), incompleteRecipients("Ann <ann@example.com>, botest", "", "bob"))
    }

    @Test
    fun commonFailuresHavePlainWords() {
        assertEquals("errors.refused", plainReasonKey("tcp connect: connect 192.0.2.1:465: Connection refused (os error 111)"))
        assertEquals("errors.serverNotFound", plainReasonKey("dns lookup: failed to lookup address information"))
        assertNull(plainReasonKey("mailbox is full"))
    }
}
