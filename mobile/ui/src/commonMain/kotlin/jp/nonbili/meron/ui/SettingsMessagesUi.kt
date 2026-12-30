package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.FitScreen
import androidx.compose.material.icons.filled.FormatSize
import androidx.compose.material.icons.filled.HideImage
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Sell
import androidx.compose.material.icons.filled.SwipeLeft
import androidx.compose.material.icons.filled.SwipeRight
import androidx.compose.material.icons.filled.SwipeVertical
import androidx.compose.material.icons.filled.Timer
import androidx.compose.material.icons.filled.Translate
import androidx.compose.material.icons.filled.UnfoldMore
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp

// How received mail is shown and handled.
@Composable
internal fun SettingsMessagesPage(
    markAsReadAfter: Int,
    onMarkAsReadAfterChange: (Int) -> Unit,
    mailTranslationEngine: MailTranslationEngine?,
    onMailTranslationEngineChange: (MailTranslationEngine) -> Unit,
    conversationLayout: ConversationLayout,
    onToggleConversationLayout: () -> Unit,
    messageFontScale: Int,
    onOpenMessageTextSize: () -> Unit,
    darkMailBodies: Boolean,
    onToggleDarkMailBodies: () -> Unit,
    longMessages: LongMessages,
    onLongMessagesChange: (LongMessages) -> Unit,
    pullToClose: Boolean,
    onTogglePullToClose: () -> Unit,
    autoFitMessages: Boolean,
    onToggleAutoFitMessages: () -> Unit,
    scrollLongHtmlMessages: Boolean,
    onToggleScrollLongHtmlMessages: () -> Unit,
    conversationFooter: ConversationFooter,
    onConversationFooterChange: (ConversationFooter) -> Unit,
    swipeStartToEndAction: SwipeAction,
    onSwipeStartToEndActionChange: (SwipeAction) -> Unit,
    swipeEndToStartAction: SwipeAction,
    onSwipeEndToStartActionChange: (SwipeAction) -> Unit,
    swipeMessageToReply: Boolean,
    onToggleSwipeMessageToReply: () -> Unit,
    conversationToolbarCount: Int,
    onOpenConversationToolbar: () -> Unit,
    remoteImageSenderCount: Int,
    onOpenRemoteSenders: () -> Unit,
    detectOneTimeCodes: Boolean,
    onToggleDetectOneTimeCodes: () -> Unit,
    onOpenTags: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val listState = rememberLazyListState()
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("settings.pages.appearance"))
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.Chat,
                title = tr("settings.appearance.conversationLayout"),
                hint = tr("settings.appearance.conversationLayoutHint"),
                onClick = onToggleConversationLayout,
                trailing = { Text(conversationLayout.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
        item {
            var menu by remember { mutableStateOf(false) }
            Box {
                SettingsRow(
                    icon = Icons.Filled.Timer,
                    title = tr("settings.messages.markAsReadAfter"),
                    onClick = { menu = true },
                    trailing = { Text(markAsReadDelayLabel(markAsReadAfter), color = MaterialTheme.colorScheme.onSurfaceVariant) },
                )
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    markAsReadChoices.forEach { seconds ->
                        DropdownMenuItem(
                            text = { Text(markAsReadDelayLabel(seconds)) },
                            onClick = {
                                menu = false
                                onMarkAsReadAfterChange(seconds)
                            },
                        )
                    }
                }
            }
        }
        if (mailTranslationEngine != null) {
            item { MailTranslationEngineRow(mailTranslationEngine, onMailTranslationEngineChange) }
        }
        if (conversationLayout == ConversationLayout.Chat) {
            item {
                var menu by remember { mutableStateOf(false) }
                Box {
                    SettingsRow(
                        icon = Icons.Filled.UnfoldMore,
                        title = tr("settings.appearance.chatLongMessages"),
                        hint = tr("settings.appearance.chatLongMessagesHint"),
                        onClick = { menu = true },
                        trailing = { Text(longMessages.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
                    )
                    MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        LongMessages.entries.forEach { choice ->
                            DropdownMenuItem(
                                text = { Text(choice.label()) },
                                onClick = {
                                    menu = false
                                    onLongMessagesChange(choice)
                                },
                            )
                        }
                    }
                }
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.FormatSize,
                title = tr("settings.appearance.messageTextSize"),
                hint = tr("settings.appearance.messageTextSizeHint"),
                onClick = onOpenMessageTextSize,
                trailing = {
                    Text(
                        trf("settings.appearance.textSizeValue", messageFontScale),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.DarkMode,
                title = tr("settings.appearance.darkMessageBodies"),
                hint = tr("settings.appearance.darkMessageBodiesHint"),
                checked = darkMailBodies,
                onToggle = onToggleDarkMailBodies,
            )
        }
        if (MailWebViewFitsWideContent) {
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.FitScreen,
                    title = tr("settings.appearance.autoFitMessages"),
                    hint = tr("settings.appearance.autoFitMessagesHint"),
                    checked = autoFitMessages,
                    onToggle = onToggleAutoFitMessages,
                )
            }
        }
        if (MailWebViewScrollsItself) {
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.UnfoldMore,
                    title = tr("settings.appearance.scrollLongHtmlMessages"),
                    hint = tr("settings.appearance.scrollLongHtmlMessagesHint"),
                    checked = scrollLongHtmlMessages,
                    onToggle = onToggleScrollLongHtmlMessages,
                )
            }
        }
        item {
            SettingsRow(
                icon = Icons.Filled.PushPin,
                title = tr("settings.appearance.conversationToolbar"),
                hint = tr("settings.appearance.conversationToolbarHint"),
                onClick = onOpenConversationToolbar,
                trailing = { Text(conversationToolbarCount.toString(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
        item {
            ConversationFooterRow(conversationFooter, onConversationFooterChange)
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.SwipeVertical,
                title = tr("settings.appearance.pullToClose"),
                hint = tr("settings.appearance.pullToCloseHint"),
                checked = pullToClose,
                onToggle = onTogglePullToClose,
            )
        }

        section(tr("settings.sections.swipeActions"))
        // Stored by reading direction, shown by the way the finger moves:
        // right first, which is from the start only left to right.
        item {
            SwipeActionRow(
                icon = Icons.Filled.SwipeRight,
                title = tr("settings.swipe.right"),
                action = if (rtl) swipeEndToStartAction else swipeStartToEndAction,
                onChange = if (rtl) onSwipeEndToStartActionChange else onSwipeStartToEndActionChange,
            )
        }
        item {
            SwipeActionRow(
                icon = Icons.Filled.SwipeLeft,
                title = tr("settings.swipe.left"),
                action = if (rtl) swipeStartToEndAction else swipeEndToStartAction,
                onChange = if (rtl) onSwipeStartToEndActionChange else onSwipeEndToStartActionChange,
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.AutoMirrored.Filled.Reply,
                title = tr("settings.swipe.messageToReply"),
                hint = tr("settings.swipe.messageToReplyHint"),
                checked = swipeMessageToReply,
                onToggle = onToggleSwipeMessageToReply,
            )
        }

        section(tr("tags.title"))
        item {
            SettingsRow(
                icon = Icons.Filled.Sell,
                title = tr("tags.title"),
                hint = tr("tags.manage.hint"),
                onClick = onOpenTags,
            )
        }

        section(tr("settings.sections.privacy"))
        item {
            SettingsRow(
                icon = Icons.Filled.HideImage,
                title = tr("settings.privacy.remoteSenders"),
                hint = tr("settings.privacy.remoteSendersHint"),
                onClick = onOpenRemoteSenders,
                trailing = {
                    Text(
                        if (remoteImageSenderCount == 0) {
                            tr("settings.privacy.remoteSendersNone")
                        } else {
                            tr("settings.privacy.remoteSendersCount", mapOf("count" to remoteImageSenderCount))
                        },
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.Key,
                title = tr("settings.privacy.detectCodes"),
                hint = tr("settings.privacy.detectCodesHint"),
                checked = detectOneTimeCodes,
                onToggle = onToggleDetectOneTimeCodes,
            )
        }
    }
}

@Composable
private fun markAsReadDelayLabel(seconds: Int): String =
    when (seconds) {
        0 -> tr("settings.messages.markAsReadImmediately")
        -1 -> tr("settings.messages.markAsReadNever")
        else -> tr("settings.messages.markAsReadSeconds", mapOf("count" to seconds))
    }

@Composable
private fun MailTranslationEngineRow(
    selected: MailTranslationEngine,
    onSelect: (MailTranslationEngine) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.Filled.Translate,
            title = tr("settings.messages.translation"),
            onClick = { menu = true },
            trailing = { Text(selected.label, color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            MailTranslationEngine.entries.forEach { engine ->
                DropdownMenuItem(
                    text = { Text(engine.label) },
                    onClick = {
                        menu = false
                        onSelect(engine)
                    },
                )
            }
        }
    }
}

/** What swiping a mail list row one way does, picked from a menu. */
@Composable
private fun SwipeActionRow(
    icon: ImageVector,
    title: String,
    action: SwipeAction,
    onChange: (SwipeAction) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = icon,
            title = title,
            onClick = { menu = true },
            trailing = { Text(action.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    SwipeAction.entries.forEach { option ->
                        DropdownMenuItem(
                            text = { Text(option.label()) },
                            onClick = {
                                menu = false
                                if (option != action) onChange(option)
                            },
                        )
                    }
                }
            }
        }
    }
}

/** What sits at the bottom of a conversation, picked from a menu. */
@Composable
private fun ConversationFooterRow(
    footer: ConversationFooter,
    onChange: (ConversationFooter) -> Unit,
) {
    var menu by remember { mutableStateOf(false) }
    Box {
        SettingsRow(
            icon = Icons.AutoMirrored.Filled.Reply,
            title = tr("settings.appearance.conversationFooter"),
            hint = tr("settings.appearance.conversationFooterHint"),
            onClick = { menu = true },
            trailing = { Text(footer.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
        )
        // A zero-width anchor, as tall as the row, at its end edge: the menu opens
        // below the row (or above it, near the screen bottom) flush with its end.
        Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
            Box(Modifier.fillMaxHeight().width(0.dp)) {
                MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    ConversationFooter.entries.forEach { option ->
                        DropdownMenuItem(
                            text = { Text(option.label()) },
                            onClick = {
                                menu = false
                                if (option != footer) onChange(option)
                            },
                        )
                    }
                }
            }
        }
    }
}
