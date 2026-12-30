package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.FolderSummary
import jp.nonbili.meron.shared.RssFeedSettings
import jp.nonbili.meron.shared.ServerCertificate
import jp.nonbili.meron.shared.certificateCommonName
import jp.nonbili.meron.shared.formatCertificateFingerprint
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

@Composable
internal fun AddFeedDialog(
    url: String,
    onUrlChange: (String) -> Unit,
    error: String,
    submitting: Boolean,
    onAdd: (RssFeedSettings?) -> Unit,
    onDismiss: () -> Unit,
    accountRetention: Long = 0,
) {
    var settings by remember { mutableStateOf<RssFeedSettings?>(null) }
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("feeds.actions.addFeed")) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                OutlinedTextField(
                    value = url,
                    onValueChange = onUrlChange,
                    label = { Text(tr("feeds.url")) },
                    supportingText = error.takeIf { it.isNotBlank() }?.let { message -> { Text(message) } },
                    isError = error.isNotBlank(),
                    singleLine = true,
                    enabled = !submitting,
                    colors =
                        OutlinedTextFieldDefaults.colors(
                            unfocusedBorderColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.55f),
                        ),
                    modifier = Modifier.fillMaxWidth(),
                )
                FeedSettingsFields(
                    settings ?: RssFeedSettings(),
                    !submitting,
                    collapsible = true,
                    accountRetention = accountRetention,
                ) { settings = it }
            }
        },
        confirmButton = {
            TextButton(
                onClick = { onAdd(settings) },
                enabled = url.isNotBlank() && !submitting,
            ) {
                if (submitting) {
                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                } else {
                    Text(tr("common.add"))
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !submitting) {
                Text(tr("buttons.cancel"))
            }
        },
    )
}

/**
 * A feed's title filters, offline copies and retention. Adding a feed tucks
 * them behind a "Feed settings" disclosure, since most feeds never need them;
 * editing one shows them open.
 */
@Composable
internal fun FeedSettingsFields(
    settings: RssFeedSettings,
    enabled: Boolean,
    collapsible: Boolean = false,
    /** The account's limit, which the feed follows unless it sets its own. */
    accountRetention: Long = 0,
    onChange: (RssFeedSettings) -> Unit,
) {
    var open by remember { mutableStateOf(!collapsible) }
    if (collapsible) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier =
                Modifier
                    .clickable(role = Role.Button) { open = !open }
                    .padding(vertical = 8.dp),
        ) {
            Icon(
                if (open) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(20.dp),
            )
            Spacer(Modifier.width(4.dp))
            Text(
                tr("feeds.settings.title"),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    if (!open) return

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(
            value = settings.titleAllowlist,
            onValueChange = { onChange(settings.copy(titleAllowlist = it)) },
            label = { Text(tr("feeds.settings.allowlist")) },
            singleLine = true,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth(),
        )
        OutlinedTextField(
            value = settings.titleBlocklist,
            onValueChange = { onChange(settings.copy(titleBlocklist = it)) },
            label = { Text(tr("feeds.settings.blocklist")) },
            singleLine = true,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth(),
        )
        // The hint covers both fields, so it sits under them, not in one's supporting text.
        Text(
            tr("feeds.settings.filterHint"),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )

        Text(
            tr("feeds.settings.articles"),
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.primary,
            modifier = Modifier.padding(start = 4.dp, top = 12.dp),
        )
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier =
                Modifier
                    .fillMaxWidth()
                    .toggleable(
                        value = settings.fetchFullArticle,
                        enabled = enabled,
                        role = Role.Switch,
                        onValueChange = { onChange(settings.copy(fetchFullArticle = it)) },
                    ).padding(start = 4.dp, top = 4.dp, bottom = 4.dp),
        ) {
            Text(tr("feeds.settings.offline"), modifier = Modifier.weight(1f))
            Spacer(Modifier.width(12.dp))
            Switch(
                checked = settings.fetchFullArticle,
                onCheckedChange = null,
                enabled = enabled,
                colors = settingsSwitchColors(),
            )
        }
        FeedRetentionChoice(settings, enabled, accountRetention, onChange)
    }
}

/** ASCII digits as an article limit: 0 when blank, null past what the core
 *  takes (a u32). */
internal fun parseRetentionDigits(digits: String): Long? = if (digits.isEmpty()) 0L else digits.toLongOrNull()?.takeIf { it <= UInt.MAX_VALUE.toLong() }

