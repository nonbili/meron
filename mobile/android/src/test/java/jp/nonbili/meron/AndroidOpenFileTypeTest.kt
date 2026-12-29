package jp.nonbili.meron

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class AndroidOpenFileTypeTest {
    private val types = mapOf("pdf" to "application/pdf", "pkg" to "application/vnd.android.package-archive")

    private fun resolve(
        fileName: String,
        mimeType: String,
    ) = resolvedOpenMimeType(fileName, mimeType, types::get)

    @Test
    fun genericOrBlankTypeComesFromTheExtension() {
        assertEquals("application/pdf", resolve("hiking_map.pdf", "application/octet-stream"))
        assertEquals("application/pdf", resolve("hiking_map.PDF", "Application/Octet-Stream; name=\"hiking_map.PDF\""))
        assertEquals("application/pdf", resolve("hiking_map.pdf", ""))
    }

    @Test
    fun unknownExtensionStaysGeneric() {
        assertEquals("application/octet-stream", resolve("mystery.bin", "application/octet-stream"))
        assertEquals("application/octet-stream", resolve("pdf", ""))
    }

    @Test
    fun specificTypeIsKept() {
        assertEquals("text/plain", resolve("notes.pdf", "text/plain"))
    }

    @Test
    fun packageTypeFromTheExtensionIsBlocked() {
        assertFalse(isSafeAttachmentToOpen("update.pkg", resolve("update.pkg", "application/octet-stream")))
    }
}
