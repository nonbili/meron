package jp.nonbili.meron

import android.util.Base64
import androidx.test.platform.app.InstrumentationRegistry
import jp.nonbili.meron.ui.Sound
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidSoundPlayerTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val player = AndroidSoundPlayer(instrumentation.targetContext)

    /** Half a second of a tone, as Ogg/Opus. */
    private val tone =
        Base64.decode(
            "T2dnUwACAAAAAAAAAAD7FfcUAAAAAP7UNQwBE09wdXNIZWFkAQE4AYC7AAAAAABPZ2dTAAAAAAAAAAAAAPsV9xQBAAAAB1pBZQE9T3B1c1RhZ3MMAAAATGF2" +
                "ZjYyLjMuMTAwAQAAAB0AAABlbmNvZGVyPUxhdmM2Mi4xMS4xMDAgbGlib3B1c09nZ1MABPheAAAAAAAA+xX3FAIAAACVC7eYGhcaFBISERESFxAVEhITExMU" +
                "EhMQDw4OFRIQCILiNEVFWJq34IhhnqHo1ofp4QOyWqAIo0EefsD3p/PgTmmJHH+wDsemDr+qHPbVYAidX678BkZDYwH0rjkh1ssagrQoCJ1fsHcyqlxL7hMp" +
                "cSoUsTBYCJ1fsHcyql5SkJihLuugiuDgCJ1fsHcvR3q1UDI9Q+BQWD8InV+wdzKqVr65CniR6gEJywidB0Wj2/0/jtg+YAeXjD4sLgickCvjTlp4TQLH3roy" +
                "02y1ZfdQ+6teCJyQK+NOWnr8ni+si0s0YAicl3jgh1Z8xZWCXX0UbBUOCcoTgAickCvjTlp4EX/HEdS0s/+GDAickCvjTlp6BVBt6GTkDIJ7WAickCtYcM5p" +
                "DPEX/C1dICgy4MwInJAr405aeuan880OEwCv0RxQCJyXeOCHVn0nTyhf1BJEkphUwgickCtYcq5o1B6NRZUr65u+s5raCJyQK+NOWnrko87JNptkuBJYCJyQ" +
                "K1hwzmkM8HJVLA37hMv2gAickCvjTlp6+wiAGxzNhrwInJd44IdWfSdOtKzBBqsInJArWHKuaNQet7lQbAicl3jgh1Z9I99fynWYCJ3QCPcY6RGQ7fuHFkvs" +
                "6vkTuluACJ6oDvwCMxg2xXNy6iGnebFACAYm6sI3rwSqW5e99L1CsA==",
            Base64.DEFAULT,
        )

    private fun <T> onMain(work: () -> T): T {
        var result: Result<T>? = null
        instrumentation.runOnMainSync { result = runCatching(work) }
        return result!!.getOrThrow()
    }

    private fun Sound.untilHeld() {
        val end = System.currentTimeMillis() + 5_000
        while (onMain { playing }) {
            assertTrue("it goes on and on", System.currentTimeMillis() < end)
            Thread.sleep(20)
        }
    }

    @Test
    fun aSoundPlaysToItsEndAndAgain() {
        val sound = player.open(tone)
        assertEquals(500.0, sound.durationMs.toDouble(), 50.0)
        repeat(2) {
            onMain { sound.play() }
            assertTrue(onMain { sound.playing })
            sound.untilHeld()
            assertEquals(0L, onMain { sound.positionMs })
        }
        onMain {
            sound.play()
            sound.pause()
            assertFalse(sound.playing)
            sound.play()
            sound.close()
            sound.close()
            assertFalse(sound.playing)
            assertEquals(0L, sound.positionMs)
        }
    }

    @Test
    fun whatIsNoSoundIsRefused() {
        assertThrows(Exception::class.java) { player.open(ByteArray(0)) }
        assertThrows(Exception::class.java) { player.open(ByteArray(100)) }
    }
}
