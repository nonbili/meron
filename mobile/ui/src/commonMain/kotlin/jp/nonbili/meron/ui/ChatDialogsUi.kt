package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.Archive
import androidx.compose.material.icons.filled.Group
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.NotificationsOff
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Unarchive
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatAccount
import jp.nonbili.meron.shared.protocol.ChatDeleteParams
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatSetAccountParams
import jp.nonbili.meron.shared.protocol.ChatSetParams
import jp.nonbili.meron.shared.protocol.ChatVerifyParams
import jp.nonbili.meron.shared.protocol.ChatVerifyStep
import jp.nonbili.meron.shared.protocol.ChatWallpaper
import jp.nonbili.meron.shared.protocol.CoreCommands
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val POLL_MS = 1_000L

/** What is asked or shown over the chats. */
internal sealed interface ChatDialog {
    data object Join : ChatDialog

    data object Accounts : ChatDialog

    data class Members(
        val chat: Chat,
    ) : ChatDialog

    data class Person(
        val person: ChatPerson,
    ) : ChatDialog

    data class Verify(
        val accountId: String,
    ) : ChatDialog

    data class Wallpaper(
        val accountId: String,
    ) : ChatDialog

    data class SignOut(
        val account: ChatAccount,
    ) : ChatDialog

    data class Leave(
        val chat: Chat,
    ) : ChatDialog

    /** Refuse a chat that a stranger began. */
    data class TurnDown(
        val chat: Chat,
        val block: Boolean,
    ) : ChatDialog

    data class Forward(
        val chat: Chat,
        val message: ChatMessage,
    ) : ChatDialog

    data class Delete(
        val chat: Chat,
        val message: ChatMessage,
        val forEveryone: Boolean,
    ) : ChatDialog
}

/** Something to do with a chat as a whole. */
internal class ChatAction(
    val icon: ImageVector,
    val key: String,
    val danger: Boolean = false,
    val run: () -> Unit,
)

internal fun chatActions(
    chats: ChatsState,
    chat: Chat,
    onDialog: (ChatDialog) -> Unit,
): List<ChatAction> {
    // Who left hears no more of it.
    val account = chats.account(chat.accountId)?.takeIf { chat.joined && !chat.invited } ?: return emptyList()
    val set = { params: ChatSetParams ->
        chats.scope.launch { chats.set(params) }
        Unit
    }
    val base = ChatSetParams(chat.accountId, chat.id)
    return buildList {
        if (chats.hasMembers(chat)) add(ChatAction(Icons.Filled.Group, "members") { onDialog(ChatDialog.Members(chat)) })
        if (account.canMute) {
            val icon = if (chat.muted) Icons.Filled.Notifications else Icons.Filled.NotificationsOff
            add(ChatAction(icon, if (chat.muted) "unmute" else "mute") { set(base.copy(muted = !chat.muted)) })
        }
        if (account.canPin) {
            add(ChatAction(Icons.Filled.PushPin, if (chat.pinned) "unpin" else "pin") { set(base.copy(pinned = !chat.pinned)) })
        }
        if (account.canArchive) {
            val icon = if (chat.archived) Icons.Filled.Unarchive else Icons.Filled.Archive
            add(ChatAction(icon, if (chat.archived) "unarchive" else "archive") { set(base.copy(archived = !chat.archived)) })
        }
        if (if (chat.kind == "direct") account.canLeaveDirect else account.canLeave) {
            add(ChatAction(Icons.AutoMirrored.Filled.Logout, "leave", danger = true) { onDialog(ChatDialog.Leave(chat)) })
        }
    }
}

@Composable
internal fun ChatActionsMenu(
    actions: List<ChatAction>,
    expanded: Boolean,
    onDismiss: () -> Unit,
) {
    MeronDropdownMenu(expanded = expanded, onDismissRequest = onDismiss) {
        actions.forEach { action ->
            val color = if (action.danger) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
            DropdownMenuItem(
                text = { Text(chatText(action.key), color = color) },
                leadingIcon = { Icon(action.icon, contentDescription = null, tint = color) },
                onClick = {
                    onDismiss()
                    action.run()
                },
            )
        }
    }
}

