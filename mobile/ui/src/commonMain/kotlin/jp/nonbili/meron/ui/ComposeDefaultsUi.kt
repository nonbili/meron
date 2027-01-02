package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.PersonAdd
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.accountSendIdentities
import jp.nonbili.meron.shared.defaultSenderFrom
import jp.nonbili.meron.shared.isCompleteRecipient
import jp.nonbili.meron.shared.joinRecipientEntries
import jp.nonbili.meron.shared.protocol.ComposeDefaults

/** The From, Reply-To, Cc and Bcc an account's new mail starts with. */
@Composable
internal fun ComposeDefaultsRows(
    account: AccountSummary,
    onSave: (ComposeDefaults) -> Unit,
) {
    val defaults = account.composeDefaults ?: ComposeDefaults()
    val copiesHint = tr("settings.account.defaultCopiesHint")
    Column {
        DefaultFromRow(account, onPick = { onSave(defaults.copy(from = it)) })
        DefaultAddressesRow(
            icon = Icons.AutoMirrored.Filled.Reply,
            title = tr("chat.replyTo"),
            hint = tr("settings.account.defaultReplyToHint"),
            value = defaults.replyTo,
            onSave = { onSave(defaults.copy(replyTo = it)) },
        )
        DefaultAddressesRow(
            icon = Icons.Filled.PersonAdd,
            title = tr("composer.fields.cc"),
            hint = copiesHint,
            value = defaults.cc,
            onSave = { onSave(defaults.copy(cc = it)) },
        )
        DefaultAddressesRow(
            icon = Icons.Filled.VisibilityOff,
            title = tr("composer.fields.bcc"),
            hint = copiesHint,
            value = defaults.bcc,
            onSave = { onSave(defaults.copy(bcc = it)) },
        )
    }
}

/** Which of the account's addresses new mail is sent from. Nothing to pick
 *  without an alias. */
@Composable
private fun DefaultFromRow(
    account: AccountSummary,
    onPick: (String) -> Unit,
) {
    val addresses = accountSendIdentities(account).map { it.email }.distinctBy { it.trim().lowercase() }
    if (addresses.size < 2) return
    val selected = defaultSenderFrom(account).ifEmpty { account.email }
    var picking by remember { mutableStateOf(false) }
    val title = tr("composer.fields.from")
    val hint = tr("settings.account.defaultFromHint")
    SettingsRow(
        icon = Icons.AutoMirrored.Filled.Send,
        title = title,
        subtitle = selected,
        hint = hint,
        onClick = { picking = true },
    )
    if (picking) {
        MeronAlertDialog(
            onDismissRequest = { picking = false },
            title = { Text(title) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text(hint, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    addresses.forEach { address ->
                        val current = address.equals(selected, ignoreCase = true)
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier =
                                Modifier
                                    .fillMaxWidth()
                                    .selectable(selected = current, role = Role.RadioButton) {
                                        picking = false
                                        onPick(if (address.equals(account.email, ignoreCase = true)) "" else address)
                                    }.padding(vertical = 12.dp),
                        ) {
                            RadioButton(selected = current, onClick = null)
                            Text(address, modifier = Modifier.padding(start = 12.dp))
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton(onClick = { picking = false }) { Text(tr("buttons.cancel")) } },
        )
    }
}

@Composable
private fun DefaultAddressesRow(
    icon: ImageVector,
    title: String,
    hint: String,
    value: String,
    onSave: (String) -> Unit,
) {
    var editing by remember { mutableStateOf(false) }
    SettingsRow(
        icon = icon,
        title = title,
        subtitle = value.ifBlank { null },
        hint = hint,
        onClick = { editing = true },
    )
    if (editing) {
        var text by remember { mutableStateOf(value) }
        val incomplete = !areCompleteRecipients(text)
        MeronAlertDialog(
            onDismissRequest = { editing = false },
            title = { Text(title) },
            text = {
                Column {
                    Text(hint, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    OutlinedTextField(
                        value = text,
                        onValueChange = { text = it },
                        placeholder = { Text("name@example.com") },
                        isError = incomplete,
                        keyboardOptions = nativeTextKeyboardOptions,
                        modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                    )
                }
            },
            confirmButton = {
                TextButton(
                    enabled = !incomplete,
                    onClick = {
                        editing = false
                        onSave(finishedRecipients(text))
                    },
                ) { Text(tr("buttons.save")) }
            },
            dismissButton = { TextButton(onClick = { editing = false }) { Text(tr("buttons.cancel")) } },
        )
    }
}

/** Whether everything typed is an address new mail can be given. */
internal fun areCompleteRecipients(value: String): Boolean = recipientEntries(value).all(::isCompleteRecipient)

/** What was typed as a plain address list, without a separator left at its end. */
internal fun finishedRecipients(value: String): String = joinRecipientEntries(recipientEntries(value))
