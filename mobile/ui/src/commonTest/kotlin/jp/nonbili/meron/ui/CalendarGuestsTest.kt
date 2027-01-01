package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.protocol.Attendee
import jp.nonbili.meron.shared.protocol.EventDetails
import jp.nonbili.meron.shared.protocol.Guest
import jp.nonbili.meron.shared.protocol.Person
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class CalendarGuestsTest {
    @Test
    fun guestsSurviveTheFieldsThatHoldThem() {
        val text =
            guestText(
                EventDetails(
                    organizer = Person(addr = "sam@example.org"),
                    attendees =
                        listOf(
                            Attendee(addr = "SAM@example.org"),
                            Attendee(name = "Doe, Maya", addr = "maya@example.com"),
                            Attendee(addr = "lee@example.com", optional = true),
                        ),
                ),
            )
        assertEquals(
            listOf(Guest("Doe, Maya", "maya@example.com", false), Guest("", "lee@example.com", true)),
            guestsOf(text),
        )
    }

    @Test
    fun someoneInBothFieldsIsNeeded() {
        val guests = guestsOf(GuestText(required = "maya@example.com", optional = "Maya@example.com, lee@example.com"))
        assertEquals(listOf("maya@example.com" to false, "lee@example.com" to true), guests.map { it.addr to it.optional })
    }

    @Test
    fun onlyWhoIsInvitedCounts() {
        val opened = GuestText(required = "maya@example.com, lee@example.com, ")
        assertTrue(sameGuests(opened, GuestText(required = "lee@example.com, Maya@example.com")))
        assertFalse(sameGuests(opened, GuestText(required = "maya@example.com", optional = "lee@example.com")))
    }
}