@Composable
internal fun ChatDialogs(
    state: MeronMobileState,
    dialog: ChatDialog?,
    show: (ChatDialog?) -> Unit,
) {
    val chats = state.chats
    val close = { show(null) }
    when (dialog) {
        null -> {}

        ChatDialog.Join -> {
            JoinDialog(chats, close)
        }

        ChatDialog.Accounts -> {
            AccountsSheet(state, show)
        }

        is ChatDialog.Members -> {
            MembersSheet(chats, dialog.chat, show)
        }

        is ChatDialog.Person -> {
            PersonDialog(chats, dialog.person, close)
        }

        is ChatDialog.Verify -> {
            chats.account(dialog.accountId)?.let { VerifyDialog(chats, it, close) }
        }

        is ChatDialog.Wallpaper -> {
            chats.account(dialog.accountId)?.let { WallpaperSheet(state, it) { show(ChatDialog.Accounts) } }
        }

        is ChatDialog.SignOut -> {
            SignOutDialog(chats, dialog.account, close)
        }

        is ChatDialog.Leave -> {
            ConfirmDialog(chats, chatText("confirmLeave", "name" to chats.titleOf(dialog.chat)), chatText("leave"), close) {
                chats.leave(dialog.chat)
            }
        }

        is ChatDialog.TurnDown -> {
            val direct = dialog.chat.kind == "direct"
            val (question, answer) =
                when {
                    dialog.block -> "confirmBlockRequest" to "blockRequest"
                    direct -> "confirmDeleteRequest" to "deleteRequest"
                    else -> "confirmLeaveRequest" to "leaveRequest"
                }
            ConfirmDialog(chats, chatText(question, "name" to chats.titleOf(dialog.chat)), chatText(answer), close) {
                chats.answer(dialog.chat, accept = false, block = dialog.block)
            }
        }

        is ChatDialog.Forward -> {
            ForwardSheet(chats, dialog.chat, dialog.message, close)
        }

        is ChatDialog.Delete -> {
            val label = chatText(if (dialog.forEveryone) "deleteForEveryone" else "deleteForMe")
            ConfirmDialog(chats, chatText("confirmDelete"), label, close) {
                chats.command(CoreCommands.chatDelete, ChatDeleteParams(dialog.chat.accountId, dialog.message.id, dialog.forEveryone))
            }
        }
    }
}

/** Asks before something that can't be taken back; [run] goes on after it has
 *  closed. */
