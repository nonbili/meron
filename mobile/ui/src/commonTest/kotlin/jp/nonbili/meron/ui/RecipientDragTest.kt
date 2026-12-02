package jp.nonbili.meron.ui

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class RecipientDragTest {
    private val fields = mapOf("to" to "a@x.com, Bob <b@y.com>, ", "cc" to "c@z.com, ", "bcc" to "")

    @Test
    fun aChipMovesToTheEndOfAnotherField() {
        assertEquals(
            mapOf("to" to "a@x.com, ", "cc" to "c@z.com, Bob <b@y.com>, "),
            moveRecipient(fields, DraggedRecipient("to", 1, "Bob <b@y.com>"), "cc"),
        )
        assertEquals(
            mapOf("cc" to "", "bcc" to "c@z.com, "),
            moveRecipient(fields, DraggedRecipient("cc", 0, "c@z.com"), "bcc"),
        )
    }

    @Test
    fun whatIsBeingTypedStaysBehindTheChips() {
        assertEquals(
            mapOf("to" to "a@x.com, bo", "cc" to "c@z.com, Bob <b@y.com>, d"),
            moveRecipient(
                mapOf("to" to "a@x.com, Bob <b@y.com>, bo", "cc" to "c@z.com, d"),
                DraggedRecipient("to", 1, "Bob <b@y.com>"),
                "cc",
            ),
        )
    }

    @Test
    fun aChipThatChangedOrStaysInItsFieldDoesNotMove() {
        assertNull(moveRecipient(fields, DraggedRecipient("to", 0, "z@x.com"), "cc"))
        assertNull(moveRecipient(fields, DraggedRecipient("to", 0, "a@x.com"), "to"))
    }
}
