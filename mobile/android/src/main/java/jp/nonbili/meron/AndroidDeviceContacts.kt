package jp.nonbili.meron

import android.Manifest
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.ContactsContract
import android.provider.ContactsContract.CommonDataKinds.Email
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.ui.DeviceContacts

/** The address book Android's apps share. Create it with the activity, as it
 *  registers for the permission dialog's answer. */
class AndroidDeviceContacts(
    private val activity: ComponentActivity,
) : DeviceContacts {
    private var pendingRequest: ((Boolean) -> Unit)? = null

    private val requestPermission =
        activity.registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            val callback = pendingRequest
            pendingRequest = null
            callback?.invoke(granted)
        }

    override fun allowed(): Boolean = ContextCompat.checkSelfPermission(activity, Manifest.permission.READ_CONTACTS) == PackageManager.PERMISSION_GRANTED

    override fun requestAccess(onResult: (Boolean) -> Unit) {
        pendingRequest = onResult
        requestPermission.launch(Manifest.permission.READ_CONTACTS)
    }

    override fun search(
        query: String,
        limit: Int,
    ): List<ContactSuggestion> {
        val uri =
            Email.CONTENT_FILTER_URI
                .buildUpon()
                .appendPath(query)
                .appendQueryParameter(ContactsContract.LIMIT_PARAM_KEY, limit.toString())
                .appendQueryParameter(ContactsContract.REMOVE_DUPLICATE_ENTRIES, "1")
                .build()
        return query(uri, limit)
    }

    private fun query(
        uri: Uri,
        limit: Int,
    ): List<ContactSuggestion> =
        activity.contentResolver
            .query(uri, arrayOf(Email.DISPLAY_NAME_PRIMARY, Email.ADDRESS), null, null, null)
            ?.use { cursor ->
                buildList {
                    while (size < limit && cursor.moveToNext()) {
                        val addr = cursor.getString(1)?.trim().orEmpty()
                        if ('@' !in addr) continue
                        // A contact saved without a name is named by its address.
                        val name = cursor.getString(0)?.trim().orEmpty()
                        add(ContactSuggestion(name = name.takeUnless { it.equals(addr, ignoreCase = true) }.orEmpty(), addr = addr))
                    }
                }
            }.orEmpty()
}