@Composable
private fun ConfirmDialog(
    chats: ChatsState,
    question: String,
    label: String,
    onClose: () -> Unit,
    run: suspend () -> Unit,
) {
    MeronAlertDialog(
        onDismissRequest = onClose,
        text = { Text(question) },
        confirmButton = {
            TextButton(
                onClick = {
                    onClose()
                    chats.scope.launch { run() }
                },
            ) { Text(label, color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClick = onClose) { Text(chatText("cancel")) } },
    )
}

@Composable
internal fun ChatProblem(text: String) {
    if (text.isNotEmpty()) {
        Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
    }
}

@Composable
private fun Hint(text: String) = Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun JoinDialog(
    chats: ChatsState,
    onClose: () -> Unit,
) {
    val accounts = chats.accounts.filter { it.canJoin && !it.paused }
    var chosen by remember { mutableStateOf(chats.listedAccount?.id.orEmpty()) }
    var address by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    val account = accounts.firstOrNull { it.id == chosen } ?: accounts.firstOrNull()
    val scope = rememberCoroutineScope()
    val joinedSpace = chatText("joinedSpace")
    MeronAlertDialog(
        onDismissRequest = onClose,
        title = { Text(chatText("joinChat")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Hint(chatText("joinHint"))
                if (accounts.size > 1) {
                    accounts.forEach { one ->
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(selected = one === account, onClick = { chosen = one.id }, enabled = !busy)
                            ServiceIcon(one.service, 18.dp)
                            Text(one.name, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(start = 8.dp))
                        }
                    }
                }
                SetupField(address, { address = it }, chatText("address"))
                when (account?.service) {
                    "telegram" -> Hint(chatText("hintTelegram"))
                    "signal" -> Hint(chatText("hintSignal"))
                    "matrix" -> Hint(chatText("hintMatrix"))
                }
                ChatProblem(error)
            }
        },
        confirmButton = {
            TextButton(
                enabled = account != null && !busy && address.isNotBlank(),
                onClick = {
                    busy = true
                    error = ""
                    scope.launch {
                        try {
                            if (!chats.join(account!!.id, address)) chats.say(joinedSpace)
                            onClose()
                        } catch (failure: CancellationException) {
                            throw failure
                        } catch (failure: Exception) {
                            error = failure.message.orEmpty()
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text(chatText("join")) }
        },
        dismissButton = { TextButton(onClick = onClose) { Text(chatText("cancel")) } },
    )
}

/** Signing out asks again when the service can't be told. */
@Composable
private fun SignOutDialog(
    chats: ChatsState,
    account: ChatAccount,
    onClose: () -> Unit,
) {
    var failed by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val service = serviceName(account.service)
    val error = failed
    MeronAlertDialog(
        onDismissRequest = { if (!busy) onClose() },
        text = {
            Text(
                if (error == null) {
                    chatText("confirmSignOut", "name" to account.name, "service" to service)
                } else {
                    chatText("signOutFailed", "service" to service, "error" to error)
                },
            )
        },
        confirmButton = {
            TextButton(
                enabled = !busy,
                onClick = {
                    busy = true
                    // Not to be stopped halfway.
                    chats.scope.launch {
                        try {
                            chats.signOut(account.id, anyway = error != null)
                            onClose()
                        } catch (failure: CancellationException) {
                            throw failure
                        } catch (failure: Exception) {
                            failed = failure.message.orEmpty()
                        } finally {
                            busy = false
                        }
                    }
                },
            ) { Text(chatText(if (error == null) "signOut" else "removeAnyway"), color = MaterialTheme.colorScheme.error) }
        },
        dismissButton = { TextButton(onClick = onClose, enabled = !busy) { Text(chatText("cancel")) } },
    )
}

/** The chat accounts, and what can be done with each. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AccountsSheet(
    state: MeronMobileState,
    show: (ChatDialog?) -> Unit,
) {
    val chats = state.chats
    val signIn = { service: String ->
        show(null)
        state.openChatSignIn(service)
    }
    MeronModalBottomSheet(onDismissRequest = { show(null) }) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
            Text(
                chatText("accounts"),
                style = MaterialTheme.typography.titleMedium,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
            chats.accounts.forEach { account ->
                ChatAccountRows(chats, account, canSignIn = account.service in chats.services, onSignIn = signIn, show = show)
                HorizontalDivider()
            }
            chats.services.forEach { service ->
                TextButton(onClick = { signIn(service) }, modifier = Modifier.padding(horizontal = 8.dp)) {
                    ServiceIcon(service, 20.dp)
                    Text(chatText("addAccount", "service" to serviceName(service)), modifier = Modifier.padding(start = 10.dp))
                }
            }
        }
    }
}

@Composable
private fun ChatAccountRows(
    chats: ChatsState,
    account: ChatAccount,
    canSignIn: Boolean,
    onSignIn: (String) -> Unit,
    show: (ChatDialog?) -> Unit,
) {
    val set = { params: ChatSetAccountParams ->
        chats.scope.launch { chats.setAccount(params) }
        Unit
    }
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box {
            ChatAvatar(account.name, account.avatar, 40.dp)
            Box(Modifier.align(Alignment.BottomEnd)) { ServiceIcon(account.service, 16.dp) }
        }
        Column(Modifier.weight(1f)) {
            Text(account.name, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            val trust =
                when (account.trust) {
                    "verified" -> chatText("verified")
                    "unverified" -> chatText("unverified")
                    "asked" -> chatText("verifyAsked", "name" to account.name)
                    else -> serviceName(account.service)
                }
            Text(trust, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            ChatProblem(if (account.signedOut) chatText("signedOut") else account.problem)
        }
    }
    FlowRow(Modifier.padding(horizontal = 8.dp)) {
        if (account.signedOut) {
            if (canSignIn) TextButton(onClick = { onSignIn(account.service) }) { Text(chatText("signInAgain")) }
        } else if (account.canCompare || account.locked) {
            TextButton(onClick = { show(ChatDialog.Verify(account.id)) }) {
                Text(chatText(if (account.canCompare) "verify" else "unlock"))
            }
        }
        TextButton(onClick = { show(ChatDialog.SignOut(account)) }) {
            Text(chatText("signOut"), color = MaterialTheme.colorScheme.error)
        }
    }
    SettingsRow(
        icon = Icons.Filled.Image,
        title = tr("settings.account.chatBackground"),
        subtitle =
            if (account.wallpaperUrl.isNotEmpty()) {
                tr("wallpaper.customBackground")
            } else {
                wallpaperPresetDisplayName(account.wallpaperPreset)
            },
        onClick = { show(ChatDialog.Wallpaper(account.id)) },
        trailing = { WallpaperRowPreview(account.wallpaperPreset, account.wallpaperUrl) },
    )
    SettingsToggleRow(
        icon = Icons.Filled.NotificationsOff,
        title = tr("settings.account.muteNotifications"),
        hint = tr("settings.account.muteNotificationsHint"),
        checked = account.muted,
    ) { set(ChatSetAccountParams(account.id, muted = !account.muted)) }
    val pauseHint = tr("settings.account.pauseAccountHint")
    SettingsToggleRow(
        icon = Icons.Filled.Pause,
        title = tr("settings.account.pauseAccount"),
        hint = if (account.service == "signal") "$pauseHint ${chatText("pauseHintSignal")}" else pauseHint,
        checked = account.paused,
    ) { set(ChatSetAccountParams(account.id, paused = !account.paused)) }
}

internal val ChatAccount?.wallpaperPreset: String
    get() = (this?.wallpaper as? ChatWallpaper.Preset)?.presetId.orEmpty()

internal val ChatAccount?.wallpaperUrl: String
    get() = (this?.wallpaper as? ChatWallpaper.Custom)?.url.orEmpty()

/** Picks the background of an account's chats. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun WallpaperSheet(
    state: MeronMobileState,
    account: ChatAccount,
    onClose: () -> Unit,
) {
    val chats = state.chats
    val url = account.wallpaperUrl
    MeronModalBottomSheet(onDismissRequest = onClose) {
        WallpaperPickerPage(
            selected = if (url.isNotEmpty()) "__custom" else account.wallpaperPreset,
            previewPresetId = account.wallpaperPreset,
            previewCustomUrl = url,
            onSelect = { preset ->
                chats.scope.launch { chats.setAccount(ChatSetAccountParams(account.id, wallpaper = ChatWallpaper.Preset(preset))) }
            },
            onUpload = { state.pickChatWallpaper(account.id) },
        )
    }
}

/** One go at having other devices, and other people's, trust this one. */
private class Verification(
    private val chats: ChatsState,
    private val accountId: String,
) {
    var step by mutableStateOf(ChatVerifyStep(kind = "idle"))
        private set
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf("")
        private set

    /** Counts what was sent, so that a late answer to an earlier one is dropped. */
    private var sent = 0
    val running get() = step.kind in setOf("waiting", "compare", "confirming")

    suspend fun send(
        input: String,
        value: String = "",
    ) {
        val turn = ++sent
        if (input != "poll") busy = true
        try {
            val next = chats.run(CoreCommands.chatVerify, ChatVerifyParams(accountId, input, value))
            if (turn != sent) return
            step = next
            error = ""
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            if (turn == sent) error = failure.message.orEmpty()
        } finally {
            if (turn == sent) busy = false
        }
    }

    /** The other device shouldn't be left waiting. */
    fun leave(declined: Boolean) {
        val active = declined || running || (busy && step.kind != "done")
        sent++
        if (!active) return
        chats.scope.launch { runCatching { chats.run(CoreCommands.chatVerify, ChatVerifyParams(accountId, "cancel", "")) } }
    }
}

@Composable
private fun VerifyDialog(
    chats: ChatsState,
    account: ChatAccount,
    onClose: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val run = remember(account.id) { Verification(chats, account.id) }
    var declined by remember { mutableStateOf(false) }
    // Kept, as entering the key changes it.
    val comparing = remember { account.canCompare }
    val step = run.step
    LaunchedEffect(run.running, run.busy) {
        while (run.running && !run.busy) {
            delay(POLL_MS)
            run.send("poll")
        }
    }
    DisposableEffect(run) { onDispose { run.leave(declined) } }
    MeronAlertDialog(
        // A tap beside it mustn't end what the other device is in the middle of.
        onDismissRequest = { if (!run.running) onClose() },
        title = { Text(chatText(if (comparing) "verify" else "unlock")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                when (step.kind) {
                    "waiting" -> {
                        Hint(chatText("verifyWaiting"))
                    }

                    "confirming" -> {
                        Hint(chatText("verifyConfirming"))
                    }

                    "done" -> {
                        Hint(chatText("verifyDone"))
                    }

                    "compare" -> {
                        CompareEmoji(step, busy = run.busy) { same -> scope.launch { run.send(if (same) "same" else "different") } }
                    }

                    else -> {
                        if (step.kind == "cancelled") ChatProblem(chatText("verifyCancelled", "reason" to step.detail))
                        if (step.kind == "unlocked") Hint(chatText("verifyUnlocked"))
                        VerifyChoices(account, comparing, run) {
                            declined = true
                            onClose()
                        }
                    }
                }
                ChatProblem(run.error)
            }
        },
        confirmButton = { TextButton(onClick = onClose) { Text(chatText(if (run.running) "cancel" else "close")) } },
    )
}

@Composable
private fun CompareEmoji(
    step: ChatVerifyStep,
    busy: Boolean,
    onAnswer: (Boolean) -> Unit,
) {
    Hint(chatText("verifyCompare"))
    FlowRow(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        step.emoji.forEach { emoji ->
            Column(Modifier.width(64.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(emoji.symbol, fontSize = 30.sp, lineHeight = 36.sp)
                Text(emoji.name, style = MaterialTheme.typography.labelSmall, textAlign = TextAlign.Center)
            }
        }
    }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = { onAnswer(false) }, enabled = !busy) { Text(chatText("noMatch")) }
        Button(onClick = { onAnswer(true) }, enabled = !busy) { Text(chatText("match")) }
    }
}

@Composable
private fun VerifyChoices(
    account: ChatAccount,
    comparing: Boolean,
    run: Verification,
    onDecline: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var recovery by remember { mutableStateOf("") }
    val asked = account.trust == "asked"
    if (comparing) {
        Hint(chatText(if (asked) "verifyAnswer" else "verifyStart"))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Button(onClick = { scope.launch { run.send("start") } }, enabled = !run.busy) { Text(chatText("compare")) }
            if (asked) OutlinedButton(onClick = onDecline, enabled = !run.busy) { Text(chatText("decline")) }
        }
        HorizontalDivider()
    }
    Hint(chatText(if (comparing) "orRecovery" else "unlockHint"))
    SetupField(recovery, { recovery = it }, chatText("recovery"), isPassword = true)
    if (run.step.kind == "wrong_key") ChatProblem(chatText("wrongRecovery"))
    OutlinedButton(onClick = { scope.launch { run.send("key", recovery) } }, enabled = !run.busy && recovery.isNotBlank()) {
        Text(chatText("useRecovery"))
    }
}
