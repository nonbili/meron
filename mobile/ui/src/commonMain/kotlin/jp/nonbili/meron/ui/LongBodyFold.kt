package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.ceil

// Folding a long message body in a chat bubble: it shows its first lines,
// faded out, above a "211 more lines" button that unfolds it in place, so the
// conversation keeps its chat rhythm and the reader can still read a long mail
// right there by scrolling the conversation. The desktop does the same (see
// longBodyFold.ts); keep the two in step.

/** A body hiding fewer lines than this shows whole: folding it would save
 *  less room than the button and its fade take. */
internal const val MIN_FOLDED_LINES = 3

/** The plain body's line height at the default font sizes, which the
 *  hidden-line count is told in. */
internal val FoldLineHeight = 21.dp

/** [FoldLineHeight] as the message font setting and the system font size grow
 *  it, so a larger font doesn't overstate the lines a fold hides. */
@Composable
internal fun scaledFoldLineHeight(): Dp =
    with(LocalDensity.current) {
        messageBodyTextStyle(TextStyle(lineHeight = FoldLineHeight.value.sp)).lineHeight.toDp()
    }

private val FoldFadeHeight = 48.dp

/** Which bodies the reader unfolded, kept for the session like the quote fold,
 *  so a bubble that scrolls out of view and back comes back the way it was left. */
internal object LongBodyFoldMemory {
    private val open = mutableSetOf<String>()

    fun isOpen(key: String): Boolean = key in open

    fun setOpen(
        key: String,
        value: Boolean,
    ) {
        if (value) open.add(key) else open.remove(key)
    }

    // Bodies whose quote was opened while unfolded: "Show less" closes it again.
    private val quoteOpenedWhileOpen = mutableSetOf<String>()

    fun markQuoteOpened(key: String) {
        quoteOpenedWhileOpen.add(key)
    }

    /** Whether "Show less" should close the body's quote too; forgets it. */
    fun takeQuoteOpened(key: String): Boolean = quoteOpenedWhileOpen.remove(key)

    // Bodies folded with "Show less" while the search was parked in them, by
    // where the search was then: kept here, not in the bubble, so a bubble the
    // list disposes and builds again stays folded while the search stays put.
    private var searchStop = 0
    private val searchDismissed = mutableMapOf<String, Int>()

    /** The in-thread search moved to another message, or closed. */
    fun searchMoved() {
        searchStop++
        searchDismissed.clear()
    }

    fun dismissSearch(key: String) {
        searchDismissed[key] = searchStop
    }

    fun isSearchDismissed(key: String): Boolean = searchDismissed[key] == searchStop
}

/**
 * Whether a long body is open, and what opened it: the fold's decisions apart
 * from Compose, so the scenarios in spec/long-message-fold.json can replay them
 * (LongMessageFoldSpecTest). The state lasts the session, under [key].
 *
 * Opening the quote opens the body too, so the quote shows at once; "Show
 * less" undoes whatever opened the body, closing a quote opened since then.
 */
internal class LongBodyFold(
    private val key: String,
) {
    var open by mutableStateOf(LongBodyFoldMemory.isOpen(key))
        private set

    // "Show less" wins over the search that opened the body, until the search
    // moves on to another message (see LongBodyFoldMemory.searchMoved).
    private var searchDismissed by mutableStateOf(LongBodyFoldMemory.isSearchDismissed(key))

    /** The quote's way to close itself, for "Show less"; null when there is none. */
    var quoteCloser: (() -> Unit)? = null

    /** Called when "Show less" folds the body, to bring it back into view. */
    var onRefold: () -> Unit = {}

    /** Whether a body that is [long] shows folded, while [searching] is parked in it. */
    fun folded(
        long: Boolean,
        searching: Boolean,
    ): Boolean = long && !open && !(searching && !searchDismissed)

    /** "… N more lines". */
    fun more() = changeOpen(true)

    /** "Show less", while [searching] is parked in the body or not. */
    fun less(searching: Boolean) {
        if (LongBodyFoldMemory.takeQuoteOpened(key)) quoteCloser?.invoke()
        if (searching) {
            searchDismissed = true
            LongBodyFoldMemory.dismissSearch(key)
        }
        changeOpen(false)
        onRefold()
    }

    /** The reader opened the quote. */
    fun quoteOpened() {
        LongBodyFoldMemory.markQuoteOpened(key)
        if (!open) changeOpen(true)
    }

    /** The search is parked in this body: it opens, and stays open once the
     *  search closes, unless the reader folded it since the search got here. */
    fun searchArrived() {
        searchDismissed = LongBodyFoldMemory.isSearchDismissed(key)
        if (!searchDismissed) changeOpen(true)
    }

    // Not setOpen: that is the JVM name of the property's own setter.
    private fun changeOpen(value: Boolean) {
        open = value
        LongBodyFoldMemory.setOpen(key, value)
    }
}

