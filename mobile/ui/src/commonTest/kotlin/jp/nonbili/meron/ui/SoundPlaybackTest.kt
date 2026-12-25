package jp.nonbili.meron.ui

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class SoundPlaybackTest {
    private class FakeSound : Sound {
        override val durationMs = 5_000L
        override var positionMs = 0L
        override var playing = false
        var closed = false
        override var broken = false

        override fun play() {
            playing = true
        }

        override fun pause() {
            playing = false
        }

        override fun seek(ms: Long) {
            positionMs = ms
        }

        override fun close() {
            playing = false
            closed = true
        }
    }

    private class FakePlayer : SoundPlayer {
        val opened = mutableListOf<FakeSound>()

        /** While one is being opened, off the main thread. */
        var meanwhile: () -> Unit = {}

        override fun open(bytes: ByteArray): Sound {
            meanwhile()
            check(bytes.isNotEmpty())
            return FakeSound().also { opened += it }
        }
    }

    private val player = FakePlayer()

    private fun run(work: suspend CoroutineScope.(SoundPlayback) -> Unit) =
        runBlocking {
            work(SoundPlayback(player, this))
            coroutineContext.cancelChildren()
        }

    private suspend fun until(condition: () -> Boolean) = withTimeout(5_000) { while (!condition()) delay(1) }

    private val bytes: suspend () -> ByteArray? = { byteArrayOf(1) }

    @Test
    fun aSoundIsPlayedAndHeld() =
        run { sounds ->
            sounds.toggle("a", bytes)
            assertTrue(sounds.loading)
            until { sounds.playing }
            assertFalse(sounds.loading)
            assertEquals(5_000, sounds.durationMs)
            sounds.seek(9_000)
            assertEquals(5_000, sounds.positionMs)
            sounds.seek(2_000)
            sounds.toggle("a", bytes)
            assertFalse(sounds.playing)
            assertEquals(2_000, sounds.positionMs)
            sounds.toggle("a", bytes)
            assertTrue(sounds.playing)
            assertEquals(1, player.opened.size)

            // Its end.
            player.opened[0].playing = false
            player.opened[0].positionMs = 0
            sounds.tick()
            assertFalse(sounds.playing)
            assertEquals(0, sounds.positionMs)
        }

    @Test
    fun nothingPlaysIntoARecording() =
        runBlocking {
            var recording = true
            val sounds = SoundPlayback(player, this) { recording }
            sounds.toggle("a", bytes)
            assertEquals("", sounds.key)
            recording = false
            sounds.toggle("a", bytes)
            until { sounds.playing }
            coroutineContext.cancelChildren()
        }

    @Test
    fun onlyOnePlays() =
        run { sounds ->
            sounds.toggle("a", bytes)
            until { sounds.playing }
            sounds.toggle("b", bytes)
            assertTrue(player.opened[0].closed)
            until { sounds.playing }
            assertEquals("b", sounds.key)
        }

    @Test
    fun oneNoLongerWantedDoesNotPlay() =
        run { sounds ->
            val fetched = CompletableDeferred<ByteArray?>()
            sounds.toggle("a") { fetched.await() }
            sounds.toggle("a") { fetched.await() }
            fetched.complete(byteArrayOf(1))
            delay(20)
            assertEquals("", sounds.key)
            assertTrue(player.opened.all { it.closed })
        }

    @Test
    fun oneThatFailsLateLeavesTheNextAlone() =
        run { sounds ->
            val opening = CompletableDeferred<Unit>()
            val failing = CompletableDeferred<Unit>()
            player.meanwhile = {
                player.meanwhile = {}
                opening.complete(Unit)
                runBlocking { failing.await() }
            }
            sounds.toggle("a") { ByteArray(0) }
            opening.await()
            sounds.toggle("b", bytes)
            until { sounds.playing }
            failing.complete(Unit)
            delay(50)
            assertEquals("b", sounds.key)
            assertTrue(sounds.playing)
            assertEquals(emptySet(), sounds.unplayable)
        }

    @Test
    fun oneThatBreaksOffIsNoted() =
        run { sounds ->
            sounds.toggle("a", bytes)
            until { sounds.playing }
            player.opened[0].broken = true
            sounds.tick()
            assertEquals("", sounds.key)
            assertEquals(setOf("a"), sounds.unplayable)
        }

    @Test
    fun oneThatCannotBeFetchedMayBeLater() =
        run { sounds ->
            sounds.toggle("a") { error("offline") }
            until { !sounds.loading }
            assertEquals("", sounds.key)
            assertEquals(emptySet(), sounds.unplayable)
        }

    @Test
    fun whatCannotBePlayedIsNoted() =
        run { sounds ->
            sounds.toggle("a") { ByteArray(0) }
            until { !sounds.loading }
            assertEquals(setOf("a"), sounds.unplayable)

            // One that couldn't be fetched may be, later.
            sounds.toggle("b") { null }
            until { !sounds.loading }
            assertEquals(setOf("a"), sounds.unplayable)
            assertEquals("", sounds.key)
        }
}
