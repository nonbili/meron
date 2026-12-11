package jp.nonbili.meron.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class RetentionDigitsTest {
    @Test
    fun blankIsZeroAndOnlyWhatTheCoreTakesParses() {
        assertEquals(0L, parseRetentionDigits(""))
        assertEquals(50L, parseRetentionDigits("50"))
        assertEquals(4294967295L, parseRetentionDigits("4294967295"))
        assertNull(parseRetentionDigits("4294967296"))
        assertNull(parseRetentionDigits("99999999999999999999"))
    }
}
