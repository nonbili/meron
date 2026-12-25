package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The one sound that plays in the app, or is held. Main thread only. */
internal class SoundPlayback(
    private val player: SoundPlayer,
    private val scope: CoroutineScope,
    /** Whether the microphone is in use, which would hear it. */
    private val recording: () -> Boolean = { false },
) {
    /** What it goes by, or empty. */
    var key by mutableStateOf("")
        private set

    /** Whether it is still being fetched and read. */
    var loading by mutableStateOf(false)
        private set
    var playing by mutableStateOf(false)
        private set
    var positionMs by mutableStateOf(0L)
        private set
    var durationMs by mutableStateOf(0L)
        private set

    /** Those the system can't play. */
    var unplayable by mutableStateOf(emptySet<String>())
        private set

    private var sound: Sound? = null
    private var opening: Job? = null

    /** Play it or hold it. [load] fetches its bytes, or null if they can't be had. */
    fun toggle(
        key: String,
        load: suspend () -> ByteArray?,
    ) {
        if (recording()) return
        val sound = sound
        when {
            key != this.key -> {
                open(key, load)
            }

            // Changed their mind while it was on its way.
            sound == null -> {
                stop()
            }

            playing -> {
                pause()
            }

            else -> {
                sound.play()
                tick()
            }
        }
    }

    private fun open(
        key: String,
        load: suspend () -> ByteArray?,
    ) {
        stop()
        this.key = key
        loading = true
        opening =
            scope.launch {
                val bytes =
                    try {
                        load()
                    } catch (error: CancellationException) {
                        throw error
                    } catch (error: Exception) {
                        Log.w("Meron", "couldn't fetch a sound", error)
                        null
                    }
                // Another may be wanted by now.
                ensureActive()
                if (bytes == null) {
                    stop()
                    return@launch
                }
                var opened: Sound? = null
                try {
                    withContext(ioDispatcher) { opened = player.open(bytes) }
                } catch (error: CancellationException) {
                    // It may have been opened all the same.
                    opened?.close()
                    throw error
                } catch (error: Exception) {
                    ensureActive()
                    Log.w("Meron", "couldn't play a sound", error)
                    unplayable += key
                    stop()
                    return@launch
                }
                val sound = opened ?: return@launch
                this@SoundPlayback.sound = sound
                loading = false
                durationMs = sound.durationMs
                sound.play()
                playing = sound.playing
            }
    }

    /** Keeps up with the sound, which also ends or is interrupted by itself. */
    fun tick() {
        val sound = sound ?: return
        if (sound.broken) {
            unplayable += key
            return stop()
        }
        positionMs = sound.positionMs
        playing = sound.playing
    }

    fun seek(ms: Long) {
        val sound = sound ?: return
        val at = ms.coerceIn(0, durationMs)
        sound.seek(at)
        positionMs = at
    }

    /** Hold it where it is. One still on its way isn't wanted any more. */
    fun pause() {
        if (loading) return stop()
        sound?.pause()
        tick()
    }

    fun stop() {
        opening?.cancel()
        opening = null
        sound?.close()
        sound = null
        key = ""
        loading = false
        playing = false
        positionMs = 0
        durationMs = 0
    }
}
