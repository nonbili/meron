package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.DraftAttachment
import kotlin.io.encoding.Base64
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class VoiceNotesTest {
    private var time = 0L
    private val recorder = FakeRecorder()
    private val recorded = mutableListOf<DraftAttachment>()
    private val problems = mutableListOf<VoiceNoteProblem>()
    private val notes = VoiceNotes(recorder, now = { time }, onProblem = { problems += it })

    private fun start() = notes.start { recorded += it }

    @Test
    fun stoppingAttachesTheNote() {
        start()
        time = 5_000
        notes.tick()
        assertEquals("0:05", voiceNoteTime(notes.elapsedMs))
        assertTrue(recorded.isEmpty())
        notes.finish()

        assertFalse(notes.recording)
        assertEquals("audio/mp4", recorded.single().mimeType)
        assertContentEquals(byteArrayOf(1, 2, 3), Base64.Default.decode(recorded.single().dataBase64))
    }

    @Test
    fun aDiscardedNoteIsNotAttached() {
        start()
        notes.cancel()
        notes.finish()

        assertFalse(recorder.running)
        assertTrue(recorded.isEmpty())
    }

    @Test
    fun aNoteEndsAtItsLongest() {
        start()
        time = VOICE_NOTE_MAX_MS
        notes.tick()

        assertFalse(notes.recording)
        assertEquals(1, recorded.size)
    }

    @Test
    fun aNoteTheSystemEndsIsKept() {
        start()
        recorder.running = false
        notes.tick()

        assertFalse(notes.recording)
        assertEquals(1, recorded.size)
    }

    @Test
    fun theMicrophoneIsAskedForFirst() {
        recorder.granted = false
        start()
        assertFalse(notes.recording)
        assertEquals(listOf(VoiceNoteProblem.Refused), problems)

        recorder.answer = true
        start()
        assertTrue(notes.recording)
        assertEquals(1, problems.size)
    }

    @Test
    fun anAnswerAfterLeavingStartsNothing() {
        recorder.granted = false
        recorder.answer = true
        recorder.holdAnswer = true
        start()
        notes.leave()
        recorder.pending?.invoke(true)

        assertFalse(notes.recording)
        assertFalse(recorder.running)
        assertTrue(problems.isEmpty())
    }

    @Test
    fun leavingHandsOverTheNote() {
        start()
        notes.leave()

        assertFalse(notes.recording)
        assertEquals(1, recorded.size)
    }

    @Test
    fun aRecorderThatFailsIsReported() {
        recorder.failing = true
        start()

        assertFalse(notes.recording)
        assertEquals(listOf(VoiceNoteProblem.Failed), problems)

        recorder.failing = false
        start()
        recorder.bytes = ByteArray(0)
        notes.finish()
        assertEquals(listOf(VoiceNoteProblem.Failed, VoiceNoteProblem.Failed), problems)
        assertTrue(recorded.isEmpty())
    }

    private class FakeRecorder : VoiceRecorder {
        var granted = true
        var answer = false
        var failing = false
        var holdAnswer = false
        var pending: ((Boolean) -> Unit)? = null
        override var running = false
        var bytes = byteArrayOf(1, 2, 3)

        override fun allowed(): Boolean = granted

        override fun requestAccess(onResult: (Boolean) -> Unit) {
            granted = answer
            if (holdAnswer) pending = onResult else onResult(answer)
        }

        override fun start() {
            check(!failing)
            running = true
        }

        override fun stop(): ByteArray {
            running = false
            return bytes
        }

        override fun cancel() {
            running = false
        }
    }
}