/** Keep newest: the account's limit, all, or the feed's own number. */
@Composable
private fun FeedRetentionChoice(
    settings: RssFeedSettings,
    enabled: Boolean,
    accountRetention: Long,
    onChange: (RssFeedSettings) -> Unit,
) {
    val limit = settings.retentionLimit
    // The number as typed: blank or 0 is no limit of its own, so it never
    // replaces the last one (0 would mean "keep all"), and leaving the field
    // puts that back.
    var customText by remember { mutableStateOf(limit?.takeIf { it > 0 }?.toString().orEmpty()) }
    Text(tr("feeds.settings.retention"), modifier = Modifier.padding(start = 4.dp, top = 4.dp))
    val choices =
        listOf(
            tr(
                "feeds.settings.retentionDefault",
                mapOf("value" to (accountRetention.takeIf { it > 0 }?.toString() ?: tr("feeds.settings.all"))),
            ) to (limit == null),
            tr("feeds.settings.all") to (limit == 0L),
            tr("feeds.settings.retentionCustom") to (limit != null && limit > 0),
        )
    choices.forEachIndexed { index, (label, selected) ->
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier =
                Modifier
                    .fillMaxWidth()
                    .selectable(selected = selected, enabled = enabled, role = Role.RadioButton) {
                        val next =
                            when (index) {
                                0 -> null
                                1 -> 0L
                                else -> limit?.takeIf { it > 0 } ?: accountRetention.takeIf { it > 0 } ?: 100L
                            }
                        if (next != null && next > 0) customText = next.toString()
                        onChange(settings.copy(retentionLimit = next))
                    },
        ) {
            RadioButton(selected = selected, onClick = null, enabled = enabled)
            Spacer(Modifier.width(8.dp))
            Text(label)
        }
    }
    if (limit != null && limit > 0) {
        OutlinedTextField(
            value = customText,
            onValueChange = { value ->
                val digits = value.filter { it in '0'..'9' }
                val next = parseRetentionDigits(digits)
                if (next != null) {
                    customText = digits
                    if (next > 0) onChange(settings.copy(retentionLimit = next))
                }
            },
            label = { Text(tr("feeds.settings.retentionCustom")) },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            singleLine = true,
            enabled = enabled,
            modifier =
                Modifier.fillMaxWidth().onFocusChanged { focus ->
                    if (!focus.isFocused) customText = limit.toString()
                },
        )
    }
    Text(
        tr("feeds.settings.retentionHint"),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 4.dp),
    )
}

@Composable
internal fun EditFeedSettingsDialog(
    threadId: String,
    load: suspend () -> RssFeedSettings,
    save: suspend (RssFeedSettings) -> Unit,
    onDismiss: () -> Unit,
    accountRetention: Long = 0,
) {
    val scope = rememberCoroutineScope()
    var settings by remember(threadId) { mutableStateOf<RssFeedSettings?>(null) }
    var original by remember(threadId) { mutableStateOf<RssFeedSettings?>(null) }
    var error by remember(threadId) { mutableStateOf<String?>(null) }
    var saving by remember(threadId) { mutableStateOf(false) }
    LaunchedEffect(threadId) {
        try {
            settings = load().also { original = it }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            error = failure.message ?: failure.toString()
        }
    }
    MeronAlertDialog(
        onDismissRequest = { if (!saving) onDismiss() },
        title = { Text(tr("feeds.settings.title")) },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                settings?.let {
                    FeedSettingsFields(it, !saving, accountRetention = accountRetention) { next -> settings = next }
                }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                if (settings == null && error == null) Text(tr("feeds.settings.loading"))
            }
        },
        confirmButton = {
            TextButton(
                enabled = settings != null && settings != original && !saving,
                onClick = {
                    val next = settings ?: return@TextButton
                    saving = true
                    error = null
                    scope.launch {
                        try {
                            save(next)
                            onDismiss()
                        } catch (cancelled: CancellationException) {
                            throw cancelled
                        } catch (failure: Exception) {
                            error = failure.message ?: failure.toString()
                        } finally {
                            saving = false
                        }
                    }
                },
            ) { Text(tr("buttons.save")) }
        },
        dismissButton = { TextButton(onClick = onDismiss, enabled = !saving) { Text(tr("buttons.cancel")) } },
    )
}

