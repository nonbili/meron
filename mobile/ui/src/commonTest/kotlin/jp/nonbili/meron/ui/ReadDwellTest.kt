package jp.nonbili.meron.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class ReadDwellTest {
    @Test
    fun marksAtOnceWithNoDelay() {
        val dwell = ReadDwell(0)
        assertEquals(listOf("a"), dwell.update(listOf("a"), nowMs = 0))
        assertNull(dwell.nextDueInMs(0))
    }

    @Test
    fun countsFromWhenEachMessageBecomesReadableNotFromOpening() {
        val dwell = ReadDwell(5_000)
        assertEquals(emptyList(), dwell.update(emptyList(), nowMs = 0))
        assertEquals(emptyList(), dwell.update(listOf("a"), nowMs = 10_000))
        assertEquals(5_000L, dwell.nextDueInMs(10_000))
        assertEquals(emptyList(), dwell.update(listOf("a", "b"), nowMs = 13_000))
        assertEquals(listOf("a"), dwell.update(listOf("a", "b"), nowMs = 15_000))
        assertEquals(3_000L, dwell.nextDueInMs(15_000))
        assertEquals(listOf("b"), dwell.update(listOf("a", "b"), nowMs = 18_000))
        assertNull(dwell.nextDueInMs(18_000))
    }

    @Test
    fun startsOverWhenAMessageStopsBeingReadable() {
        val dwell = ReadDwell(5_000)
        dwell.update(listOf("a"), nowMs = 0)
        dwell.update(emptyList(), nowMs = 4_000)
        assertNull(dwell.nextDueInMs(4_000))
        assertEquals(emptyList(), dwell.update(listOf("a"), nowMs = 5_000))
        assertEquals(emptyList(), dwell.update(listOf("a"), nowMs = 9_999))
        assertEquals(listOf("a"), dwell.update(listOf("a"), nowMs = 10_000))
    }

    @Test
    fun returnsAnIdOnceWhileItStaysReadable() {
        val dwell = ReadDwell(1_000)
        dwell.update(listOf(VIEWED_TO_BOTTOM_KEY), nowMs = 0)
        assertEquals(listOf(VIEWED_TO_BOTTOM_KEY), dwell.update(listOf(VIEWED_TO_BOTTOM_KEY), nowMs = 1_000))
        assertEquals(emptyList(), dwell.update(listOf(VIEWED_TO_BOTTOM_KEY), nowMs = 5_000))
        dwell.update(emptyList(), nowMs = 6_000)
        dwell.update(listOf(VIEWED_TO_BOTTOM_KEY), nowMs = 7_000)
        assertEquals(listOf(VIEWED_TO_BOTTOM_KEY), dwell.update(listOf(VIEWED_TO_BOTTOM_KEY), nowMs = 8_000))
    }

    @Test
    fun matchesALayoutOnlyToTheMessagesItWasMeasuredFor() {
        // Subject header, messages a and b, then the conversation end.
        val snapshot =
            ThreadScrollSnapshot(
                firstVisibleIndex = 0,
                visible = listOf(ListItemGeometry(1, 0, 100), ListItemGeometry(2, 100, 100), ListItemGeometry(3, 200, 1)),
                totalItemCount = 4,
                viewportEndOffset = 800,
                visibleKeys = listOf("a", "b", "conversation-end"),
            )
        assertTrue(layoutMatchesMessages(snapshot, headerItemCount = 1, messageIds = listOf("a", "b")))
        // An older page loaded in front: same count would shift, a new one is unseen.
        assertFalse(layoutMatchesMessages(snapshot, headerItemCount = 1, messageIds = listOf("z", "a", "b")))
        // The load-older row appeared above the messages.
        assertFalse(layoutMatchesMessages(snapshot, headerItemCount = 2, messageIds = listOf("a")))
        // Same count, different messages at the measured rows.
        assertFalse(layoutMatchesMessages(snapshot, headerItemCount = 1, messageIds = listOf("b", "c")))
    }
}
