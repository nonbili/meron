package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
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
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.AccountSummary
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

private enum class SyncDialog { Enable, Disable, Join, Invite, Password }

@Composable
internal fun DeviceSyncPage(
    state: MeronMobileState,
    modifier: Modifier,
) {
    val sync = state.deviceSync
    val scope = rememberCoroutineScope()
    val locale = LocalAppLocale.current
    val status = sync.status
    val configuration = sync.configuration
    val devices = sync.devices
    val accounts = state.coreAccounts
    var dialog by remember { mutableStateOf<SyncDialog?>(null) }
    var confirmCategory by remember { mutableStateOf<SyncCategory?>(null) }
    var removeDevice by remember { mutableStateOf<SyncDevice?>(null) }
    var forwardingMenu by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    var now by remember { mutableStateOf(currentTimeMillis()) }

    fun run(action: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = ""
        scope.launch {
            try {
                action()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Exception) {
                error = syncErrorText(failure.message.orEmpty(), locale)
            } finally {
                busy = false
            }
        }
    }

    LaunchedEffect(state.coreLoaded, status.enabled, status.lastSyncMs, status.waiting, status.removed) {
        if (state.coreLoaded) readOrKeep(Unit) { sync.refreshDetails() }
    }
    LaunchedEffect(status.lastSyncMs) {
        while (true) {
            now = currentTimeMillis()
            delay(30_000)
        }
    }

    fun saveChoices(
        choices: JsonObject,
        forwarding: String? = null,
        changeForwarding: Boolean = false,
    ) = run {
        sync.setChoices(
            buildJsonObject {
                put("choices", choices)
                if (changeForwarding) put("forwarding_device", forwarding?.let(::JsonPrimitive) ?: JsonNull)
            },
        )
    }

    when (dialog) {
        SyncDialog.Enable, SyncDialog.Join -> {
            SyncSetupDialog(
                joining = dialog == SyncDialog.Join,
                busy = busy,
                error = error,
                onDismiss = {
                    if (!busy) {
                        dialog = null
                        error = ""
                    }
                },
                onSubmit = { name, code, url, username, password, proxy ->
                    run {
                        sync.awaitingJoinSummary = code != null
                        try {
                            val next =
                                sync.call<DeviceSyncStatus>(
                                    if (code == null) "enable" else "join",
                                    buildJsonObject {
                                        put("device_name", name.trim())
                                        if (code != null) put("join_code", code.trim())
                                        if (code == null || password.isNotEmpty() || proxy != "global") {
                                            put(
                                                "webdav",
                                                buildJsonObject {
                                                    put("url", url.trim())
                                                    put("username", username.trim())
                                                    put("password", password)
                                                    put("proxy", proxy)
                                                },
                                            )
                                        }
                                    },
                                )
                            sync.acceptStatus(next)
                            dialog = null
                        } catch (failure: Exception) {
                            sync.awaitingJoinSummary = false
                            throw failure
                        }
                    }
                },
            )
        }

        SyncDialog.Disable -> {
            SyncConfirm(
                "sync.disable.title",
                tr("sync.disable.webdavMessage"),
                "sync.disable.confirm",
                busy = busy,
                error = error,
                onDismiss = {
                    dialog = null
                    error = ""
                },
                onConfirm = {
                    run {
                        sync.acceptStatus(sync.call("disable"))
                        dialog = null
                    }
                },
            )
        }

        SyncDialog.Password -> {
            SyncPasswordDialog(
                busy = busy,
                error = error,
                onDismiss = {
                    if (!busy) {
                        dialog = null
                        error = ""
                    }
                },
                onSave = { password ->
                    run {
                        sync.acceptStatus(sync.call("update_webdav_password", buildJsonObject { put("password", password) }))
                        dialog = null
                    }
                },
            )
        }

        SyncDialog.Invite -> {
            SyncInviteDialog(sync, onDismiss = { dialog = null })
        }

        null -> {
            Unit
        }
    }
    confirmCategory?.let { category ->
        val prefix = if (category == SyncCategory.Passwords) "sync.confirmPasswords" else "sync.confirmPgpOwn"
        SyncConfirm(
            "$prefix.title",
            tr("$prefix.message"),
            "$prefix.confirm",
            onDismiss = { confirmCategory = null },
            onConfirm = {
                configuration?.let { saveChoices(JsonObject(it.choices + (category.field to JsonPrimitive(true)))) }
                confirmCategory = null
            },
        )
    }
    removeDevice?.let { device ->
        SyncConfirm(
            "sync.removeDevice.title",
            tr("sync.removeDevice.message", mapOf("name" to device.label)),
            "sync.removeDevice.confirm",
            titleArgs = mapOf("name" to device.label),
            busy = busy,
            error = error,
            onDismiss = {
                removeDevice = null
                error = ""
            },
            onConfirm = {
                run {
                    sync.acceptStatus(sync.call("remove_device", buildJsonObject { put("device_id", device.id) }))
                    removeDevice = null
                    readOrKeep(Unit) { sync.refreshDetails() }
                }
            },
        )
    }

    val list = rememberLazyListState()
    SettingsList(modifier.appScrollbar(list), state = list) {
        item {
            ListItem(
                headlineContent = { Text(tr("sync.title")) },
                supportingContent = { Text(if (status.enabled) status.line(now, locale) else tr("sync.setup.hint")) },
                trailingContent = {
                    Switch(
                        checked = status.enabled,
                        enabled = state.coreLoaded && !busy && dialog == null,
                        onCheckedChange = {
                            error = ""
                            dialog = if (it) SyncDialog.Enable else SyncDialog.Disable
                        },
                        colors = settingsSwitchColors(),
                    )
                },
            )
        }
        if (error.isNotBlank() && dialog == null && removeDevice == null) {
            plain { SyncError(error, Modifier.padding(horizontal = 16.dp)) }
        }
        if (!status.enabled) {
            item {
                SettingsRow(Icons.Filled.Add, tr("sync.join.button"), onClick = {
                    if (state.coreLoaded && !busy) {
                        error = ""
                        dialog = SyncDialog.Join
                    }
                })
            }
        } else {
            status.deviceName?.let { name ->
                item { ListItem(headlineContent = { Text(name) }, supportingContent = { Text(tr("sync.deviceName")) }) }
            }
            item {
                ListItem(
                    headlineContent = { Text(status.url.orEmpty()) },
                    supportingContent = { Text(status.username.orEmpty()) },
                )
            }
            item {
                SyncProxyChoice(
                    status.proxy ?: "global",
                    enabled = !busy && !status.removed,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                ) { proxy ->
                    if (proxy != (status.proxy ?: "global")) {
                        run { sync.acceptStatus(sync.call("set_webdav_proxy", buildJsonObject { put("proxy", proxy) })) }
                    }
                }
            }
            item {
                SettingsRow(Icons.Filled.Refresh, tr("sync.syncNow"), onClick = {
                    if (!status.removed) run { sync.acceptStatus(sync.call("now")) }
                })
            }
            item {
                SettingsRow(Icons.Filled.Lock, tr("sync.webdav.updatePassword"), onClick = {
                    if (!busy && !status.removed) {
                        error = ""
                        dialog = SyncDialog.Password
                    }
                })
            }
            sync.joinSummary?.let { summary ->
                section(tr("sync.joinSummary.title"))
                item {
                    Column(Modifier.padding(16.dp)) {
                        if (summary.accounts.isNotEmpty()) {
                            Text(tr("sync.joinSummary.accountsMerged", mapOf("count" to summary.accounts.size)))
                        }
                        if (summary.feedsRefetched.isNotEmpty()) {
                            Text(tr("sync.joinSummary.feedsRefetched", mapOf("count" to summary.feedsRefetched.size)))
                        }
                        TextButton(onClick = { sync.joinSummary = null }) { Text(tr("buttons.done")) }
                    }
                }
            }
            if (configuration != null) {
                val choices = configuration.choices
                section(tr("sync.whatToSync"))
                items(SyncCategory.entries, key = { it.field }) { category ->
                    val enabled = category.available(choices) && !busy && !status.removed
                    val checked = category.checked(choices)
                    SyncCheckbox(
                        title = tr(category.title),
                        hint = tr(category.hint),
                        checked = checked,
                        enabled = enabled,
                        onClick = {
                            if (!checked && category in listOf(SyncCategory.Passwords, SyncCategory.OwnKeys)) {
                                confirmCategory = category
                            } else {
                                saveChoices(JsonObject(choices + (category.field to JsonPrimitive(!checked))))
                            }
                        },
                    )
                }
                val warnings = syncChoiceWarnings(devices, choices, locale)
                warnings.forEach { warning -> plain { SettingsEmptyLabel(warning) } }
                section(tr("sync.accounts.scope"))
                val local = accounts.filter { it.engine != "local" }.associateBy { it.syncNaturalId() }
                val remote = sync.directory.groupBy { it.naturalId }
                val ids = (local.keys + remote.keys).toList()
                val selected = configuration.scope
                val editable = !busy && !status.removed
                item {
                    Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        RadioButton(selected.all, { saveChoices(configuration.withScope(selected.copy(all = true))) }, enabled = editable)
                        Text(tr("kanban.allAccounts"), modifier = Modifier.weight(1f))
                        RadioButton(!selected.all, {
                            saveChoices(configuration.withScope(selected.copy(all = false, accounts = selected.accounts.ifEmpty { local.keys })))
                        }, enabled = editable)
                        Text(tr("rules.selectedAccounts"), modifier = Modifier.weight(1f))
                    }
                }
                if (!selected.all) {
                    if (ids.isEmpty()) {
                        item { SettingsEmptyLabel(tr("sync.accounts.empty")) }
                    }
                    items(ids, key = { "account:$it" }) { id ->
                        val account = local[id]
                        val entry = remote[id]?.firstOrNull()
                        val label =
                            account?.displayName.orEmpty().ifBlank {
                                account?.email.orEmpty().ifBlank { entry?.email.orEmpty().ifBlank { id } }
                            }
                        SyncCheckbox(
                            title = label,
                            hint =
                                if (account == null && entry != null) {
                                    tr("sync.accounts.onDevice", mapOf("device" to entry.deviceName))
                                } else {
                                    account?.email?.takeIf { it != label }
                                },
                            checked = id in selected.accounts,
                            enabled = editable,
                            leading = { AccountBadgeAvatar(label, account?.avatarUrl ?: entry?.avatarUrl.orEmpty(), size = 32.dp) },
                            onClick = {
                                val updated = if (id in selected.accounts) selected.accounts - id else selected.accounts + id
                                saveChoices(configuration.withScope(selected.copy(accounts = updated)))
                            },
                        )
                    }
                    plain {
                        SettingsEmptyLabel(tr("sync.accounts.newAccountsHint"))
                    }
                    item {
                        TextButton(enabled = editable && ids.isNotEmpty(), onClick = {
                            saveChoices(configuration.withScope(selected.copy(accounts = selected.accounts + ids)))
                        }) { Text(tr("sync.accounts.selectAll")) }
                    }
                }
                section(tr("sync.forwarding.title"))
                item {
                    val current = devices.firstOrNull { it.id == configuration.forwardingDevice }
                    Column {
                        ListItem(
                            headlineContent = { Text(tr("sync.forwarding.device")) },
                            supportingContent = { Text(tr("sync.forwarding.hint")) },
                        )
                        TextButton(
                            enabled = editable && devices.any { !it.pending },
                            onClick = { forwardingMenu = true },
                        ) {
                            Text(current?.label ?: tr("sync.forwarding.none"))
                        }
                        DropdownMenu(expanded = forwardingMenu, onDismissRequest = { forwardingMenu = false }) {
                            devices.filterNot { it.pending }.forEach { device ->
                                DropdownMenuItem(
                                    text = { Text(device.label) },
                                    onClick = {
                                        forwardingMenu = false
                                        saveChoices(choices, device.id, changeForwarding = true)
                                    },
                                )
                            }
                        }
                    }
                }
            }
            section(tr("sync.devicesTitle", mapOf("count" to devices.size)))
            if (devices.isEmpty()) item { SettingsEmptyLabel(tr("sync.noDevices")) }
            items(devices, key = { "device:${it.id}" }) { device ->
                SyncDeviceRow(device, now, !busy && !status.removed && !status.waiting) {
                    error = ""
                    removeDevice = device
                }
            }
            item {
                SettingsRow(Icons.Filled.Add, tr("sync.addDevice.button"), onClick = {
                    if (!busy && !status.removed && !status.waiting) dialog = SyncDialog.Invite
                })
            }
        }
    }
}

