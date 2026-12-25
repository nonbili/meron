@file:OptIn(kotlinx.cinterop.ExperimentalForeignApi::class, kotlinx.cinterop.BetaInteropApi::class)

package jp.nonbili.meron.ui

import kotlinx.cinterop.addressOf
import kotlinx.cinterop.usePinned
import platform.AVFAudio.AVAudioPlayer
import platform.AVFAudio.AVAudioPlayerDelegateProtocol
import platform.AVFAudio.AVAudioSession
import platform.AVFAudio.AVAudioSessionCategoryPlayback
import platform.AVFAudio.AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation
import platform.AVFAudio.setActive
import platform.Foundation.NSData
import platform.Foundation.create
import platform.darwin.NSObject

internal class IosSoundPlayer : SoundPlayer {
    override fun open(bytes: ByteArray): Sound {
        check(bytes.isNotEmpty()) { "the file is empty" }
        val readable = oggOpusToCaf(bytes) ?: bytes
        // It would say how long it is and then not play.
        check(readable.size < 4 || readable.decodeToString(0, 4) != "OggS") { "not a sound iOS can play" }
        val data = readable.usePinned { NSData.create(bytes = it.addressOf(0), length = readable.size.toULong()) }
        // It answers with nothing to play rather than an error.
        val player = AVAudioPlayer(data = data, error = null)
        check(player.duration > 0) { "not a sound iOS can play" }
        player.prepareToPlay()
        return IosSound(player)
    }
}

private class IosSound(
    private val player: AVAudioPlayer,
) : Sound {
    private val session get() = AVAudioSession.sharedInstance()

    /** Whether the session is in use for this, which others share. */
    private var holding = false

    // The player doesn't keep it.
    private val ending =
        object : NSObject(), AVAudioPlayerDelegateProtocol {
            override fun audioPlayerDidFinishPlaying(
                player: AVAudioPlayer,
                successfully: Boolean,
            ) = release()
        }

    init {
        player.delegate = ending
    }

    override val durationMs: Long get() = (player.duration * 1000).toLong()
    override val positionMs: Long get() = (player.currentTime * 1000).toLong()
    override val playing: Boolean get() = player.isPlaying()

    override fun play() {
        // So that it is heard with the phone on silent, as in other chat apps.
        session.setCategory(AVAudioSessionCategoryPlayback, error = null)
        holding = session.setActive(true, error = null)
        if (!player.play()) {
            Log.w("Meron", "a sound didn't start")
            release()
        }
    }

    override fun pause() {
        player.pause()
        release()
    }

    override fun seek(ms: Long) {
        player.currentTime = ms / 1000.0
    }

    override fun close() {
        player.delegate = null
        player.stop()
        release()
    }

    // Lets music that was playing go on.
    private fun release() {
        if (!holding) return
        holding = false
        session.setActive(false, withOptions = AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation, error = null)
    }
}
