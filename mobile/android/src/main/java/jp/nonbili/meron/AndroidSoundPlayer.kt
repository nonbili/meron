package jp.nonbili.meron

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaDataSource
import android.media.MediaPlayer
import android.util.Log
import androidx.core.content.ContextCompat
import jp.nonbili.meron.ui.Sound
import jp.nonbili.meron.ui.SoundPlayer

class AndroidSoundPlayer(
    private val context: Context,
) : SoundPlayer {
    override fun open(bytes: ByteArray): Sound {
        val player = MediaPlayer()
        try {
            player.setAudioAttributes(
                AudioAttributes
                    .Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                    .build(),
            )
            player.setDataSource(BytesSource(bytes))
            player.prepare()
            return AndroidSound(context, player)
        } catch (error: Exception) {
            player.release()
            throw error
        }
    }
}

private class BytesSource(
    private val bytes: ByteArray,
) : MediaDataSource() {
    override fun readAt(
        position: Long,
        buffer: ByteArray,
        offset: Int,
        size: Int,
    ): Int {
        if (position >= bytes.size) return -1
        val count = minOf(size.toLong(), bytes.size - position).toInt()
        bytes.copyInto(buffer, offset, position.toInt(), position.toInt() + count)
        return count
    }

    override fun getSize(): Long = bytes.size.toLong()

    override fun close() = Unit
}

private class AndroidSound(
    private val context: Context,
    private val player: MediaPlayer,
) : Sound {
    private val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var closed = false

    /** Whether it plays, and other apps were asked to be quiet. */
    private var holding = false
    private val focus =
        AudioManager.OnAudioFocusChangeListener { change ->
            // Others may be heard over it for a moment, as notifications are.
            if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) pause()
        }

    /** Headphones were taken off: not everybody around is to hear it. */
    private val unplugged =
        object : BroadcastReceiver() {
            override fun onReceive(
                context: Context,
                intent: Intent,
            ) = pause()
        }

    init {
        player.setOnCompletionListener {
            if (closed) return@setOnCompletionListener
            player.seekTo(0)
            release()
        }
        // Without this an error counts as its end. Nothing can be done with the
        // player after one.
        player.setOnErrorListener { _, what, extra ->
            Log.w("Meron", "a sound broke off: $what $extra")
            broken = true
            close()
            true
        }
    }

    override val durationMs: Long = player.duration.coerceAtLeast(0).toLong()
    override val positionMs: Long get() = if (closed) 0 else player.currentPosition.toLong()

    // The player says it is over before it is back at 0.
    override val playing: Boolean get() = holding
    override var broken = false
        private set

    // The newer way needs Android 8.
    @Suppress("DEPRECATION")
    override fun play() {
        if (closed) return
        if (!holding) {
            val answer = audio.requestAudioFocus(focus, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
            // As during a phone call.
            if (answer != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return
            val noisy = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
            ContextCompat.registerReceiver(context, unplugged, noisy, ContextCompat.RECEIVER_NOT_EXPORTED)
            holding = true
        }
        player.start()
    }

    override fun pause() {
        if (playing) player.pause()
        release()
    }

    override fun seek(ms: Long) {
        if (!closed) player.seekTo(ms.toInt())
    }

    override fun close() {
        if (closed) return
        closed = true
        release()
        player.release()
    }

    @Suppress("DEPRECATION")
    private fun release() {
        if (!holding) return
        holding = false
        audio.abandonAudioFocus(focus)
        context.unregisterReceiver(unplugged)
    }
}
