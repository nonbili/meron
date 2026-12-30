package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Contacts
import androidx.compose.material.icons.filled.FormatQuote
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
import androidx.compose.ui.unit.dp

@Composable
internal fun SettingsComposerPage(
    sendShortcutMode: SendShortcutMode,
    onToggleSendShortcut: () -> Unit,
    quoteReplies: Boolean,
    onToggleQuoteReplies: () -> Unit,
    suggestContactsFrom: String,
    onSuggestContactsFromChange: (String) -> Unit,
    // Null where the host has no contacts to offer.
    suggestDeviceContacts: Boolean?,
    deviceContactsRefused: Boolean,
    onSuggestDeviceContactsChange: (Boolean) -> Unit,
    appSignatureHtml: String,
    onSaveAppSignature: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val listState = rememberLazyListState()
    SettingsList(modifier.appScrollbar(listState), state = listState) {
        section(tr("settings.sections.general"))
        item {
            SettingsRow(
                icon = Icons.AutoMirrored.Filled.Send,
                title = tr("settings.composer.sendMessageWith"),
                onClick = onToggleSendShortcut,
                trailing = { Text(sendShortcutMode.label(), color = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
        item {
            SettingsToggleRow(
                icon = Icons.Filled.FormatQuote,
                title = tr("settings.composer.quoteReplies"),
                hint = tr("settings.composer.quoteRepliesHint"),
                checked = quoteReplies,
                onToggle = onToggleQuoteReplies,
            )
        }
        item {
            val choices =
                listOf(
                    "everyone" to tr("settings.composer.suggestFromEveryone"),
                    "written" to tr("settings.composer.suggestFromWritten"),
                    "none" to tr("settings.composer.suggestFromNone"),
                )
            var menu by remember { mutableStateOf(false) }
            Box {
                SettingsRow(
                    icon = Icons.Filled.Contacts,
                    title = tr("settings.composer.suggestFrom"),
                    hint = tr("settings.composer.suggestFromHint"),
                    onClick = { menu = true },
                    trailing = {
                        Text(
                            (choices.firstOrNull { it.first == suggestContactsFrom } ?: choices[0]).second,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    },
                )
                Box(Modifier.matchParentSize(), contentAlignment = Alignment.TopEnd) {
                    Box(Modifier.fillMaxHeight().width(0.dp)) {
                        MeronDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            choices.forEach { (value, label) ->
                                DropdownMenuItem(
                                    text = { Text(label) },
                                    onClick = {
                                        menu = false
                                        onSuggestContactsFromChange(value)
                                    },
                                )
                            }
                        }
                    }
                }
            }
        }
        if (suggestDeviceContacts != null) {
            item {
                SettingsToggleRow(
                    icon = Icons.Filled.Contacts,
                    title = tr("settings.composer.deviceContacts"),
                    hint =
                        tr(
                            if (deviceContactsRefused && !suggestDeviceContacts) {
                                "settings.composer.deviceContactsDenied"
                            } else {
                                "settings.composer.deviceContactsHint"
                            },
                        ),
                    checked = suggestDeviceContacts,
                    onToggle = { onSuggestDeviceContactsChange(!suggestDeviceContacts) },
                )
            }
        }

        section(tr("settings.sections.signature"))
        item {
            SettingsSignatureRow(
                html = appSignatureHtml,
                onSave = onSaveAppSignature,
            )
        }
    }
}
