package jp.nonbili.meron.ui

import kotlin.io.encoding.Base64
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

/** Half a second of a tone, as Ogg/Opus. */
internal val OGG_TONE =
    Base64.Default.decode(
        "T2dnUwACAAAAAAAAAAD7FfcUAAAAAP7UNQwBE09wdXNIZWFkAQE4AYC7AAAAAABPZ2dTAAAAAAAAAAAAAPsV9xQBAAAAB1pBZQE9T3B1c1RhZ3MMAAAATGF2" +
            "ZjYyLjMuMTAwAQAAAB0AAABlbmNvZGVyPUxhdmM2Mi4xMS4xMDAgbGlib3B1c09nZ1MABPheAAAAAAAA+xX3FAIAAACVC7eYGhcaFBISERESFxAVEhITExMU" +
            "EhMQDw4OFRIQCILiNEVFWJq34IhhnqHo1ofp4QOyWqAIo0EefsD3p/PgTmmJHH+wDsemDr+qHPbVYAidX678BkZDYwH0rjkh1ssagrQoCJ1fsHcyqlxL7hMp" +
            "cSoUsTBYCJ1fsHcyql5SkJihLuugiuDgCJ1fsHcvR3q1UDI9Q+BQWD8InV+wdzKqVr65CniR6gEJywidB0Wj2/0/jtg+YAeXjD4sLgickCvjTlp4TQLH3roy" +
            "02y1ZfdQ+6teCJyQK+NOWnr8ni+si0s0YAicl3jgh1Z8xZWCXX0UbBUOCcoTgAickCvjTlp4EX/HEdS0s/+GDAickCvjTlp6BVBt6GTkDIJ7WAickCtYcM5p" +
            "DPEX/C1dICgy4MwInJAr405aeuan880OEwCv0RxQCJyXeOCHVn0nTyhf1BJEkphUwgickCtYcq5o1B6NRZUr65u+s5raCJyQK+NOWnrko87JNptkuBJYCJyQ" +
            "K1hwzmkM8HJVLA37hMv2gAickCvjTlp6+wiAGxzNhrwInJd44IdWfSdOtKzBBqsInJArWHKuaNQet7lQbAicl3jgh1Z9I99fynWYCJ3QCPcY6RGQ7fuHFkvs" +
            "6vkTuluACJ6oDvwCMxg2xXNy6iGnebFACAYm6sI3rwSqW5e99L1CsA==",
    )

class OggOpusTest {
    private fun ByteArray.number(
        at: Int,
        size: Int,
    ) = (at until at + size).fold(0L) { sum, index -> (sum shl 8) or (this[index].toLong() and 0xff) }

    @Test
    fun theSoundIsPutInAnotherContainer() {
        val caf = assertNotNull(oggOpusToCaf(OGG_TONE))
        assertEquals("caff", caf.decodeToString(0, 4))
        assertEquals("opus", caf.decodeToString(28, 32))
        assertEquals(960, caf.number(40, 4))
        assertEquals("pakt", caf.decodeToString(52, 56))
        // Half a second, whatever fills up the last packet.
        assertEquals(24_000, caf.number(72, 8))
        val data = 64 + caf.number(56, 8).toInt()
        assertEquals("data", caf.decodeToString(data, data + 4))
        assertEquals((caf.size - data - 12).toLong(), caf.number(data + 4, 8))
    }

    @Test
    fun oneCutShortKeepsWhatIsThere() {
        for (size in OGG_TONE.indices) oggOpusToCaf(OGG_TONE.copyOf(size))
    }

    @Test
    fun otherFilesAreLeftAlone() {
        assertNull(oggOpusToCaf(ByteArray(0)))
        assertNull(oggOpusToCaf(ByteArray(100)))
        assertNull(oggOpusToCaf("OggS".encodeToByteArray() + ByteArray(100)))
    }
}
