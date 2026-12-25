@file:OptIn(kotlinx.cinterop.ExperimentalForeignApi::class)

package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.ContactSuggestion
import kotlinx.cinterop.pointed
import kotlinx.cinterop.value
import platform.Contacts.CNAuthorizationStatusDenied
import platform.Contacts.CNAuthorizationStatusNotDetermined
import platform.Contacts.CNAuthorizationStatusRestricted
import platform.Contacts.CNContact
import platform.Contacts.CNContactEmailAddressesKey
import platform.Contacts.CNContactFetchRequest
import platform.Contacts.CNContactFormatter
import platform.Contacts.CNContactFormatterStyle
import platform.Contacts.CNContactStore
import platform.Contacts.CNEntityType
import platform.Contacts.CNLabeledValue
import platform.darwin.dispatch_async
import platform.darwin.dispatch_get_main_queue

/** The contacts of the iOS Contacts app. */
internal class IosDeviceContacts : DeviceContacts {
    private val store = CNContactStore()

    // Anything else is access: to every contact, or to those the user picked.
    override fun allowed(): Boolean =
        when (CNContactStore.authorizationStatusForEntityType(CNEntityType.CNEntityTypeContacts)) {
            CNAuthorizationStatusNotDetermined, CNAuthorizationStatusDenied, CNAuthorizationStatusRestricted -> false
            else -> true
        }

    override fun requestAccess(onResult: (Boolean) -> Unit) {
        store.requestAccessForEntityType(CNEntityType.CNEntityTypeContacts) { _, _ ->
            dispatch_async(dispatch_get_main_queue()) { onResult(allowed()) }
        }
    }

    // The store's own predicates match names, but only whole addresses, so go
    // through the contacts instead.
    override fun search(
        query: String,
        limit: Int,
    ): List<ContactSuggestion> {
        val found = mutableListOf<ContactSuggestion>()
        val keys =
            listOf(
                CNContactFormatter.descriptorForRequiredKeysForStyle(CNContactFormatterStyle.CNContactFormatterStyleFullName),
                CNContactEmailAddressesKey,
            )
        store.enumerateContactsWithFetchRequest(CNContactFetchRequest(keysToFetch = keys), error = null) { contact, stop ->
            if (contact != null) found += contact.matching(query)
            if (found.size >= limit) stop?.pointed?.value = true
        }
        return found.take(limit)
    }

    private fun CNContact.matching(query: String): List<ContactSuggestion> {
        val addresses = emailAddresses.mapNotNull { ((it as? CNLabeledValue)?.value as? String)?.trim() }.filter { '@' in it }
        if (addresses.isEmpty()) return emptyList()
        val name =
            CNContactFormatter.stringFromContact(this, CNContactFormatterStyle.CNContactFormatterStyleFullName).orEmpty().trim()
        val named = name.contains(query, ignoreCase = true)
        return addresses
            .filter { named || it.contains(query, ignoreCase = true) }
            .map { ContactSuggestion(name = name, addr = it) }
    }
}
