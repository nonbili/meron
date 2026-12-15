package jp.nonbili.meron.ui

import androidx.compose.ui.unit.dp
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class LongBodyFoldTest {
    @Test
    fun testLeavesBodyThatFitsWhole() {
        assertEquals(0, foldedLineCount(360.dp, 360.dp))
        assertEquals(0, foldedLineCount(120.dp, 360.dp))
    }

    // Folding away a line or two would save less room than the button takes.
    @Test
    fun testLeavesBodyJustOverCapWhole() {
        assertEquals(0, foldedLineCount(360.dp + FoldLineHeight * (MIN_FOLDED_LINES - 1), 360.dp))
    }

    @Test
    fun testCountsHiddenLinesIncludingPartlyHiddenOne() {
        assertEquals(11, foldedLineCount(360.dp + FoldLineHeight * 10 + 5.dp, 360.dp))
    }

    // The list disposes a bubble scrolled out of view and builds it anew when
    // it comes back, while the search stays where it was.
    @Test
    fun testShowLessOverSearchSurvivesBubbleBuiltAgain() {
        val key = "fold-test-rebuilt"
        LongBodyFoldMemory.searchMoved()
        LongBodyFold(key).apply {
            searchArrived()
            less(searching = true)
        }
        val rebuilt = LongBodyFold(key)
        rebuilt.searchArrived()
        assertTrue(rebuilt.folded(long = true, searching = true))

        LongBodyFoldMemory.searchMoved()
        LongBodyFoldMemory.searchMoved()
        val returned = LongBodyFold(key)
        returned.searchArrived()
        assertFalse(returned.folded(long = true, searching = true))
    }

    // Full wins over scrolling inside, which the reader leaves set under it.
    @Test
    fun testLongMessagesFromItsTwoSettings() {
        assertEquals(LongMessages.Fold, longMessages(full = false, scroll = false))
        assertEquals(LongMessages.Scroll, longMessages(full = false, scroll = true))
        assertEquals(LongMessages.Full, longMessages(full = true, scroll = false))
        assertEquals(LongMessages.Full, longMessages(full = true, scroll = true))
    }
}
