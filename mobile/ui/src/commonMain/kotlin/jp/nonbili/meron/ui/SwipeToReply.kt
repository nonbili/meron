package jp.nonbili.meron.ui

import androidx.compose.animation.core.animate
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.AbsoluteAlignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlin.math.abs

/** How far left a message is dragged for letting go to answer it. */
private val REPLY_DISTANCE = 56.dp

/** Whether a drag is a swipe left on a message: far enough past the touch slop
 *  that what scrolls sideways inside it has had its say, and clearly sideways. */
internal fun claimsReplySwipe(
    dx: Float,
    dy: Float,
    slop: Float,
): Boolean = dx < -slop * CLAIM_SLOP_FACTOR && abs(dx) > abs(dy) * 2

/**
 * A message that answers to a swipe left, as in Telegram: it follows the finger,
 * uncovering a reply arrow, and springs back. Inside the conversation's own
 * swipe ([threadSwipe]), so it takes the drag first; a swipe right is left to
 * that. Null [onReply] leaves every drag alone.
 */
@Composable
internal fun SwipeToReply(
    onReply: (() -> Unit)?,
    content: @Composable () -> Unit,
) {
    val reply by rememberUpdatedState(onReply)
    val haptics = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    var offsetPx by remember { mutableFloatStateOf(0f) }
    val gesture =
        if (onReply == null) {
            Modifier
        } else {
            Modifier.pointerInput(Unit) {
                val slop = viewConfiguration.touchSlop
                val distance = REPLY_DISTANCE.toPx()
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    var dx = 0f
                    var dy = 0f
                    while (true) {
                        val event = awaitPointerEvent()
                        // A second finger is a pinch, the mail body's.
                        if (event.changes.size > 1) return@awaitEachGesture
                        val change = event.changes.firstOrNull { it.id == down.id } ?: return@awaitEachGesture
                        if (!change.pressed || change.isConsumed) return@awaitEachGesture
                        dx += change.positionChange().x
                        dy += change.positionChange().y
                        if (abs(dy) > slop && abs(dy) >= abs(dx)) return@awaitEachGesture
                        if (dx > slop * CLAIM_SLOP_FACTOR) return@awaitEachGesture
                        if (claimsReplySwipe(dx, dy, slop)) {
                            change.consume()
                            break
                        }
                    }
                    var drag = 0f
                    var armed = false
                    var lifted = false
                    try {
                        while (true) {
                            val event = awaitPointerEvent()
                            val change = event.changes.firstOrNull { it.id == down.id } ?: break
                            drag = (drag + change.positionChange().x).coerceAtMost(0f)
                            change.consume()
                            // Past the point that answers, it gives only a little more.
                            offsetPx = if (-drag <= distance) drag else -distance + (drag + distance) * 0.2f
                            val past = -drag >= distance
                            if (past && !armed) haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            armed = past
                            if (!change.pressed) {
                                lifted = true
                                break
                            }
                        }
                    } finally {
                        // Cancelled too: the message must not stay pushed aside.
                        scope.launch { animate(offsetPx, 0f) { value, _ -> offsetPx = value } }
                    }
                    if (lifted && armed) reply?.invoke()
                }
            }
        }
    Box(Modifier.fillMaxWidth().then(gesture)) {
        if (offsetPx < 0f) {
            Icon(
                Icons.AutoMirrored.Filled.Reply,
                contentDescription = null,
                modifier =
                    Modifier
                        .align(AbsoluteAlignment.CenterRight)
                        .padding(8.dp)
                        .size(24.dp)
                        .graphicsLayer {
                            val shown = (-offsetPx / REPLY_DISTANCE.toPx()).coerceIn(0f, 1f)
                            alpha = shown
                            scaleX = shown
                            scaleY = shown
                        },
                tint = MaterialTheme.colorScheme.primary,
            )
        }
        Box(Modifier.fillMaxWidth().then(if (onReply == null) Modifier else Modifier.graphicsLayer { translationX = offsetPx })) { content() }
    }
}
