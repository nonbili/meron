package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Cloud
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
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
    /** What the user named the server; empty for its own name. */
    val name: String = "",
    /** What the server's administrator named it, or empty. */
    val serverName: String = "",
) {
    val isServer: Boolean get() = server.isNotEmpty()

    /** A server's label: the user's name for it, the administrator's, or its
     *  address. */
    val serverLabel: String get() = name.ifBlank { serverName }.ifBlank { server.substringAfter("://") }
}

/** Where the Advanced page's link leads: what a Meron server is, and adding
 *  one here. */
const val MERON_SERVER_DOCS_URL = "https://meron.im/docs/meron-server"

/** The host's profiles: listing, switching, and signing in to a server. */
interface ProfileHost {
    /** State Compose reads: changes as servers are added, renamed and
     *  removed. */
    val profiles: List<AppProfile>
    val activeProfileId: String

    /** Opens the app again on [id]. */
    fun switchTo(id: String)

    /** What the server at [url] is, or throws why it can't be used. */
    suspend fun serverInfo(url: String): ServerInfo

    /** Signs this device in to the server at [url] as [user] and returns
     *  its profile, named [name] (empty for the server's own name). */
    suspend fun addServer(
        url: String,
        user: String,
        password: String,
        name: String,
    ): AppProfile

    /** Names the server [id] [name]; empty, it goes by the server's name. */
    fun renameServer(
        id: String,
        name: String,
    )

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
    var adding by mutableStateOf(false)
    var renaming by mutableStateOf<AppProfile?>(null)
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
            text = { Text(tr("profiles.signOutConfirm", mapOf("server" to profile.serverLabel))) },
            confirmButton = {
                TextButton(onClick = {
                    settings.removing = null
                    settings.host.removeServer(profile.id)
                }) { Text(tr("profiles.signOut")) }
            },
            dismissButton = { TextButton(onClick = { settings.removing = null }) { Text(tr("buttons.cancel")) } },
        )
    }
    settings.renaming?.let { profile ->
        var name by remember(profile.id) { mutableStateOf(profile.name) }
        MeronAlertDialog(
            onDismissRequest = { settings.renaming = null },
            title = { Text(tr("profiles.rename")) },
            text = {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it.take(MAX_PROFILE_NAME) },
                    label = { Text(tr("profiles.name")) },
                    placeholder = { Text(profile.serverName.ifBlank { profile.server.substringAfter("://") }) },
                    singleLine = true,
                    keyboardOptions = nativeTextKeyboardOptions,
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    settings.renaming = null
                    settings.host.renameServer(profile.id, name.trim())
                }) { Text(tr("buttons.save")) }
            },
            dismissButton = { TextButton(onClick = { settings.renaming = null }) { Text(tr("buttons.cancel")) } },
        )
    }
}

private const val MAX_PROFILE_NAME = 60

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
            title = if (profile.isServer) profile.serverLabel else tr("profiles.local"),
            subtitle =
                if (profile.isServer) {
                    // The address too where a name stands in for it.
                    listOfNotNull(
                        profile.server.substringAfter("://").takeIf { it != profile.serverLabel },
                        tr("profiles.signedInAs", mapOf("name" to profile.signedInAs)),
                    ).joinToString(" · ")
                } else {
                    tr("profiles.localHint")
                },
            onClick = { if (!active) host.switchTo(profile.id) },
            trailing = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (profile.isServer) {
                        IconButton(onClick = { settings.renaming = profile }) {
                            Icon(Icons.Filled.Edit, contentDescription = tr("profiles.rename"))
                        }
                    }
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
    var user by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var name by remember { mutableStateOf("") }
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
                    val profile = host.addServer(url, user.trim(), password, name.trim())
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
                        value = user,
                        onValueChange = {
                            user = it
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
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it.take(MAX_PROFILE_NAME) },
                        label = { Text(tr("profiles.name")) },
                        // What it goes by when left empty.
                        placeholder = { Text(serverInfo.name.ifBlank { url.trim().substringAfter("://").trimEnd('/') }) },
                        singleLine = true,
                        enabled = !busy,
                        keyboardOptions = nativeTextKeyboardOptions,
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
                enabled = !busy && url.isNotBlank() && (serverInfo == null || (user.isNotBlank() && password.isNotEmpty())),
            ) { Text(if (serverInfo == null) tr("profiles.continue") else tr("profiles.signIn")) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !busy) { Text(tr("buttons.cancel")) } },
    )
}

/** Settings' Advanced page: the profiles, under a word on what a Meron server
 *  is and a link to more. */
@Composable
internal fun SettingsAdvancedPage(modifier: Modifier) {
    val settings = rememberProfileSettings() ?: return
    // Read here, above the list, which a change rebuilds from here.
    val profiles = settings.host.profiles
    val uriHandler = LocalUriHandler.current
    val listState = rememberLazyListState()
    ProfileDialogs(settings)
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("profiles.title"))
        plain {
            Text(
                tr("profiles.intro"),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
            )
        }
        profilesSection(settings, profiles)
        plain { Spacer(Modifier.height(16.dp)) }
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.OpenInNew,
                title = tr("profiles.learnMore"),
                onClick = { uriHandler.openUri(MERON_SERVER_DOCS_URL) },
            )
        }
    }
}

/** The drawer's title: "Meron", or, once the device knows a server, the open
 *  profile, a tap from switching to another. */
@Composable
internal fun DrawerProfileTitle(chat: ChatColors) {
    val host = LocalProfileHost.current
    val profiles = host?.profiles.orEmpty()
    val open = profiles.firstOrNull { it.id == host?.activeProfileId }
    if (host == null || open == null || profiles.size < 2) {
        Text(
            "Meron",
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            color = chat.onSidebar,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 8.dp),
        )
        return
    }
    var menu by remember { mutableStateOf(false) }
    val switchLabel = tr("profiles.switch")
    Box(Modifier.padding(horizontal = 12.dp)) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier =
                Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(16.dp))
                    .clickable(onClickLabel = switchLabel) { menu = true }
                    .padding(horizontal = 12.dp, vertical = 8.dp),
        ) {
            if (open.isServer) {
                Icon(Icons.Filled.Cloud, contentDescription = null, tint = chat.onSidebar)
                Spacer(Modifier.width(12.dp))
            }
            Column(Modifier.weight(1f)) {
                Text(
                    if (open.isServer) open.serverLabel else "Meron",
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                    color = chat.onSidebar,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    if (open.isServer) tr("profiles.signedInAs", mapOf("name" to open.signedInAs)) else tr("profiles.local"),
                    style = MaterialTheme.typography.bodySmall,
                    color = chat.onSidebarMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Icon(Icons.Filled.ArrowDropDown, contentDescription = switchLabel, tint = chat.onSidebarMuted)
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            profiles.forEach { profile ->
                DropdownMenuItem(
                    text = { Text(if (profile.isServer) profile.serverLabel else tr("profiles.local")) },
                    leadingIcon = {
                        Icon(if (profile.isServer) Icons.Filled.Cloud else Icons.Filled.PhoneAndroid, contentDescription = null)
                    },
                    trailingIcon = {
                        if (profile.id == open.id) Icon(Icons.Filled.Check, contentDescription = tr("profiles.open"))
                    },
                    onClick = {
                        menu = false
                        if (profile.id != open.id) host.switchTo(profile.id)
                    },
                )
            }
        }
    }
}