/** Names a feed in the list. An empty name restores the feed's own title. */
@Composable
internal fun RenameFeedDialog(
    name: String,
    onNameChange: (String) -> Unit,
    onSave: () -> Unit,
    onDismiss: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("mobile.actions.renameFeed")) },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = onNameChange,
                label = { Text(tr("feeds.name")) },
                supportingText = { Text(tr("feeds.nameHint")) },
                singleLine = true,
                colors =
                    OutlinedTextFieldDefaults.colors(
                        unfocusedBorderColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.55f),
                    ),
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = { TextButton(onClick = onSave) { Text(tr("buttons.save")) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

/**
 * A feed's "Move to": each RSS account in [targets] (the feed's own first) with
 * its Feed and folders; picking one moves the feed there at once. The folder
 * the feed is in stays listed, but cannot be picked.
 */
@Composable
internal fun FeedMoveDialog(
    targets: List<FeedMoveTarget>,
    currentAccountId: String,
    currentFolderId: String,
    onMove: (accountId: String, folderId: String) -> Unit,
    onDismiss: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("threads.actions.moveTo")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                targets.forEach { target ->
                    // A lone account needs no heading: its folders are all there is.
                    if (targets.size > 1) {
                        Text(
                            target.accountLabel,
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(top = 8.dp, bottom = 4.dp),
                        )
                    }
                    target.folders.forEach { folder ->
                        val current =
                            target.accountId == currentAccountId &&
                                folder.name.equals(currentFolderId, ignoreCase = true)
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable(enabled = !current) { onMove(target.accountId, folder.name) }
                                .padding(vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                folderIcon(folder),
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(12.dp))
                            Text(
                                if (folder.role == INBOX_FOLDER) target.inboxName else folder.displayName,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                color =
                                    if (current) {
                                        MaterialTheme.colorScheme.onSurfaceVariant
                                    } else {
                                        MaterialTheme.colorScheme.onSurface
                                    },
                            )
                        }
                    }
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

/** A feed's "Move to": where it can go, where it is, and what moving does. */
internal data class FeedMove(
    val targets: List<FeedMoveTarget>,
    val currentAccountId: String,
    val currentFolderId: String,
    /** Whether its dialog is open. */
    val open: Boolean,
    val setOpen: (Boolean) -> Unit,
    val onMove: (accountId: String, folderId: String) -> Unit,
)

/** [move]'s dialog, while it is open. */
@Composable
internal fun FeedMoveDialog(move: FeedMove?) {
    if (move == null || !move.open) return
    FeedMoveDialog(
        targets = move.targets,
        currentAccountId = move.currentAccountId,
        currentFolderId = move.currentFolderId,
        onMove = { accountId, folderId ->
            move.setOpen(false)
            move.onMove(accountId, folderId)
        },
        onDismiss = { move.setOpen(false) },
    )
}

/** One RSS account a feed can move to, with its folders (its Inbox first). */
internal data class FeedMoveTarget(
    val accountId: String,
    val accountLabel: String,
    val inboxName: String,
    val folders: List<FolderSummary>,
)

/** Files a feed under a folder of its account, picked from the account's
 *  [folders]; a blank [folder] leaves the feed in no folder. */
@Composable
internal fun FeedFolderDialog(
    folder: String,
    folders: List<String>,
    onFolderChange: (String) -> Unit,
    onSave: () -> Unit,
    onDismiss: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("feeds.folder")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                (listOf("" to tr("feeds.folderPlaceholder")) + folders.map { it to it }).forEach { (value, label) ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .selectable(selected = folder == value, role = Role.RadioButton, onClick = { onFolderChange(value) })
                            .padding(vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = folder == value, onClick = null)
                        Spacer(Modifier.width(12.dp))
                        Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onSave) { Text(tr("buttons.save")) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

/**
 * Confirms emptying a Trash or Junk folder. The delete is permanent — there is no
 * Trash left to restore from — so the action always goes through this dialog.
 */
@Composable
internal fun EmptyFolderDialog(
    folderName: String,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("threads.emptyFolder.confirmTitle", mapOf("folder" to folderName))) },
        text = { Text(tr("threads.emptyFolder.confirmMessage", mapOf("folder" to folderName))) },
        confirmButton = {
            TextButton(onClick = onConfirm) {
                Text(
                    tr("threads.emptyFolder.confirmButton"),
                    color = MaterialTheme.colorScheme.error,
                )
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(tr("buttons.cancel"))
            }
        },
    )
}

/**
 * Confirms deleting a folder on the server. The folder's mail goes with it and the
 * server keeps no copy, so the action always goes through this dialog.
 */
@Composable
internal fun DeleteFolderDialog(
    folderName: String,
    nested: Int,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    /** A feed folder, which takes no feeds with it. */
    feeds: Boolean = false,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("folders.delete.confirmTitle", mapOf("folder" to folderName))) },
        text = {
            Text(
                if (feeds) {
                    tr("folders.delete.feedsConfirmMessage", mapOf("folder" to folderName))
                } else if (nested > 0) {
                    tr("folders.delete.confirmMessageNested", mapOf("folder" to folderName, "count" to nested))
                } else {
                    tr("folders.delete.confirmMessage", mapOf("folder" to folderName))
                },
            )
        },
        confirmButton = {
            TextButton(onClick = onConfirm) {
                Text(
                    tr("folders.delete.confirmButton"),
                    color = MaterialTheme.colorScheme.error,
                )
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(tr("buttons.cancel"))
            }
        },
    )
}

