package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AccountCircle
import androidx.compose.material.icons.filled.BugReport
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.FormatSize
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.MarkEmailUnread
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.ViewHeadline
import androidx.compose.material.icons.filled.ViewKanban
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.ProxySpec
import jp.nonbili.meron.shared.QuietRange
import jp.nonbili.meron.shared.StorageUsage

// Appearance, Side navigation, Kanban, Network, Sync & notifications and Data
// in one scrollable page; how mail is read and written have pages of their own.
@Composable
internal fun SettingsGeneralPage(
    themeChoice: ThemeChoice,
    systemDark: Boolean,
    onOpenTheme: () -> Unit,
    appLanguageTag: String,
    onOpenLanguage: () -> Unit,
    appFontScale: Int,
    onOpenAppTextSize: () -> Unit,
    showSenderImages: Boolean,
    onToggleSenderImages: () -> Unit,
    showThreadAvatars: Boolean,
    onToggleThreadAvatars: () -> Unit,
    threadPreviewLine: Boolean,
    onToggleThreadPreviewLine: () -> Unit,
    showUnreadBadges: Boolean,
    onToggleUnreadBadges: () -> Unit,
    startScreenLabel: String,
    onOpenStartScreen: () -> Unit,
    showUnifiedInboxNav: Boolean,
    onToggleUnifiedInboxNav: () -> Unit,
    kanbanColumnWidth: Int,
    onCycleKanbanColumnWidth: () -> Unit,
    appProxy: ProxySpec,
    onSaveAppProxy: (ProxySpec) -> Unit,
    notificationsNeedPermission: Boolean,
    onEnableNotifications: () -> Unit,
    supportsBackgroundPush: Boolean,
    liveMailPushEnabled: Boolean,
    onToggleLiveMailPush: () -> Unit,
    notificationActions: Set<String>,
    onToggleNotificationAction: (String) -> Unit,
    quietHours: List<QuietRange>?,
    onSaveQuietHours: (List<QuietRange>) -> Unit,
    backgroundSyncEnabled: Boolean,
    onToggleBackgroundSync: () -> Unit,
    onRefreshBackground: () -> Unit,
    onOpenSyncLog: () -> Unit,
    pollIntervalMinutes: Int,
    onCyclePollInterval: () -> Unit,
    storageUsage: StorageUsage?,
    storageBusy: Boolean,
    storageClearConfirming: Boolean,
    onRefreshStorage: () -> Unit,
    onClearStorageCache: () -> Unit,
    onExportBackup: () -> Unit,
    onRestoreBackup: () -> Unit,
    backupBusy: Boolean,
    focusProxy: Boolean = false,
    modifier: Modifier = Modifier,
) {
    // The Network label: Appearance (label + 6 rows), Side navigation (label +
    // 2 rows) and Kanban (label + 1 row) come before it on every platform.
    val proxyIndex = 12
    val listState = rememberLazyListState(initialFirstVisibleItemIndex = if (focusProxy) proxyIndex else 0)
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("settings.pages.appearance"))
        item {
            // The preview is what is painted now; while following the system
            // the label names both picks.
            val displayedAppearanceMode = themeChoice.resolve(systemDark)
            val themeLabel =
                if (themeChoice.followSystem) "${themeChoice.light.label} / ${themeChoice.dark.label}" else displayedAppearanceMode.label
            SettingsRow(
                icon = Icons.Filled.Visibility,
                title = tr("common.theme"),
                onClick = onOpenTheme,
                trailing = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(
                            themeLabel,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.widthIn(max = 180.dp),
                        )
                        Box(
                            Modifier
                                .width(44.dp)
                                .clip(RoundedCornerShape(6.dp))
                                .border(1.dp, MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(6.dp)),
                        ) {
                            ThemePreviewMock(themePreviewColors(displayedAppearanceMode), height = 26.dp)
                        }
                    }
                },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Settings,
                title = tr("settings.language.label"),
                onClick = onOpenLanguage,
                trailing = {
                    Text(
                        if (appLanguageTag.isBlank()) {
                            tr("settings.language.system")
                        } else {
                            appLanguageDisplayName(appLanguageTag)
                        },
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Home,
                title = tr("settings.startScreen.label"),
                onClick = onOpenStartScreen,
                trailing = {
                    Text(
                        startScreenLabel,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.widthIn(max = 180.dp),
                    )
                },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.FormatSize,
                title = tr("settings.appearance.textSize"),
                hint = tr("settings.appearance.textSizeHint"),
                onClick = onOpenAppTextSize,
                trailing = {
                    Text(
                        trf("settings.appearance.textSizeValue", appFontScale),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Visibility,
                title = tr("settings.appearance.showSenderImages"),
                hint = tr("settings.appearance.showSenderImagesHint"),
                checked = showSenderImages,
                onToggle = onToggleSenderImages,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.AccountCircle,
                title = tr("settings.appearance.showThreadAvatars"),
                hint = tr("settings.appearance.showThreadAvatarsHint"),
                checked = showThreadAvatars,
                onToggle = onToggleThreadAvatars,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.ViewHeadline,
                title = tr("settings.appearance.threadPreviewLine"),
                hint = tr("settings.appearance.threadPreviewLineHint"),
                checked = threadPreviewLine,
                onToggle = onToggleThreadPreviewLine,
            )
        }

        section(tr("settings.sections.sideNav"))
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Inbox,
                title = tr("settings.sideNav.showUnifiedInbox"),
                checked = showUnifiedInboxNav,
                onToggle = onToggleUnifiedInboxNav,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Inbox,
                title = tr("settings.appearance.showUnreadAccountBadge"),
                hint = tr("settings.appearance.showUnreadAccountBadgeHint"),
                checked = showUnreadBadges,
                onToggle = onToggleUnreadBadges,
            )
        }

        section(tr("settings.sections.kanban"))
        item {
            SettingsRow(
                icon = Icons.Filled.ViewKanban,
                title = tr("settings.kanban.columnWidth"),
                onClick = onCycleKanbanColumnWidth,
                trailing = { Text(trf("settings.kanban.columnWidthValue", kanbanColumnWidth), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }

        section(tr("settings.sections.network"))
        item {
            SettingsProxyRow(
                spec = appProxy,
                accountScoped = false,
                onSave = onSaveAppProxy,
            )
        }

        section(tr("settings.syncNotifications"))
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Refresh,
                title = tr("settings.backgroundSync"),
                hint = tr("settings.backgroundSyncHint"),
                checked = backgroundSyncEnabled,
                onToggle = onToggleBackgroundSync,
            )
        }
        if (supportsBackgroundPush) {
            // Android: a real background channel keeps mail fresh while suspended.
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.MarkEmailUnread,
                    title = tr("settings.liveMailPush"),
                    hint = tr("settings.liveMailPushHint"),
                    checked = liveMailPushEnabled,
                    onToggle = onToggleLiveMailPush,
                )
            }
            item {
                SettingsRow(
                    icon = Icons.Filled.Refresh,
                    title = tr("settings.refreshBackground"),
                    onClick = onRefreshBackground,
                )
            }
            // Android only: iOS notifications carry no buttons.
            item {
                NotificationActionsRow(
                    selected = notificationActions,
                    onToggle = onToggleNotificationAction,
                )
            }
        } else {
            // iOS: no persistent background socket. Offer a foreground poll
            // interval instead; background checks fall back to best-effort.
            item {
                SettingsRow(
                    icon = Icons.Filled.Refresh,
                    title = tr("settings.pollInterval"),
                    hint = tr("settings.pollIntervalHint"),
                    onClick = onCyclePollInterval,
                    trailing = {
                        Text(
                            if (pollIntervalMinutes <= 0) {
                                tr("settings.pollIntervalOff")
                            } else {
                                tr("settings.pollIntervalValue", mapOf("minutes" to pollIntervalMinutes))
                            },
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                )
            }
        }
        // Null until the stored ranges are read.
        quietHours?.let { quietHoursItems(it, onSaveQuietHours) }
        if (notificationsNeedPermission) {
            item {
                SettingsRow(
                    icon = Icons.Filled.MarkEmailUnread,
                    title = tr("mobile.accounts.enableNotifications"),
                    onClick = onEnableNotifications,
                )
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.BugReport,
                title = tr("settings.viewSyncLog"),
                hint = tr("settings.syncDiagnosticLogHint"),
                onClick = onOpenSyncLog,
            )
        }

        section(tr("settings.sections.data"))
        item {
            SettingsRow(
                icon = Icons.Filled.Save,
                title = tr("settings.backup.exportTitle"),
                hint = tr("settings.backup.fileHint"),
                onClick = { if (!backupBusy) onExportBackup() },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Restore,
                title = tr("settings.backup.restoreTitle"),
                subtitle = tr("settings.backup.exportSubtitle"),
                onClick = { if (!backupBusy) onRestoreBackup() },
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Info,
                title = tr("settings.storage.usageTitle"),
                subtitle =
                    storageUsage?.let {
                        trf(
                            "settings.storage.usageSummary",
                            formatBytes(it.cacheBytes),
                            formatBytes(it.dbBytes),
                        )
                    } ?: if (storageBusy) tr("common.loading") else tr("settings.storage.tapToRefresh"),
                onClick = onRefreshStorage,
            )
        }
        item {
            SettingsRow(
                icon = Icons.Filled.Delete,
                title = if (storageClearConfirming) tr("mobile.accounts.confirmClearCache") else tr("settings.storage.clearTitle"),
                subtitle = if (storageBusy) tr("settings.storage.working") else tr("settings.storage.clearCachedAttachmentsOnly"),
                onClick = onClearStorageCache,
                trailing = storageUsage?.cacheBytes?.takeIf { it > 0 }?.let { { Text(formatBytes(it)) } },
            )
        }
    }
}

