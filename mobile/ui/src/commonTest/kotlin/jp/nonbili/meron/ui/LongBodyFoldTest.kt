package jp.nonbili.meron.ui

import androidx.compose.ui.unit.dp
import kotlin.test.Test
import kotlin.test.assertEquals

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
}
