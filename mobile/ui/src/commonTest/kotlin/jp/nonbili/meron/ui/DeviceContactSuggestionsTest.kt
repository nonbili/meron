package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.ContactSuggestion
import kotlin.test.Test
import kotlin.test.assertEquals

class DeviceContactSuggestionsTest {
    private fun contacts(
        prefix: String,
        count: Int,
    ) = List(count) { ContactSuggestion(name = "", addr = "$prefix$it@example.com") }

    @Test
    fun deviceContactsFollowTheKnownOnes() {
        val known = contacts("mail", 2)
        val device = contacts("device", 2)

        assertEquals(known + device, mergeRecipientSuggestions(known, device))
    }

    @Test
    fun anAddressIsListedOnce() {
        val known = listOf(ContactSuggestion("Bea", "bea@example.com"))
        val device =
            listOf(
                ContactSuggestion("Bea B", "Bea@Example.com"),
                ContactSuggestion("Carol", "carol@example.com"),
                ContactSuggestion("Carol C", "CAROL@example.com"),
            )

        assertEquals(listOf("Bea", "Carol"), mergeRecipientSuggestions(known, device).map { it.name })
    }

    @Test
    fun aFullListKeepsPlacesForDeviceContacts() {
        val known = contacts("mail", 6)
        val device = contacts("device", 6)

        assertEquals(known.take(4) + device.take(2), mergeRecipientSuggestions(known, device))
        assertEquals(known.take(5) + device.take(1), mergeRecipientSuggestions(known, device.take(1)))
        assertEquals(known, mergeRecipientSuggestions(known, emptyList()))
        assertEquals(device, mergeRecipientSuggestions(emptyList(), device))
    }
}
