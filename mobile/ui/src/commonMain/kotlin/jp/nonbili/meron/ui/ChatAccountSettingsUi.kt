package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.protocol.ChatAccount
import jp.nonbili.meron.shared.protocol.ChatSetAccountParams
import jp.nonbili.meron.shared.protocol.ChatWallpaper
import kotlinx.coroutines.launch

internal val ChatAccount?.wallpaperPreset: String
    get() = (this?.wallpaper as? ChatWallpaper.Preset)?.presetId.orEmpty()

internal val ChatAccount?.wallpaperUrl: String
    get() = (this?.wallpaper as? ChatWallpaper.Custom)?.url.orEmpty()

@Composable
internal fun ServiceBadgedAvatar(
    account: ChatAccount,
    size: Dp,
    badge: Dp = 16.dp,
) {
    Box {
        ChatAvatar(account.name, account.avatar, size)
        Box(Modifier.align(Alignment.BottomEnd)) { ServiceIcon(account.service, badge) }
    }
}

/** What is wrong with an account, or empty. */
@Composable
private fun problemOf(account: ChatAccount): String = if (account.signedOut) chatText("signedOut") else account.problem

/** Settings: the chat accounts, each with a page of its own, and adding one.
 *  Given what it lists, as the list isn't put together anew for what is only
 *  read in here. */
@Composable
internal fun SettingsListScope.ChatAccountsSection(
    accounts: List<ChatAccount>,
    canAdd: Boolean,
    onOpen: (String) -> Unit,
    onAdd: () -> Unit,
) {
    section(chatText("accounts"))
    if (accounts.isEmpty()) item { SettingsEmptyLabel(chatText("noAccounts")) }
    items(accounts, key = { "chat:${it.id}" }) { account ->
        val problem = problemOf(account)
        SettingsRow(
            icon = Icons.AutoMirrored.Filled.Chat,
            leading = { ServiceBadgedAvatar(account, 40.dp) },
            title = account.name,
            subtitle =
                listOfNotNull(
                    serviceName(account.service),
                    if (account.paused) tr("settings.account.paused") else null,
                    if (account.muted) tr("settings.account.muted") else null,
                    // Its page says why.
                    if (account.signedOut) chatText("signInAgain") else problem.ifEmpty { null },
                ).joinToString(" · "),
            onClick = { onOpen(account.id) },
            trailing =
                if (problem.isEmpty() && !account.canCompare) {
                    null
                } else {
                    {
                        Icon(
                            Icons.Filled.ErrorOutline,
                            contentDescription = null,
                            tint = if (problem.isEmpty()) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.error,
                        )
                    }
                },
        )
    }
    if (canAdd) {
        item {
            SettingsRow(
                icon = Icons.Filled.Add,
                title = chatText("addAccount"),
                onClick = onAdd,
            )
        }
    }
}

/** Settings: one chat account. */
@Composable
internal fun ChatAccountSettingsPage(
    chats: ChatsState,
    account: ChatAccount,
    showInNavigation: Boolean,
    onShowInNavigationChange: (Boolean) -> Unit,
    onSignIn: (service: String) -> Unit,
    onOpenWallpaper: () -> Unit,
    onDialog: (ChatDialog) -> Unit,
    modifier: Modifier = Modifier,
) {
    val set = { params: ChatSetAccountParams ->
        chats.scope.launch { chats.setAccount(params) }
        Unit
    }
    val canSignIn = account.service in chats.services
    val listState = rememberLazyListState()
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        item { ChatAccountHeader(account) }
        ChatAccountNotice(account, canSignIn = canSignIn, onSignIn = onSignIn, onDialog = onDialog)

        section(tr("settings.account.chatBackground"))
        item {
            SettingsRow(
                icon = Icons.Filled.Image,
                title = tr("settings.account.chatBackground"),
                subtitle =
                    if (account.wallpaperUrl.isNotEmpty()) {
                        tr("wallpaper.customBackground")
                    } else {
                        wallpaperPresetDisplayName(account.wallpaperPreset)
                    },
                onClick = onOpenWallpaper,
                trailing = { WallpaperRowPreview(account.wallpaperPreset, account.wallpaperUrl) },
            )
        }

        section(tr("settings.account.visibility"))
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Visibility,
                title = tr("settings.account.showInSideNav"),
                hint = tr("settings.account.showInSideNavHint"),
                checked = showInNavigation,
            ) { onShowInNavigationChange(!showInNavigation) }
        }

        section(tr("settings.account.notificationsSync"))
        item {
            SettingsToggleRow(
                icon = Icons.Filled.NotificationsOff,
                title = tr("settings.account.muteNotifications"),
                hint = tr("settings.account.muteNotificationsHint"),
                checked = account.muted,
            ) { set(ChatSetAccountParams(account.id, muted = !account.muted)) }
        }
        item {
            val pauseHint = tr("settings.account.pauseAccountHint")
            SettingsToggleRow(
                icon = Icons.Filled.Pause,
                title = tr("settings.account.pauseAccount"),
                hint = if (account.service == "signal") "$pauseHint ${chatText("pauseHintSignal")}" else pauseHint,
                checked = account.paused,
            ) { set(ChatSetAccountParams(account.id, paused = !account.paused)) }
        }

        section(tr("settings.dangerZone"))
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.Logout,
                title = chatText("signOut"),
                onClick = { onDialog(ChatDialog.SignOut(account)) },
                destructive = true,
            )
        }
    }
}

@Composable
private fun ChatAccountHeader(account: ChatAccount) {
    Row(
        Modifier.fillMaxWidth().padding(16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        ServiceBadgedAvatar(account, 56.dp)
        Column(Modifier.weight(1f)) {
            Text(
                account.name,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                listOfNotNull(
                    serviceName(account.service),
                    if (account.trust == "verified") chatText("verified") else null,
                ).joinToString(" · "),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** What is wrong with the account, and what there is to do about it. */
@Composable
private fun SettingsListScope.ChatAccountNotice(
    account: ChatAccount,
    canSignIn: Boolean,
    onSignIn: (service: String) -> Unit,
    onDialog: (ChatDialog) -> Unit,
) {
    val problem = problemOf(account)
    if (account.signedOut && canSignIn) {
        item {
            SettingsRow(
                icon = Icons.Filled.ErrorOutline,
                title = chatText("signInAgain"),
                subtitle = problem,
                onClick = { onSignIn(account.service) },
                leading = { Icon(Icons.Filled.ErrorOutline, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
            )
        }
    } else if (problem.isNotEmpty()) {
        item {
            ListItem(
                headlineContent = { ChatProblem(problem) },
                leadingContent = { Icon(Icons.Filled.ErrorOutline, contentDescription = null, tint = MaterialTheme.colorScheme.error) },
            )
        }
    }
    if (!account.signedOut && (account.canCompare || account.locked)) {
        item {
            SettingsRow(
                icon = Icons.Filled.Key,
                title = chatText(if (account.canCompare) "verify" else "unlock"),
                subtitle =
                    when (account.trust) {
                        "unverified" -> chatText("unverified")
                        "asked" -> chatText("verifyAsked", "name" to account.name)
                        else -> null
                    },
                onClick = { onDialog(ChatDialog.Verify(account.id)) },
            )
        }
    }
}
