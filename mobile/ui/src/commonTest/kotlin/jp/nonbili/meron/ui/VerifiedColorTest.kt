package jp.nonbili.meron.ui

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import kotlin.test.Test
import kotlin.test.assertTrue

class VerifiedColorTest {
    @Test
    fun verifiedGreenIsReadableOnSentBubbles() {
        // Meron Dark, Graphite, Meron Light and Dawn.
        listOf(0xFF153F33, 0xFF3C4552, 0xFFDCEDE5, 0xFFF8DCDC).map { Color(it) }.forEach { bubble ->
            val lights = listOf(bubble.luminance(), verifiedColor(bubble).luminance()).sorted()
            assertTrue((lights[1] + 0.05f) / (lights[0] + 0.05f) >= 4.5f, "$bubble")
        }
    }
}
