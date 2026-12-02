package jp.nonbili.meron.ui

import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import jp.nonbili.meron.shared.joinRecipientEntries

/** The composer's recipient fields, in the order they are shown. */
internal val RECIPIENT_FIELDS = listOf("to", "cc", "bcc")

/** A chip picked up from [field], where it was the [index]th. */
internal data class DraggedRecipient(
    val field: String,
    val index: Int,
    val entry: String,
)

/**
 * A recipient chip being dragged between the composer's To, Cc and Bcc. The
 * fields report where they are on screen; the chip being dragged reports the
 * finger, so the field under it can light up and take the drop.
 */
internal class RecipientDragState(
    /** Move [dragged] to the end of field `to`. */
    val onMove: (dragged: DraggedRecipient, to: String) -> Unit,
    /** A chip was picked up, or put down ([dragged] is then null). */
    val onDragChanged: (dragging: Boolean) -> Unit = {},
) {
    var dragged by mutableStateOf<DraggedRecipient?>(null)
        private set

    /** The finger, in root coordinates. */
    var pointer by mutableStateOf(Offset.Zero)
        private set

    /** Where on the chip it was picked up, so it stays under the finger there. */
    var grab by mutableStateOf(Offset.Zero)
        private set

    /** Each recipient field's bounds in root coordinates. */
    val fieldBounds = mutableStateMapOf<String, Rect>()

    /** The field the chip would land in now, if any other than its own. */
    val target: String?
        get() {
            val chip = dragged ?: return null
            return fieldBounds.entries
                .firstOrNull { (_, bounds) -> bounds.contains(pointer) }
                ?.key
                ?.takeIf { it != chip.field }
        }

    fun start(
        chip: DraggedRecipient,
        at: Offset,
        grabbedAt: Offset,
    ) {
        dragged = chip
        pointer = at
        grab = grabbedAt
        onDragChanged(true)
    }

    fun moveBy(amount: Offset) {
        pointer += amount
    }

    fun drop() {
        val chip = dragged
        val into = target
        dragged = null
        if (chip != null && into != null) onMove(chip, into)
        onDragChanged(false)
    }

    fun cancel() {
        dragged = null
        onDragChanged(false)
    }
}

/** The composer's drag of recipient chips, for the chips and fields inside it. */
internal val LocalRecipientDrag = compositionLocalOf<RecipientDragState?> { null }

/**
 * The fields after [chip] moved to the end of field [to]'s chips, ahead of
 * anything being typed there; null when the chip is no longer where it was
 * picked up. Only the two fields that changed are in the result.
 */
internal fun moveRecipient(
    fields: Map<String, String>,
    chip: DraggedRecipient,
    to: String,
): Map<String, String>? {
    if (chip.field == to) return null
    val (source, sourceTyped) = parseRecipients(fields[chip.field].orEmpty())
    if (source.getOrNull(chip.index) != chip.entry) return null
    val (target, targetTyped) = parseRecipients(fields[to].orEmpty())
    val remaining = source.filterIndexed { index, _ -> index != chip.index }
    return mapOf(
        chip.field to if (remaining.isEmpty()) sourceTyped else joinRecipientEntries(remaining + sourceTyped),
        to to joinRecipientEntries(target + chip.entry + targetTyped),
    )
}
