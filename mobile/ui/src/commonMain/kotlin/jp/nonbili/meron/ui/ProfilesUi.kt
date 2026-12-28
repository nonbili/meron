package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDropDown
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Cloud
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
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
import jp.nonbili.meron.shared.normalizeServerUrl
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.merge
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
    /** The server signed this device out (or its token can't be read): it
     *  opens no more until signed in to again. */
    val signedOut: Boolean = false,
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
     *  its profile, named [name] (empty for the server's own name): the
     *  profile [into] when given, signed in to again, with its app state. */
    suspend fun addServer(
        url: String,
        user: String,
        password: String,
        name: String,
        into: String? = null,
    ): AppProfile

    /** Signs this device in to the server at [url] through the browser, where
     *  its users sign in there ([ServerInfo.signsInWithBrowser]), and returns
     *  its profile as [addServer] does: [into] only if the same user signed
     *  in. Waits for the browser; cancelled, the sign-in ends. */
    suspend fun addServerInBrowser(
        url: String,
        name: String,
        into: String? = null,
    ): AppProfile

    /** Names the server [id] [name]; empty, it goes by the server's name. */
    fun renameServer(
        id: String,
        name: String,
    )

    /** Signs the device out of the server [id] and forgets it; opens the
     *  local profile if [id] was open. */
    fun removeServer(id: String)

    /** Changes as what [pushStatus] reads does outside the app's sight:
     *  state Compose reads. */
    val pushRevision: Int get() = 0

    /** How new mail the signed-in servers push reaches this device; null
     *  where nothing is pushed to it. */
    fun pushStatus(): ServerPushStatus? = null

    /** Does what [pushStatus] asks of the user, then calls [onChanged]:
     *  where the user goes elsewhere for it, the app's return tells. */
    fun fixPush(onChanged: () -> Unit) {}
}

/** Where pushes from the servers stand on this device. */
sealed interface ServerPushStatus {
    /** Pushed through the push app named [app]. */
    data class On(
        val app: String,
    ) : ServerPushStatus

    /** Through [app], but not every server has taken this device's
     *  endpoint yet: still on its way, or refused. */
    data class Connecting(
        val app: String,
    ) : ServerPushStatus

    /** No push app (UnifiedPush distributor) installed. */
    data object NoPushApp : ServerPushStatus

    /** Several installed, none chosen. */
    data object ChoosePushApp : ServerPushStatus

    /** The app's notifications are off: nothing would be shown. */
    data object NotificationsOff : ServerPushStatus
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
    var editing by mutableStateOf<AppProfile?>(null)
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
    settings.editing?.let { profile ->
        EditServerDialog(
            settings.host,
            profile,
            onSignOut = {
                settings.editing = null
                settings.removing = profile
            },
            onDismiss = { settings.editing = null },
        )
    }
}

private const val MAX_PROFILE_NAME = 60

/** The Profiles section's rows, under its title: [profiles] as read above
 *  the list. */
internal fun SettingsListScope.profilesSection(
    settings: ProfileSettings,
    profiles: List<AppProfile>,
    push: ServerPushStatus?,
    onPushChanged: () -> Unit,
) {
    val host = settings.host
    items(profiles, key = { "profile:" + it.id }) { profile ->
        val active = profile.id == host.activeProfileId
        SettingsRow(
            icon = if (profile.isServer) Icons.Filled.Cloud else Icons.Filled.PhoneAndroid,
            title = if (profile.isServer) profile.serverLabel else tr("profiles.local"),
            subtitle =
                if (profile.signedOut) {
                    tr("profiles.signedOutRow")
                } else if (profile.isServer) {
                    // The address too where a name stands in for it.
                    listOfNotNull(
                        profile.server.substringAfter("://").takeIf { it != profile.serverLabel },
                        tr("profiles.signedInAs", mapOf("name" to profile.signedInAs)),
                    ).joinToString(" · ")
                } else {
                    tr("profiles.localHint")
                },
            onClick = {
                when {
                    profile.signedOut -> settings.editing = profile
                    !active -> host.switchTo(profile.id)
                }
            },
            trailing = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (profile.isServer) {
                        IconButton(onClick = { settings.editing = profile }) {
                            Icon(Icons.Filled.Edit, contentDescription = tr("profiles.edit"))
                        }
                    }
                    if (active) Icon(Icons.Filled.Check, contentDescription = tr("profiles.open"))
                }
            },
        )
    }
    if (push != null) {
        item(key = "profiles:push") {
            SettingsRow(
                icon = Icons.Filled.Notifications,
                title = tr("profiles.push"),
                subtitle =
                    when (push) {
                        is ServerPushStatus.On -> tr("profiles.pushOn", mapOf("app" to push.app))
                        is ServerPushStatus.Connecting -> tr("profiles.pushConnecting", mapOf("app" to push.app))
                        ServerPushStatus.NoPushApp -> tr("profiles.pushNoApp")
                        ServerPushStatus.ChoosePushApp -> tr("profiles.pushChoose")
                        ServerPushStatus.NotificationsOff -> tr("profiles.pushNotificationsOff")
                    },
                onClick = { host.fixPush(onPushChanged) },
            )
        }
    }
    item {
        SettingsRow(
            icon = Icons.Filled.Add,
            title = tr("profiles.addServer"),
            onClick = { settings.adding = true },
        )
    }
}