/**
 * Asks the user to accept a server certificate that could not be validated
 * against the public roots — a local Proton Mail Bridge serves a self-signed
 * one. They compare the fingerprint against the one the server is supposed to
 * have; accepting pins that exact certificate for this account and nothing else.
 */
@Composable
internal fun CertificateTrustDialog(
    server: String,
    certificate: ServerCertificate,
    busy: Boolean,
    onTrust: () -> Unit,
    onDismiss: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(tr("accounts.certificate.title")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(tr("accounts.certificate.body", mapOf("server" to server)))
                CertificateRow(tr("accounts.certificate.issuedTo"), certificateCommonName(certificate.subject))
                CertificateRow(tr("accounts.certificate.issuedBy"), certificateCommonName(certificate.issuer))
                CertificateRow(tr("accounts.certificate.expires"), certificate.notAfter)
                CertificateRow(
                    tr("accounts.certificate.fingerprint"),
                    formatCertificateFingerprint(certificate.fingerprint),
                    monospace = true,
                )
            }
        },
        confirmButton = {
            TextButton(onClick = onTrust, enabled = !busy) {
                if (busy) {
                    CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                } else {
                    Text(tr("accounts.certificate.trust"))
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, enabled = !busy) {
                Text(tr("buttons.cancel"))
            }
        },
    )
}

@Composable
private fun CertificateRow(
    label: String,
    value: String,
    monospace: Boolean = false,
) {
    if (value.isBlank()) return
    Column {
        Text(
            label,
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(
            value,
            style =
                if (monospace) {
                    MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace)
                } else {
                    MaterialTheme.typography.bodyMedium
                },
        )
    }
}

/**
 * Offered on the launch after a crash. Nothing has been sent at this point —
 * "send" opens the platform share sheet with the redacted diagnostic log, so
 * the user sees the contents and picks the recipient.
 */
@Composable
internal fun CrashReportDialog(
    summary: String,
    onSend: () -> Unit,
    onDismiss: () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("crash.title")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(tr("crash.body"))
                if (summary.isNotBlank()) {
                    Text(
                        summary,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onSend) {
                Text(tr("crash.send"))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(tr("crash.notNow"))
            }
        },
    )
}

/**
 * Asks for a folder's name: a new folder's (with [hint] on nesting it), or the
 * new name of one being renamed.
 */
@Composable
internal fun FolderNameDialog(
    title: String,
    confirmLabel: String,
    name: String,
    onNameChange: (String) -> Unit,
    onConfirm: () -> Unit,
    onDismiss: () -> Unit,
    hint: String? = null,
    error: String = "",
    busy: Boolean = false,
) {
    val canConfirm = name.isNotBlank() && !busy
    MeronAlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title) },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = onNameChange,
                enabled = !busy,
                label = { Text(tr("folders.namePlaceholder")) },
                isError = error.isNotBlank(),
                supportingText = error.ifBlank { hint }?.let { { Text(it) } },
                singleLine = true,
                keyboardOptions = nativeTextKeyboardOptions.copy(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { if (canConfirm) onConfirm() }),
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            TextButton(onClick = onConfirm, enabled = canConfirm) {
                Text(confirmLabel)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(tr("buttons.cancel"))
            }
        },
    )
}