private fun notificationActionLabelKey(action: String): String =
    when (action) {
        NOTIFICATION_ACTION_ARCHIVE -> "notification.actionArchive"
        NOTIFICATION_ACTION_MOVE -> "buttons.move"
        NOTIFICATION_ACTION_DELETE -> "notification.actionDelete"
        else -> "notification.actionMarkRead"
    }

/** Picks which buttons a new-mail notification carries. The menu stays open
 *  across taps, since choosing a set usually takes more than one. With as many
 *  chosen as fit, one has to go before another can be added. */
@Composable
private fun NotificationActionsRow(
    selected: Set<String>,
    onToggle: (String) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    val chosen = notificationActionIds.filter { it in selected }.map { tr(notificationActionLabelKey(it)) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Notifications,
            title = tr("settings.notificationActions"),
            subtitle = chosen.joinToString(", ").ifEmpty { tr("settings.notificationActionsNone") },
            hint = tr("settings.notificationActionsHint"),
            onClick = { menu = true },
        )
        // A zero-width anchor, as tall as the row, at its end edge: the menu opens
        // below the row (or above it, near the screen bottom) flush with its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    notificationActionIds.forEach { action ->
                        val enabled = action in selected || chosen.size < MAX_NOTIFICATION_ACTIONS
                        DropdownMenuItem(
                            text = { Text(tr(notificationActionLabelKey(action))) },
                            leadingIcon = { Checkbox(checked = action in selected, onCheckedChange = null, enabled = enabled) },
                            enabled = enabled,
                            onClick = { onToggle(action) },
                        )
                    }
                }
            }
        }
    }
}
