package jp.nonbili.meron.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import jp.nonbili.meron.shared.ThreadSummary

/** A place a card can be dropped: a column on the board, or its chip in the drop bar. */
internal data class KanbanDropZone(
    val column: KanbanColumnSpec,
    val bounds: Rect,
)

/**
 * A Kanban card carried from one column to another. A long press picks the
 * card up; let go over a column, or over its chip in the drop bar (a phone
 * shows about one column at a time), and the card goes there. Let go without
 * moving and it was a plain long press, which selects the card.
 */
internal class KanbanCardDragState(
    /** The card was put down on another column. */
    val onDrop: (thread: ThreadSummary, source: KanbanColumnSpec, target: KanbanColumnSpec) -> Unit,
    /** The card was held and let go where it was picked up. */
    val onHold: (thread: ThreadSummary) -> Unit,
    /** How far the finger may stray and still count as a hold, in pixels. */
    private val holdSlop: Float,
) {
    var thread by mutableStateOf<ThreadSummary?>(null)
        private set
    var source by mutableStateOf<KanbanColumnSpec?>(null)
        private set

    /** The finger, in root coordinates. */
    var pointer by mutableStateOf(Offset.Zero)
        private set
    private var startedAt = Offset.Zero

    /** Where on the card it was picked up, so it stays under the finger there. */
    var grab by mutableStateOf(Offset.Zero)
        private set

    /** Columns on screen, by column key, in root coordinates. */
    val columnZones = mutableStateMapOf<String, KanbanDropZone>()

    /** The drop bar's chips, by column key, in root coordinates. */
    val chipZones = mutableStateMapOf<String, KanbanDropZone>()

    /** The drop bar itself: between its chips is no column. */
    var barBounds by mutableStateOf<Rect?>(null)

    val dragging: Boolean get() = thread != null

    /** Set from the moment a long press picks a card up until it is put down. */
    private var pressTaken = false

    /**
     * For the card's click handler, which sees the release before the drag
     * does: whether it ends a long press rather than a tap. A hold let go in
     * place is taken here, as the clickable consumes that release and the drag
     * only hears of a cancel.
     */
    fun releaseHeld(): Boolean {
        if (!pressTaken) return false
        pressTaken = false
        val card = thread
        if (card != null && !lifted) onHold(card)
        return true
    }

    /** Whether the card has gone far enough to be a drag rather than a hold;
     *  once it has, carrying it back is still a drag. */
    var lifted by mutableStateOf(false)
        private set

    /** The column the card would land in now, if any other than its own. A chip
     *  sits over the columns, so it wins. */
    val target: KanbanColumnSpec?
        get() {
            val from = source ?: return null
            if (!lifted) return null
            val zone =
                chipZones.values.firstOrNull { it.bounds.contains(pointer) }
                    ?: columnZones.values
                        .firstOrNull { it.bounds.contains(pointer) }
                        ?.takeUnless { barBounds?.contains(pointer) == true }
            return zone?.column?.takeIf { kanbanColumnKey(it) != kanbanColumnKey(from) }
        }

    fun start(
        card: ThreadSummary,
        from: KanbanColumnSpec,
        at: Offset,
        grabbedAt: Offset,
    ) {
        pressTaken = true
        thread = card
        source = from
        pointer = at
        startedAt = at
        grab = grabbedAt
        lifted = false
    }

    fun moveBy(amount: Offset) {
        pointer += amount
        if ((pointer - startedAt).getDistance() > holdSlop) lifted = true
    }

    fun drop() {
        val card = thread
        val from = source
        val into = target
        val held = !lifted
        clear()
        if (card == null || from == null) return
        when {
            into != null -> onDrop(card, from, into)
            held -> onHold(card)
        }
    }

    fun cancel() = clear()

    private fun clear() {
        pressTaken = false
        thread = null
        source = null
        lifted = false
        chipZones.clear()
        barBounds = null
    }
}
