package jp.nonbili.meron.ui

import androidx.compose.material3.LocalTextStyle
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp

/**
 * The width of the widest of [labels] set in [style], for a label column the
 * rows share: a translated label longer than the English ones then widens the
 * column instead of breaking mid-word. Only the labels shown count, so the
 * column narrows again when a row goes away.
 */
@Composable
internal fun rememberLabelColumnWidth(
    labels: List<String>,
    style: TextStyle,
): Dp {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    // A Text merges its style over the local one: measure the same.
    val textStyle = LocalTextStyle.current.merge(style)
    return remember(labels, textStyle, density) {
        val widest =
            labels.maxOfOrNull {
                measurer.measure(it, textStyle, softWrap = false, maxLines = 1, density = density).size.width
            } ?: 0
        with(density) { widest.toDp() }
    }
}