@Composable
private fun SyncDeviceRow(
    device: SyncDevice,
    now: Long,
    canRemove: Boolean,
    onRemove: () -> Unit,
) {
    val locale = LocalAppLocale.current
    val platform =
        when (device.platform) {
            "desktop" -> tr("sync.platform.desktop")
            "mobile" -> tr("sync.platform.mobile")
            else -> null
        }
    ListItem(
        headlineContent = { Text(device.label) },
        supportingContent = {
            Column {
                val description = listOfNotNull(platform, if (device.thisDevice) tr("sync.thisDevice") else null)
                if (description.isNotEmpty()) Text(description.joinToString(" · "))
                Text(
                    if (device.pending) {
                        tr("sync.waitingForConfirmation")
                    } else {
                        tr(
                            "sync.deviceLastSync",
                            mapOf("time" to syncRelativeTime(device.lastSyncMs, now, locale)),
                        )
                    },
                )
                device.choices?.let { choices ->
                    val labels = SyncCategory.entries.filter { it.effective(choices) }.map { tr(it.title) }
                    if (labels.isNotEmpty()) Text(labels.joinToString(", "))
                }
            }
        },
        trailingContent =
            if (canRemove && !device.thisDevice && !device.pending) {
                { TextButton(onClick = onRemove) { Text(tr("sync.removeDevice.action")) } }
            } else {
                null
            },
    )
}

