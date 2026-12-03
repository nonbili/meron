package jp.nonbili.meron.ui

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.sign

/** A release at least this fast downwards dismisses, however short the pull.
 *  Pulls up past the bottom take the full distance: a quick flick there is as
 *  often a check for more content as a wish to leave. */
private const val DISMISS_VELOCITY = 1000f

/**
 * Pulling a full-screen view down past the top of its content, or up past its
 * bottom, to close it: the message reader back to its conversation, a
 * conversation back to its list.
 * The view follows the finger with growing resistance, shrinking and fading as
 * it goes, and closes when let go far or fast enough; otherwise it springs back.
 */
@Stable
internal class PullToDismissState(
    private val scope: CoroutineScope,
    private val dismissDistancePx: Float,
    private val fallbackHeightPx: Float,
) {
    /** How far the view is out: positive pulled down, negative pulled up. */
    var distancePx by mutableFloatStateOf(0f)
        private set

    /** The height of the view being pulled, which it slides off by to close. */
    var heightPx by mutableFloatStateOf(0f)

    /** Whether the touch in progress went down with the content at its top, or
     *  at its bottom. A scroll that reaches an end mid-drag stops there instead
     *  of pulling. */
    internal var armedTop = false
    internal var armedBottom = false

    /** Which way the pull in progress goes: 1 down, -1 up, 0 at rest. */
    private var direction = 0f

    private var dismissed = false
    private var settling = false
    private var settle: Job? = null

    val canPull: Boolean get() = !dismissed && !settling

    /** How much of each pixel dragged the view moves, less the further it is out. */
    private fun resistance(): Float = if (heightPx > 0f) (1f - (abs(distancePx) / heightPx).coerceIn(0f, 1f)).coerceAtLeast(0.3f) else 0.8f

    /** Moves the view by a drag of [dy]; returns how much of it was taken. At
     *  rest, the drag's own direction starts the pull that way. */
    fun dragBy(dy: Float): Float {
        if (!canPull || dy == 0f) return 0f
        if (direction == 0f) direction = sign(dy)
        val dir = direction
        val resistance = resistance()
        val outward = dy * dir
        val magnitude = abs(distancePx)
        // Pushing back only takes what returns the view to rest.
        val taken = if (outward < 0f) outward.coerceAtLeast(-magnitude / resistance) else outward
        val next = (magnitude + taken * resistance).coerceAtLeast(0f)
        distancePx = next * dir
        if (next == 0f) direction = 0f
        return taken * dir
    }

    fun release(
        velocityY: Float,
        onDismiss: () -> Unit,
    ) {
        if (!canPull || distancePx == 0f) return
        settling = true
        settle =
            scope.launch {
                try {
                    val down = distancePx > 0f
                    if (abs(distancePx) >= dismissDistancePx || (down && velocityY > DISMISS_VELOCITY)) {
                        val target = (if (heightPx > 0f) heightPx else fallbackHeightPx) * if (down) 1f else -1f
                        animate(distancePx, target, velocityY, spring(stiffness = Spring.StiffnessMediumLow)) { value, _ ->
                            distancePx = value
                        }
                        dismissed = true
                        onDismiss()
                    } else {
                        animate(distancePx, 0f, velocityY, spring(stiffness = Spring.StiffnessMedium)) { value, _ ->
                            distancePx = value
                        }
                        distancePx = 0f
                        direction = 0f
                    }
                } finally {
                    settling = false
                }
            }
    }

    /** Stops a settle in flight, which must not close or move what shows next. */
    fun stop() {
        settle?.cancel()
        settle = null
    }

    /** Puts a view that was pulled away back in place, for when it shows again. */
    fun reset() {
        stop()
        distancePx = 0f
        direction = 0f
        dismissed = false
    }
}

@Composable
internal fun rememberPullToDismissState(key: Any? = Unit): PullToDismissState {
    val scope = rememberCoroutineScope()
    val density = LocalDensity.current
    return remember(key, density) {
        with(density) { PullToDismissState(scope, dismissDistancePx = 120.dp.toPx(), fallbackHeightPx = 800.dp.toPx()) }
    }
}