/** A server profile's settings: its name, and signing in to it again, as
 *  the same user or another, at the same address or a new one, keeping its
 *  app state. A password left empty only renames; signing out is here too. */
@Composable
private fun EditServerDialog(
    host: ProfileHost,
    profile: AppProfile,
    onSignOut: () -> Unit,
    onDismiss: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf(profile.name) }
    var url by remember { mutableStateOf(profile.server) }
    var user by remember { mutableStateOf(profile.signedInAs) }
    var password by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    // How the server signs in, for the user field's label: an address in
    // the name where it can't be asked.
    var info by remember { mutableStateOf<ServerInfo?>(null) }
    LaunchedEffect(profile.id) { info = runCatching { host.serverInfo(profile.server) }.getOrNull() }
    val withUserName = info?.signsInWithUserName ?: !profile.signedInAs.contains('@')
    val inBrowser = info?.signsInWithBrowser == true
    var waiting by remember { mutableStateOf<Job?>(null) }
    val active = profile.id == host.activeProfileId
    val signInChanged =
        runCatching { normalizeServerUrl(url) }.getOrDefault(url) != profile.server || user.trim() != profile.signedInAs
    val needsPassword = profile.signedOut || signInChanged
    val signsIn = password.isNotEmpty() || (inBrowser && needsPassword)
    val failed = tr("profiles.failed")

    fun save() {
        if (busy) return
        if (!signsIn) {
            host.renameServer(profile.id, name.trim())
            onDismiss()
            return
        }
        busy = true
        error = ""
        val job =
            scope.launch {
                try {
                    val added =
                        if (inBrowser) {
                            host.addServerInBrowser(url, name.trim(), into = profile.id)
                        } else {
                            host.addServer(url, user.trim(), password, name.trim(), into = profile.id)
                        }
                    onDismiss()
                    // Open what was open on its new token, and what the user
                    // came to sign in to again.
                    if (active || profile.signedOut) host.switchTo(added.id)
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    error = failure.message ?: failed
                } finally {
                    busy = false
                    waiting = null
                }
            }
        if (inBrowser && job.isActive) waiting = job
    }

    fun dismiss() {
        waiting?.cancel()
        if (!busy || waiting != null) onDismiss()
    }
    MeronAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(tr("profiles.edit")) },
        text = {
            // Scrolls when the keyboard, or a large font, leaves too little room.
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it.take(MAX_PROFILE_NAME) },
                    label = { Text(tr("profiles.name")) },
                    placeholder = { Text(profile.serverName.ifBlank { profile.server.substringAfter("://") }) },
                    singleLine = true,
                    enabled = !busy,
                    keyboardOptions = nativeTextKeyboardOptions,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = url,
                    onValueChange = {
                        url = it
                        error = ""
                    },
                    label = { Text(tr("profiles.serverAddress")) },
                    singleLine = true,
                    enabled = !busy,
                    keyboardOptions = nativeTextKeyboardOptions.copy(keyboardType = KeyboardType.Uri),
                    modifier = Modifier.fillMaxWidth(),
                )
                if (inBrowser) {
                    BrowserSignInNote(waiting = waiting != null)
                } else {
                    OutlinedTextField(
                        value = user,
                        onValueChange = {
                            user = it
                            error = ""
                        },
                        label = { Text(if (withUserName) tr("profiles.userName") else tr("profiles.email")) },
                        singleLine = true,
                        enabled = !busy,
                        keyboardOptions =
                            nativeTextKeyboardOptions.copy(keyboardType = if (withUserName) KeyboardType.Text else KeyboardType.Email),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = password,
                        onValueChange = {
                            password = it
                            error = ""
                        },
                        label = { Text(tr("profiles.password")) },
                        supportingText = { Text(if (needsPassword) tr("profiles.passwordAgain") else tr("profiles.passwordKeep")) },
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
                // Apart from the form, and from the dialog's own buttons.
                HorizontalDivider(Modifier.padding(top = 8.dp))
                TextButton(
                    onClick = onSignOut,
                    enabled = !busy,
                    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
                    contentPadding = PaddingValues(horizontal = 0.dp, vertical = 8.dp),
                ) {
                    Icon(Icons.AutoMirrored.Filled.Logout, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(tr("profiles.signOut"))
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = ::save,
                enabled = !busy && url.isNotBlank() && (inBrowser || (user.isNotBlank() && (password.isNotEmpty() || !needsPassword))),
            ) { Text(if (signsIn) tr("profiles.signIn") else tr("buttons.save")) }
        },
        dismissButton = { TextButton(onClick = ::dismiss, enabled = !busy || waiting != null) { Text(tr("buttons.cancel")) } },
    )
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
    val inBrowser = serverInfo?.signsInWithBrowser == true
    var waiting by remember { mutableStateOf<Job?>(null) }
    val failed = tr("profiles.failed")

    fun submit() {
        if (busy) return
        busy = true
        error = ""
        val job =
            scope.launch {
                try {
                    if (serverInfo == null) {
                        info = host.serverInfo(url)
                    } else {
                        val profile =
                            if (inBrowser) {
                                host.addServerInBrowser(url, name.trim())
                            } else {
                                host.addServer(url, user.trim(), password, name.trim())
                            }
                        host.switchTo(profile.id)
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    error = failure.message ?: failed
                } finally {
                    busy = false
                    waiting = null
                }
            }
        if (inBrowser && job.isActive) waiting = job
    }
    MeronAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(tr("profiles.addServer")) },
        text = {
            // Scrolls when the keyboard, or a large font, leaves too little room.
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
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
                    if (inBrowser) {
                        BrowserSignInNote(waiting = waiting != null)
                    } else {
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
                    }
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
                enabled = !busy && url.isNotBlank() && (serverInfo == null || inBrowser || (user.isNotBlank() && password.isNotEmpty())),
            ) { Text(if (serverInfo == null) tr("profiles.continue") else tr("profiles.signIn")) }
        },
        dismissButton = {
            TextButton(
                onClick = {
                    waiting?.cancel()
                    onDismiss()
                },
                enabled = !busy || waiting != null,
            ) { Text(tr("buttons.cancel")) }
        },
    )
}