@Composable
private fun SyncSetupDialog(
    joining: Boolean,
    busy: Boolean,
    error: String,
    onDismiss: () -> Unit,
    onSubmit: (name: String, code: String?, url: String, username: String, password: String, proxy: String) -> Unit,
) {
    var name by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var url by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var proxy by remember { mutableStateOf("global") }
    var scanning by remember { mutableStateOf(false) }
    val location = remember(code) { syncJoinLocation(code) }
    val webdav = location as? SyncJoinLocation.WebDav
    val clipboard = LocalClipboardManager.current

    fun setCode(next: String) {
        code = next
        password = ""
    }
    if (scanning) {
        SyncQrScannerDialog(onDismiss = { scanning = false }, onResult = {
            setCode(it)
            scanning = false
        })
        return
    }
    val validCredentials =
        if (joining) {
            webdav != null && (webdav.includesPassword || password.isNotEmpty())
        } else {
            url.isNotBlank() && username.isNotBlank() && password.isNotEmpty()
        }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr(if (joining) "sync.join.title" else "sync.enable")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                SyncField(name, { name = it }, "sync.deviceName", !busy)
                if (joining) {
                    Text(tr("sync.join.codeHint"))
                    Row {
                        TextButton(enabled = !busy, onClick = { scanning = true }) { Text(tr("sync.join.scanCode")) }
                        TextButton(enabled = !busy, onClick = { setCode(clipboard.getText()?.text.orEmpty()) }) {
                            Text(tr("common.paste"))
                        }
                    }
                    SyncField(code, ::setCode, "sync.join.codeLabel", !busy)
                }
                if (!joining || webdav != null) {
                    SyncField(webdav?.url ?: url, { url = it }, "sync.webdav.url", !busy && !joining, KeyboardType.Uri)
                    SyncField(webdav?.username ?: username, { username = it }, "accounts.fields.username", !busy && !joining)
                    if (webdav?.includesPassword != true) {
                        SyncField(password, { password = it }, "accounts.fields.password", !busy, KeyboardType.Password)
                    }
                    SyncProxyChoice(proxy, enabled = !busy) { proxy = it }
                }
                if (code.isNotBlank() && location == null) SyncError(tr("sync.join.invalidCode"))
                if (location == SyncJoinLocation.Folder) SyncError(tr("sync.join.requiresFolder"))
                if (error.isNotBlank()) SyncError(error)
            }
        },
        confirmButton = {
            TextButton(
                enabled = !busy && name.isNotBlank() && name.trim().encodeToByteArray().size <= 256 && validCredentials,
                onClick = { onSubmit(name, code.takeIf { joining }, webdav?.url ?: url, webdav?.username ?: username, password, proxy) },
            ) { Text(tr(if (joining) "sync.join.action" else "sync.enable")) }
        },
        dismissButton = { TextButton(enabled = !busy, onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

/** Device-local: whether this device reaches the WebDAV server through the app proxy. */
@Composable
private fun SyncProxyChoice(
    value: String,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onChange: (String) -> Unit,
) {
    Column(modifier) {
        Text(tr("settings.network.proxy"), style = MaterialTheme.typography.titleSmall)
        Text(
            tr("sync.webdav.proxyHint"),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Row(verticalAlignment = Alignment.CenterVertically) {
            for (mode in listOf("global", "direct")) {
                // One selectable item, so screen readers announce the label with the state.
                Row(
                    Modifier.selectable(
                        selected = value == mode,
                        enabled = enabled,
                        role = Role.RadioButton,
                        onClick = { onChange(mode) },
                    ),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    RadioButton(value == mode, onClick = null, enabled = enabled)
                    Text(
                        tr(if (mode == "global") "settings.network.modeGlobal" else "settings.network.modeDirect"),
                        modifier = Modifier.padding(end = 16.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun SyncField(
    value: String,
    change: (String) -> Unit,
    label: String,
    enabled: Boolean,
    keyboard: KeyboardType = KeyboardType.Text,
) {
    OutlinedTextField(
        value = value,
        onValueChange = change,
        label = { Text(tr(label)) },
        enabled = enabled,
        modifier = Modifier.fillMaxWidth(),
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = keyboard),
        visualTransformation =
            if (keyboard == KeyboardType.Password) {
                PasswordVisualTransformation()
            } else {
                androidx.compose.ui.text.input.VisualTransformation.None
            },
    )
}

@Composable
private fun SyncPasswordDialog(
    busy: Boolean,
    error: String,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
) {
    var password by remember { mutableStateOf("") }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("sync.webdav.updatePassword")) },
        text = {
            Column {
                SyncField(password, { password = it }, "accounts.fields.password", !busy, KeyboardType.Password)
                if (error.isNotBlank()) SyncError(error)
            }
        },
        confirmButton = {
            TextButton(enabled = !busy && password.isNotEmpty(), onClick = { onSave(password) }) { Text(tr("buttons.save")) }
        },
        dismissButton = { TextButton(enabled = !busy, onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

@Composable
private fun SyncInviteDialog(
    sync: DeviceSyncState,
    onDismiss: () -> Unit,
) {
    val locale = LocalAppLocale.current
    val clipboard = LocalClipboardManager.current
    var includePassword by remember { mutableStateOf(false) }
    var generation by remember { mutableStateOf(0) }
    var invite by remember { mutableStateOf<DeviceSyncInvite?>(null) }
    var now by remember { mutableStateOf(currentTimeMillis()) }
    var busy by remember { mutableStateOf(true) }
    var copied by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    LaunchedEffect(includePassword, generation) {
        invite = null
        busy = true
        copied = false
        error = ""
        try {
            invite = sync.call("invite", buildJsonObject { put("include_password", includePassword) })
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Exception) {
            error = syncErrorText(failure.message.orEmpty(), locale)
        } finally {
            busy = false
        }
    }
    LaunchedEffect(Unit) {
        while (true) {
            now = currentTimeMillis()
            delay(1_000)
        }
    }
    val current = invite
    val expired = current != null && now >= current.expiresMs
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("sync.addDevice.title")) },
        text = {
            Column(
                Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(tr("sync.addDevice.keepOpenHint"))
                SyncCheckbox(
                    tr("sync.webdav.includePassword"),
                    if (includePassword) tr("sync.webdav.passwordWarning") else null,
                    includePassword,
                    enabled = !busy,
                    onClick = {
                        invite = null
                        includePassword = !includePassword
                    },
                )
                when {
                    busy -> {
                        Text(tr("common.loading"))
                    }

                    expired -> {
                        SyncError(tr("sync.addDevice.expired"))
                    }

                    error.isNotBlank() -> {
                        SyncError(error)
                    }

                    current != null -> {
                        SyncQrImage(current.code, tr("sync.addDevice.qrLabel"))
                        Text(tr("sync.addDevice.joinCodeLabel"), style = MaterialTheme.typography.labelMedium)
                        Text(
                            current.code,
                            fontFamily = FontFamily.Monospace,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        val seconds = ((current.expiresMs - now) / 1_000).coerceAtLeast(0)
                        val time = "${seconds / 60}:${(seconds % 60).toString().padStart(2, '0')}"
                        Text(tr("sync.addDevice.expiresIn", mapOf("time" to time)))
                    }
                }
                if (!busy && (expired || error.isNotBlank())) {
                    TextButton(onClick = { generation++ }) { Text(tr("sync.addDevice.regenerate")) }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = current != null && !expired, onClick = {
                current?.let {
                    clipboard.setText(AnnotatedString(it.code))
                    copied = true
                }
            }) { Text(tr(if (copied) "common.copied" else "sync.addDevice.copyCode")) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.close")) } },
    )
}

@Composable
private fun SyncCheckbox(
    title: String,
    hint: String?,
    checked: Boolean,
    enabled: Boolean,
    leading: (@Composable () -> Unit)? = null,
    onClick: () -> Unit,
) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = hint?.let { { Text(it) } },
        leadingContent = leading,
        trailingContent = { Checkbox(checked, onCheckedChange = null, enabled = enabled) },
        modifier = Modifier.toggleable(checked, enabled = enabled, role = Role.Checkbox, onValueChange = { onClick() }),
    )
}

@Composable
private fun SyncConfirm(
    title: String,
    message: String,
    confirm: String,
    titleArgs: Map<String, Any?> = emptyMap(),
    busy: Boolean = false,
    error: String = "",
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = { if (!busy) onDismiss() },
        title = { Text(tr(title, titleArgs)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(message)
                if (error.isNotBlank()) SyncError(error)
            }
        },
        confirmButton = { TextButton(enabled = !busy, onClick = onConfirm) { Text(tr(confirm)) } },
        dismissButton = { TextButton(enabled = !busy, onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}

@Composable
private fun SyncError(
    message: String,
    modifier: Modifier = Modifier,
) {
    Text(message, modifier, color = MaterialTheme.colorScheme.error)
}

@Composable
internal expect fun SyncQrImage(
    code: String,
    label: String,
)

@Composable
internal expect fun SyncQrScannerDialog(
    onDismiss: () -> Unit,
    onResult: (String) -> Unit,
)

@Composable
internal fun SyncScannerDialog(
    onDismiss: () -> Unit,
    content: @Composable () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(tr("sync.join.scanCode")) },
        text = {
            Column(Modifier.fillMaxWidth().heightIn(min = 56.dp)) { content() }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(tr("buttons.cancel")) } },
    )
}