/** Moves, shrinks and fades the view being pulled; goes on its outermost layout. */
internal fun Modifier.pullToDismissLayer(state: PullToDismissState): Modifier =
    onSizeChanged { state.heightPx = it.height.toFloat() }
        .graphicsLayer {
            translationY = state.distancePx
            val progress = if (state.heightPx > 0f) (abs(state.distancePx) / state.heightPx).coerceIn(0f, 1f) else 0f
            alpha = 1f - progress * 0.4f
            // Fades each thing drawn rather than an offscreen copy of the view:
            // Android's WebView cannot be drawn into one (hwui crashes natively
            // in its GL functor), and the mail bodies under a pull are those.
            compositingStrategy = CompositingStrategy.ModulateAlpha
            scaleX = 1f - progress * 0.05f
            scaleY = 1f - progress * 0.05f
        }

/**
 * Pulls from the scrolling content inside: a drag down that started with it at
 * its top ([isAtTop], read as the finger goes down), or a drag up that started
 * with it at its bottom ([isAtBottom]), and that nothing nested in it scrolls,
 * moves the view instead of the content. Flings never pull, so momentum
 * carrying the content to an end stops there. Without [isAtTop] the view never
 * moves down, and without [isAtBottom] it never moves up: a drag that way only
 * ever scrolls the content.
 */
@Composable
internal fun Modifier.pullToDismiss(
    state: PullToDismissState,
    enabled: Boolean = true,
    isAtTop: (() -> Boolean)? = null,
    isAtBottom: (() -> Boolean)? = null,
    onDismiss: () -> Unit,
): Modifier {
    if (!enabled) return this
    val atTop by rememberUpdatedState(isAtTop)
    val atBottom by rememberUpdatedState(isAtBottom)
    val dismiss by rememberUpdatedState(onDismiss)
    val connection =
        remember(state) {
            object : NestedScrollConnection {
                // Once pulling, the view takes the whole drag, either way.
                override fun onPreScroll(
                    available: Offset,
                    source: NestedScrollSource,
                ): Offset {
                    if (source != NestedScrollSource.UserInput || !state.canPull) return Offset.Zero
                    if (state.distancePx != 0f && available.y != 0f) return Offset(0f, state.dragBy(available.y))
                    return Offset.Zero
                }

                // Before that, a drag pulls only with what everything inside
                // left over, so a capped message bubble scrolls through its own
                // body first. Anything inside scrolling during the touch
                // disarms it, so reaching an end mid-drag stops there.
                override fun onPostScroll(
                    consumed: Offset,
                    available: Offset,
                    source: NestedScrollSource,
                ): Offset {
                    if (source != NestedScrollSource.UserInput || !state.canPull) return Offset.Zero
                    if (consumed.y != 0f) {
                        state.armedTop = false
                        state.armedBottom = false
                        return Offset.Zero
                    }
                    if (available.y > 0f && state.armedTop && atTop?.invoke() == true) return Offset(0f, state.dragBy(available.y))
                    if (available.y < 0f && state.armedBottom && atBottom?.invoke() == true) return Offset(0f, state.dragBy(available.y))
                    return Offset.Zero
                }

                override suspend fun onPreFling(available: Velocity): Velocity {
                    if (!state.canPull || state.distancePx == 0f) return Velocity.Zero
                    state.release(available.y, dismiss)
                    return available
                }
            }
        }
    return pointerInput(state) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            state.armedTop = atTop?.invoke() == true
            state.armedBottom = atBottom?.invoke() == true
        }
    }.nestedScroll(connection)
}

/** Pulls from a bar that does not scroll, wherever the content is. */
@Composable
internal fun Modifier.pullToDismissHandle(
    state: PullToDismissState,
    enabled: Boolean = true,
    onDismiss: () -> Unit,
): Modifier {
    if (!enabled) return this
    val dismiss by rememberUpdatedState(onDismiss)
    return pointerInput(state) {
        detectVerticalDragGestures(
            // Only ever down from here, as the bar sits at the top.
            onVerticalDrag = { _, dragAmount -> if (state.distancePx > 0f || dragAmount > 0f) state.dragBy(dragAmount) },
            onDragEnd = { state.release(0f, dismiss) },
            onDragCancel = { state.release(0f, dismiss) },
        )
    }
}