internal val LocalBodyFold = compositionLocalOf<LongBodyFold?> { null }

/** How many lines of a body [contentHeight] tall a fold at [maxHeight] would
 *  hide, or 0 when the body is short enough to show whole. */
internal fun foldedLineCount(
    contentHeight: Dp,
    maxHeight: Dp,
    lineHeight: Dp = FoldLineHeight,
): Int {
    if (lineHeight <= 0.dp || contentHeight <= maxHeight) return 0
    val hidden = ceil((contentHeight - maxHeight) / lineHeight).toInt()
    return if (hidden >= MIN_FOLDED_LINES) hidden else 0
}

/** Fades a folded body out towards its bottom edge, whatever the bubble's
 *  color underneath. */
internal fun Modifier.foldFade(): Modifier =
    graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen)
        .drawWithContent {
            drawContent()
            drawRect(
                brush =
                    Brush.verticalGradient(
                        listOf(Color.Black, Color.Transparent),
                        startY = size.height - FoldFadeHeight.toPx(),
                        endY = size.height,
                    ),
                blendMode = BlendMode.DstIn,
            )
        }

/** The pill under a folded body ("… 211 more lines") or an unfolded one
 *  ("Show less"). */
@Composable
internal fun LongBodyFoldButton(
    hiddenLines: Int,
    open: Boolean,
    color: Color,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val label =
        if (open) {
            tr("common.showLess")
        } else {
            "… " + tr("chat.moreLines", mapOf("count" to hiddenLines))
        }
    val shape = RoundedCornerShape(50)
    Box(
        modifier
            .padding(vertical = 4.dp)
            .clip(shape)
            .border(1.dp, color.copy(alpha = 0.25f), shape)
            .background(color.copy(alpha = 0.08f))
            .clickable(onClickLabel = label, onClick = onToggle)
            .padding(horizontal = 12.dp, vertical = 4.dp),
    ) {
        Text(text = label, color = color.copy(alpha = 0.8f), fontSize = 12.sp, lineHeight = 14.sp, fontWeight = FontWeight.SemiBold)
    }
}

/**
 * A plain body capped at [maxHeight]: a long one folds to its first lines
 * behind [LongBodyFoldButton], and unfolded it grows to its full height so the
 * conversation scrolls through it. [forceOpen] unfolds it while the in-thread
 * search is parked on one of its matches.
 */
@Composable
internal fun FoldablePlainBody(
    key: String,
    maxHeight: Dp,
    forceOpen: Boolean,
    color: Color,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    val fold = remember(key) { LongBodyFold(key) }
    // Zero until measured: an unmeasured body starts folded, so a long one
    // never shows whole for a moment before it folds.
    var contentHeight by remember(key) { mutableStateOf(0.dp) }
    val density = LocalDensity.current
    val hiddenLines = foldedLineCount(contentHeight, maxHeight, scaledFoldLineHeight())
    val folded = fold.folded(long = contentHeight == 0.dp || hiddenLines > 0, searching = forceOpen)
    LaunchedEffect(fold, forceOpen) {
        if (forceOpen) fold.searchArrived()
    }
    val bringIntoView = remember { BringIntoViewRequester() }
    var refolded by remember { mutableStateOf(false) }
    fold.onRefold = { refolded = true }
    // Folding a body the reader has scrolled into leaves them looking at
    // whatever came after it: bring the folded bubble back into view.
    LaunchedEffect(folded) {
        if (folded && refolded) {
            refolded = false
            bringIntoView.bringIntoView()
        }
    }
    Column(modifier.fillMaxWidth().bringIntoViewRequester(bringIntoView)) {
        Box(Modifier.fillMaxWidth()) {
            Box(
                if (folded) {
                    Modifier
                        .fillMaxWidth()
                        .heightIn(max = maxHeight)
                        .clipToBounds()
                        .foldFade()
                } else {
                    Modifier
                },
            ) {
                // Measured at its full height whatever the cap, so the count of
                // hidden lines doesn't depend on whether it is folded.
                Box(
                    Modifier
                        .wrapContentHeight(Alignment.Top, unbounded = true)
                        .onSizeChanged { contentHeight = with(density) { it.height.toDp() } },
                ) {
                    CompositionLocalProvider(LocalBodyFold provides fold) { content() }
                }
            }
            if (folded && hiddenLines > 0) {
                LongBodyFoldButton(hiddenLines, open = false, color = color, onToggle = fold::more, modifier = Modifier.align(Alignment.BottomEnd))
            }
        }
        if (fold.open && hiddenLines > 0) {
            LongBodyFoldButton(hiddenLines, open = true, color = color, onToggle = { fold.less(forceOpen) }, modifier = Modifier.align(Alignment.End))
        }
    }
}
