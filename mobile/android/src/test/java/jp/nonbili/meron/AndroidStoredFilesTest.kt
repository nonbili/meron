package jp.nonbili.meron

import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class AndroidStoredFilesTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun aNameFromAMailStaysInTheAttachmentCache() {
        assertEquals("report.pdf", attachmentCacheName("report.pdf"))
        assertEquals(".._.._files_meron.db", attachmentCacheName("../../files/meron.db"))
        assertEquals("meron-file", attachmentCacheName(".."))
        assertEquals("meron-file", attachmentCacheName("  "))
    }

    @Test
    fun openedAttachmentsGoAfterADay() {
        val now = 1_800_000_000_000L
        val hour = 60 * 60 * 1000L
        folder.newFile("old.pdf").setLastModified(now - 25 * hour)
        folder.newFile("recent.pdf").setLastModified(now - 2 * hour)
        pruneAttachmentCache(folder.root, now)
        assertEquals(listOf("recent.pdf"), folder.root.list()?.toList())
    }

    @Test
    fun startingOverErasesTheMailAndNothingElse() {
        listOf("meron.db", "meron.db-wal", "meron.db-shm", "meron.dbx", "profile.json").forEach(folder::newFile)
        folder.newFolder("chat", "account")
        folder.newFolder("attachments")
        folder.newFolder("secure-media")
        assertEquals(
            setOf("meron.db", "meron.db-wal", "meron.db-shm", "chat", "attachments", "secure-media"),
            storedMail(folder.root).map { it.name }.toSet(),
        )
    }

    @Test
    fun onlyAnEncryptedStoreMissesItsKey() {
        val file = folder.newFile("meron.db")
        assertEquals(false, isEncryptedStore(file))
        file.writeBytes("SQLite format 3\u0000".toByteArray() + ByteArray(100))
        assertEquals(false, isEncryptedStore(file))
        file.writeBytes(ByteArray(100) { (it * 7).toByte() })
        assertEquals(true, isEncryptedStore(file))
    }
}
