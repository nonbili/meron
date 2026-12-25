package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import jp.nonbili.meron.shared.DraftAttachment
import kotlin.io.encoding.Base64
import kotlin.time.TimeSource

/** About 14 MB, which mail servers still take once encoded. */
internal const val VOICE_NOTE_MAX_MS = 30 * 60 * 1000L

internal enum class VoiceNoteProblem {
    Refused,
    Failed,
}

/** The one voice note that can be under way, from the tap to the attachment. */
internal class VoiceNotes(
    private val recorder: VoiceRecorder,
    private val now: () -> Long = monotonicMillis(),
    private val onProblem: (VoiceNoteProblem) -> Unit,
) {
    var recording by mutableStateOf(false)
        private set
    var elapsedMs by mutableStateOf(0L)
        private set

    private var startedAt = 0L

    /** Set apart from the requests for messages left since. */
    private var request = 0
    private var onRecorded: (DraftAttachment) -> Unit = {}

    /** Starts recording, once the user lets the app use the microphone. */
    fun start(onRecorded: (DraftAttachment) -> Unit) {
        if (recording) return
        if (!recorder.allowed()) {
            val asked = ++request
            recorder.requestAccess { granted ->
                when {
                    !granted -> onProblem(VoiceNoteProblem.Refused)
                    asked == request -> start(onRecorded)
                }
            }
            return
        }
        runCatching { recorder.start() }
            .onSuccess {
                this.onRecorded = onRecorded
                startedAt = now()
                elapsedMs = 0
                recording = true
            }.onFailure {
                Log.w("Meron", "couldn't start a voice note", it)
                recorder.cancel()
                onProblem(VoiceNoteProblem.Failed)
            }
    }

    fun tick() {
        if (!recording) return
        elapsedMs = now() - startedAt
        // A phone call ends it too, and what was said until then is kept.
        if (elapsedMs >= VOICE_NOTE_MAX_MS || !recorder.running) finish()
    }

    /** Stops recording and hands over the note. */
    fun finish() {
        if (!recording) return
        recording = false
        elapsedMs = now() - startedAt
        val deliver = onRecorded
        onRecorded = {}
        runCatching { voiceNoteAttachment(recorder.stop(), currentTimeMillis()) }
            .onSuccess(deliver)
            .onFailure {
                Log.w("Meron", "couldn't finish a voice note", it)
                onProblem(VoiceNoteProblem.Failed)
            }
    }

    /** The message went out of sight. It may still be the one being written, so
     *  a note under way is handed over; one not begun yet no longer is. */
    fun leave() {
        ++request
        finish()
    }

    /** Stops recording and drops the note. */
    fun cancel() {
        if (!recording) return
        recording = false
        onRecorded = {}
        recorder.cancel()
    }
}

private fun monotonicMillis(): () -> Long {
    val origin = TimeSource.Monotonic.markNow()
    return { origin.elapsedNow().inWholeMilliseconds }
}

internal fun voiceNoteAttachment(
    bytes: ByteArray,
    epochMillis: Long,
): DraftAttachment {
    check(bytes.isNotEmpty()) { "the recording is empty" }
    val at = localDateParts(epochMillis)

    fun two(value: Int) = value.toString().padStart(2, '0')
    val stamp = "${at.year}-${two(at.month)}-${two(at.day)}-${two(at.hour)}${two(at.minute)}"
    return DraftAttachment(
        // Apart from another note's of the same minute.
        id = "voice-note-$epochMillis",
        displayName = "voice-note-$stamp${two((epochMillis / 1000 % 60).toInt())}.m4a",
        mimeType = "audio/mp4",
        sizeBytes = bytes.size.toLong(),
        dataBase64 = Base64.Default.encode(bytes),
    )
}