/** Under a server's address, where its users sign in through the browser:
 *  that they do, or, [waiting] for them, to finish there. */
@Composable
private fun BrowserSignInNote(waiting: Boolean) {
    Text(
        if (waiting) tr("profiles.browserWaiting") else tr("profiles.browserSignIn"),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** Settings' Advanced page: the profiles, under a word on what a Meron server
 *  is and a link to more. */
@Composable
internal fun SettingsAdvancedPage(
    modifier: Modifier,
    onOpenSync: () -> Unit,
) {
    val settings = rememberProfileSettings()
    val listState = rememberLazyListState()
    if (settings == null) {
        // No Meron servers in this build: syncing devices alone.
        SettingsList(modifier.appScrollbar(listState), state = listState) { syncRow(onOpenSync) }
        return
    }
    // Read here, above the list, which a change rebuilds from here.
    val profiles = settings.host.profiles
    // Read again as the app returns, from a push app's install, say, or
    // the system's notification settings.
    var pushChecks by remember { mutableIntStateOf(0) }
    LaunchedEffect(settings) {
        merge(AppForegroundSignal.events, NotificationPermissionSignal.events).collect { pushChecks++ }
    }
    val pushRevision = settings.host.pushRevision
    val push = remember(profiles, pushChecks, pushRevision) { settings.host.pushStatus() }
    val uriHandler = LocalUriHandler.current
    ProfileDialogs(settings)
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        syncRow(onOpenSync)
        section(tr("profiles.title"))
        plain {
            Text(
                tr("profiles.intro"),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
            )
        }
        profilesSection(settings, profiles, push, onPushChanged = { pushChecks++ })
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

/** Syncing devices: few use it, so it is here rather than on Settings' first
 *  page, as on the desktop's. Laid out as the profiles below it: what it is,
 *  in full (beside a page whose "syncs" is the mail's; WebDAV alone here,
 *  no synced folder), then the way in. */
@Composable
private fun SettingsListScope.syncRow(onOpenSync: () -> Unit) {
    section(tr("sync.title"))
    plain {
        Text(
            tr("sync.descriptionWebdav"),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
        )
    }
    item {
        SettingsRow(
            icon = Icons.Filled.Refresh,
            title = tr("sync.enable"),
            onClick = onOpenSync,
        )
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
                    text = {
                        Column {
                            Text(if (profile.isServer) profile.serverLabel else tr("profiles.local"))
                            // Signed in to again from Settings › Advanced.
                            if (profile.signedOut) Text(tr("profiles.signedOutLabel"), style = MaterialTheme.typography.bodySmall)
                        }
                    },
                    enabled = !profile.signedOut,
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
