package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Cloud
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.ServerInfo
import kotlinx.coroutines.launch

// The app keeps profiles: the local one, whose mailboxes this device syncs
// itself, and any number of servers, each a Meron server the user signed in
// to, which keeps their mailboxes and syncs them. One is open at a time;
// switching opens the app again on the other.

/** A profile, as the profile list shows it. */
data class AppProfile(
    val id: String,
    /** The server's address, or empty for the local profile. */
    val server: String,
    /** Who the user signed in to the server as. */
    val signedInAs: String,
) {
    val isServer: Boolean get() = server.isNotEmpty()
}

/** The host's profiles: listing, switching, and signing in to a server. */
interface ProfileHost {
    val profiles: List<AppProfile>
    val activeProfileId: String

    /** Opens the app again on [id]. */
    fun switchTo(id: String)

    /** What the server at [url] is, or throws why it can't be used. */
    suspend fun serverInfo(url: String): ServerInfo

    /** Signs this device in to the server at [url] and returns its profile. */
    suspend fun addServer(
        url: String,
        name: String,
        password: String,
    ): AppProfile

    /** Signs the device out of the server [id] and forgets it; opens the
     *  local profile if [id] was open. */
    fun removeServer(id: String)
}

/** The host's profiles, where it has any: none in previews and on platforms
 *  that keep the local profile only. */
val LocalProfileHost = staticCompositionLocalOf<ProfileHost?> { null }

const val LOCAL_PROFILE_ID = "local"

/** The Profiles section's state: kept above the list, whose rows are built
 *  again only when what they show is read there. */
@Stable
internal class ProfileSettings(
    val host: ProfileHost,
) {
    /** Read again after a removal, which leaves the app open when the
     *  profile wasn't: the host's list is no state of Compose's. */
    var profiles by mutableStateOf(host.profiles)
    var adding by mutableStateOf(false)
    var removing by mutableStateOf<AppProfile?>(null)
}

@Composable
internal fun rememberProfileSettings(): ProfileSettings? {
    val host = LocalProfileHost.current ?: return null
    return remember(host) { ProfileSettings(host) }
}

/** The section's dialogs, outside the list: a row scrolled away is not
 *  composed. */
@Composable
internal fun ProfileDialogs(settings: ProfileSettings) {
    if (settings.adding) AddServerDialog(settings.host, onDismiss = { settings.adding = false })
    settings.removing?.let { profile ->
        MeronAlertDialog(
            onDismissRequest = { settings.removing = null },
            title = { Text(tr("profiles.signOut")) },
            text = { Text(tr("profiles.signOutConfirm", mapOf("server" to profile.server.substringAfter("://")))) },
            confirmButton = {
                TextButton(onClick = {
                    settings.removing = null
                    settings.host.removeServer(profile.id)
                    settings.profiles = settings.host.profiles
                }) { Text(tr("profiles.signOut")) }
            },
            dismissButton = { TextButton(onClick = { settings.removing = null }) { Text(tr("buttons.cancel")) } },
        )
    }
}

/** The Profiles section's rows, under its title: [profiles] as read above
 *  the list. */
internal fun SettingsListScope.profilesSection(
    settings: ProfileSettings,
    profiles: List<AppProfile>,
) {
    val host = settings.host
    items(profiles, key = { "profile:" + it.id }) { profile ->
        val active = profile.id == host.activeProfileId
        SettingsRow(
            icon = if (profile.isServer) Icons.Filled.Cloud else Icons.Filled.PhoneAndroid,
            title = if (profile.isServer) profile.server.substringAfter("://") else tr("profiles.local"),
            subtitle =
                if (profile.isServer) {
                    tr("profiles.signedInAs", mapOf("name" to profile.signedInAs))
                } else {
                    tr("profiles.localHint")
                },
            onClick = { if (!active) host.switchTo(profile.id) },
            trailing = {
                when {
                    active -> {
                        Icon(Icons.Filled.Check, contentDescription = tr("profiles.open"))
                    }

                    profile.isServer -> {
                        IconButton(onClick = { settings.removing = profile }) {
                            Icon(Icons.Filled.Delete, contentDescription = tr("profiles.signOut"))
                        }
                    }
                }
            },
        )
    }
    item {
        SettingsRow(
            icon = Icons.Filled.Add,
            title = tr("profiles.addServer"),
            onClick = { settings.adding = true },
        )
    }
}

/** Signs in to a server: its address first, then, as the server says, an
 *  email address or a user name, and the password. */
@Composable
private fun AddServerDialog(
    host: ProfileHost,
    onDismiss: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var url by remember { mutableStateOf("") }
    var info by remember { mutableStateOf<ServerInfo?>(null) }
    var name by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    val serverInfo = info
    val failed = tr("profiles.failed")

    fun submit() {
        if (busy) return
        busy = true
        error = ""
        scope.launch {
            runCatching {
                if (serverInfo == null) {
                    info = host.serverInfo(url)
                } else {
                    val profile = host.addServer(url, name.trim(), password)
                    host.switchTo(profile.id)
                }
            }.onFailure { error = it.message ?: failed }
            busy = false
        }
    }
    MeronAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(tr("profiles.addServer")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = url,
                    onValueChange = {
                        url = it
                        info = null
                        error = ""
                    },
                    label = { Text(tr("profiles.serverAddress")) },
                    placeholder = { Text("https://mail.example.org") },
                    singleLine = true,
                    enabled = !busy,
                    keyboardOptions = nativeTextKeyboardOptions.copy(keyboardType = KeyboardType.Uri),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (serverInfo != null) {
                    OutlinedTextField(
                        value = name,
                        onValueChange = {
                            name = it
                            error = ""
                        },
                        label = { Text(if (serverInfo.signsInWithUserName) tr("profiles.userName") else tr("profiles.email")) },
                        singleLine = true,
                        enabled = !busy,
                        keyboardOptions =
                            nativeTextKeyboardOptions.copy(
                                keyboardType = if (serverInfo.signsInWithUserName) KeyboardType.Text else KeyboardType.Email,
                            ),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = password,
                        onValueChange = {
                            password = it
                            error = ""
                        },
                        label = { Text(tr("profiles.password")) },
                        singleLine = true,
                        enabled = !busy,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = nativeTextKeyboardOptions.copy(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (error.isNotEmpty()) {
                    Text(error, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = ::submit,
                enabled = !busy && url.isNotBlank() && (serverInfo == null || (name.isNotBlank() && password.isNotEmpty())),
            ) { Text(if (serverInfo == null) tr("profiles.continue") else tr("profiles.signIn")) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(tr("buttons.cancel")) } },
    )
}
