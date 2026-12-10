package jp.nonbili.meron.ui

import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.lazy.LazyListItemInfo
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * A Kanban column carried along the board to a new place. A long press on its
 * header picks it up; the other columns make way as it passes their middle, and
 * the board scrolls when it is carried to an edge (a phone shows about one
 * column at a time). Letting go saves the new order.
 */
internal class KanbanColumnDragState(
    private val listState: LazyListState,
    private val scope: CoroutineScope,
    /** How near an edge of the board the finger must be to scroll it, in pixels. */
    private val edgeZone: Float,
    /** The fastest the board scrolls under a carried column, in pixels a frame. */
    private val maxScrollStep: Float,
    /** The row runs right to left: its offsets count from the right edge. */
    private val rtl: Boolean,
    /** How far past the halfway point a column must be carried to swap, so it
     *  doesn't flick back and forth there. In pixels. */
    private val swapSlop: Float,
    /** The carried column was put down [delta] places from where it was. */
    private val onMove: (key: String, delta: Int) -> Unit,
) {
    /** The key of the column being carried, if any. */
    var key by mutableStateOf<String?>(null)
        private set

    /** The board's column keys in the order shown while a column is carried. */
    var order by mutableStateOf<List<String>?>(null)
        private set

    private var startIndex = -1

    /** The column's leading edge on the board when it was picked up. */
    private var startOffset = 0f

    /** How far the finger has gone since. */
    private var dragged by mutableFloatStateOf(0f)

    /** Where on the column it was picked up, from its leading edge. */
    private var grab = 0f

    /** Where the carried column goes in the row after the last swap, until the
     *  row has laid it out there: no further swap is measured against the old
     *  layout. */
    private var swappedTo: Int? = null
    private var autoScroll: Job? = null

    val dragging: Boolean get() = key != null

    private fun itemInfo(itemKey: String): LazyListItemInfo? = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.key == itemKey }

    /** How far to shift [itemKey] from its place in the row: the carried column
     *  follows the finger, the rest sit where the row puts them. */
    fun translationOf(itemKey: String): Float {
        if (itemKey != key) return 0f
        val item = itemInfo(itemKey) ?: return 0f
        val shift = startOffset + dragged - item.offset
        return if (rtl) -shift else shift
    }

    /** Picks [itemKey] up, grabbed [grabbedAt] pixels from its left edge.
     *  Whether it could be: it has to be on screen. */
    fun start(
        itemKey: String,
        columnKeys: List<String>,
        grabbedAt: Float,
    ): Boolean {
        // One column at a time: a second finger can't take it over.
        if (key != null) return false
        val item = itemInfo(itemKey) ?: return false
        val index = columnKeys.indexOf(itemKey)
        if (index < 0) return false
        key = itemKey
        order = columnKeys
        startIndex = index
        startOffset = item.offset.toFloat()
        dragged = 0f
        grab = if (rtl) item.size - grabbedAt else grabbedAt
        swappedTo = null
        autoScroll =
            scope.launch {
                while (isActive) {
                    val step = scrollStep()
                    // The finger stays put while the board slides under it,
                    // so the column keeps up by its own reckoning.
                    if (step != 0f) listState.scrollBy(step)
                    // Every frame, not only on a move: one swap a layout, so a
                    // column carried past several in one move catches up here.
                    swapIfPassed()
                    withFrameNanos { }
                }
            }
        return true
    }

    /** The finger moved [amount] pixels to the right. */
    fun dragBy(amount: Float) {
        if (key == null) return
        dragged += if (rtl) -amount else amount
        swapIfPassed()
    }

    /** Puts the carried column down where it shows, among [columnKeys], the
     *  board's columns now: one may have come or gone during the drag. */
    fun drop(columnKeys: List<String>) {
        val carried = key
        val shown = order
        if (carried != null && shown != null) {
            val from = columnKeys.indexOf(carried)
            val to = shown.filter { it in columnKeys }.indexOf(carried)
            // Saved before the shown order is let go, so the board doesn't
            // flick back to the old order for a frame.
            if (from >= 0 && to >= 0 && to != from) onMove(carried, to - from)
        }
        clear()
    }

    fun cancel() = clear()

    private fun clear() {
        autoScroll?.cancel()
        autoScroll = null
        key = null
        order = null
        startIndex = -1
        dragged = 0f
        swappedTo = null
    }

    private fun scrollStep(): Float {
        val carried = key ?: return 0f
        if (itemInfo(carried) == null) return 0f
        val info = listState.layoutInfo
        val finger = startOffset + dragged + grab
        val start = info.viewportStartOffset.toFloat()
        val end = info.viewportEndOffset.toFloat()
        return when {
            finger < start + edgeZone -> -maxScrollStep * ((start + edgeZone - finger) / edgeZone).coerceIn(0f, 1f)
            finger > end - edgeZone -> maxScrollStep * ((finger - (end - edgeZone)) / edgeZone).coerceIn(0f, 1f)
            else -> 0f
        }
    }

    /** Swaps the carried column with its neighbour once it is nearer the place
     *  the swap would give it than its own: about half over a neighbour of its
     *  width. A narrow column carried past a wide one so lands in sight; going
     *  by the neighbour's middle would throw its place off screen. */
    private fun swapIfPassed() {
        val carried = key ?: return
        val shown = order ?: return
        val item = itemInfo(carried) ?: return
        swappedTo?.let { if (item.index != it) return }
        swappedTo = null
        val start = startOffset + dragged
        val visible = listState.layoutInfo.visibleItemsInfo
        val neighbour =
            visible.firstOrNull { other ->
                val otherKey = other.key as? String ?: return@firstOrNull false
                if (otherKey == carried || otherKey !in shown) return@firstOrNull false
                when (other.index) {
                    // Swapped, the carried column would end where the neighbour ends.
                    item.index + 1 -> {
                        val swappedStart = other.offset + other.size - item.size
                        start > (item.offset + swappedStart) / 2f + swapSlop
                    }

                    // Or start where it starts.
                    item.index - 1 -> {
                        start < (item.offset + other.offset) / 2f - swapSlop
                    }

                    else -> {
                        false
                    }
                }
            } ?: return
        val from = shown.indexOf(carried)
        val to = shown.indexOf(neighbour.key as String)
        if (from < 0 || to < 0) return
        val first = listState.firstVisibleItemIndex
        val firstOffset = listState.firstVisibleItemScrollOffset
        order = shown.toMutableList().apply { add(to, removeAt(from)) }
        swappedTo = neighbour.index
        // The row keeps its first visible item in place by key, so moving that
        // one would drag the board along; the next layout of the new order holds
        // the scroll where it is instead.
        if (first == item.index || first == neighbour.index) {
            // The column that comes first may be narrower than the scroll into
            // it; kept within it, the carried column stays laid out.
            val firstSize = if (first == item.index) neighbour.size else item.size
            listState.requestScrollToItem(first, firstOffset.coerceAtMost(firstSize - 1).coerceAtLeast(0))
        }
    }
}

/**
 * Lets a long press on this column (its header, or the whole of a minimized
 * column) pick it up and carry it. Once it is held, the gesture takes every
 * move and the release ahead of what is inside, so a button under the finger
 * isn't also pressed.
 */
internal fun Modifier.kanbanColumnDragHandle(
    drag: KanbanColumnDragState,
    key: String,
    columnKeys: () -> List<String>,
    onPickUp: () -> Unit,
): Modifier =
    pointerInput(drag, key) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            val press = awaitLongPressOrCancellation(down.id) ?: return@awaitEachGesture
            if (!drag.start(key, columnKeys(), press.position.x)) return@awaitEachGesture
            onPickUp()
            var dropped = false
            try {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    val change = event.changes.firstOrNull { it.id == press.id } ?: break
                    if (!change.pressed) {
                        change.consume()
                        dropped = true
                        drag.drop(columnKeys())
                        break
                    }
                    drag.dragBy(change.positionChange().x)
                    change.consume()
                }
            } finally {
                if (!dropped) drag.cancel()
            }
        }
    }
