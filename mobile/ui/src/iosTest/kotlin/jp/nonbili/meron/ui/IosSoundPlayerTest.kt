package jp.nonbili.meron.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFails

class IosSoundPlayerTest {
    @Test
    fun aVoiceMessageFromTelegramCanBePlayed() {
        val sound = IosSoundPlayer().open(OGG_TONE)
        assertEquals(500.0, sound.durationMs.toDouble(), 10.0)
        sound.seek(200)
        assertEquals(200.0, sound.positionMs.toDouble(), 10.0)
        sound.close()
    }

    @Test
    fun whatIsNoSoundIsRefused() {
        assertFails { IosSoundPlayer().open(ByteArray(0)) }
        assertFails { IosSoundPlayer().open(ByteArray(100)) }
    }
}
