package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.protocol.ChatSignInStep
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val POLL_MS = 1_000L

/** A server keeps chats only where its administrator offers it. */
internal val MeronMobileState.chatsAvailable get() = core.remote == null || serverChatsOffered

/** What an answer is called, and what to say if the service asks for it again. */
private enum class SignInField(
    val label: String,
    val wrong: String,
    val secret: Boolean = false,
    val keyboard: KeyboardType = KeyboardType.Unspecified,
) {
    Server("server", "wrongServer", keyboard = KeyboardType.Uri),
    Username("username", "wrongUsername"),
    Browser("callback", "wrongCallback", keyboard = KeyboardType.Uri),
    Phone("phone", "wrongPhone", keyboard = KeyboardType.Phone),
    Code("code", "wrongCode", keyboard = KeyboardType.Number),
    Password("password", "wrongPassword", secret = true),

    /** Asked for as a code, which it isn't to the user. It may be left out. */
    Recovery("recovery", "wrongRecovery", secret = true),
}

private val ChatSignInStep.field: SignInField?
    get() =
        when (kind) {
            "server" -> SignInField.Server
            "username" -> SignInField.Username
            "browser" -> SignInField.Browser
            "phone" -> SignInField.Phone
            "code" -> if (detail == "recovery") SignInField.Recovery else SignInField.Code
            "password" -> SignInField.Password
            else -> null
        }

/** What a chat service's names for the failures people meet at signing in mean. */
private val SIGN_IN_FAILURES =
    listOf(
        "CODE_EXPIRED" to "chats.codeExpired",
        "SEND_CODE_UNAVAILABLE" to "chats.noOtherCode",
        "FLOOD" to "chats.tooManyTries",
        "NUMBER_BANNED" to "chats.numberBanned",
    )

/** The catalog key that says in plain words what a failure at signing in means. */
internal fun signInFailureKey(message: String): String? = SIGN_IN_FAILURES.firstOrNull { (name, _) -> name in message }?.second ?: plainReasonKey(message)

/** One attempt to sign in to an account on [service]. */
internal class ChatSignIn(
    private val chats: ChatsState,
    private val scope: CoroutineScope,
    val service: String,
    private val onDone: suspend (String) -> Unit,
) {
    var step by mutableStateOf<ChatSignInStep?>(null)
        private set
    var value by mutableStateOf("")
    var error by mutableStateOf("")
        private set

    /** Whether the error is more than a wrong answer, and may stay. */
    var broken by mutableStateOf(false)
        private set
    var busy by mutableStateOf(false)
        private set

    /** Whether what comes next is waited for in place of the step: another way
     *  to sign in was picked, or all is answered and the chats are read. */
    var switching by mutableStateOf(false)
        private set

    /** Whether the step follows an answer, so its field is typed in next. */
    var answered by mutableStateOf(false)
        private set

    /** Counts the steps, as one can be the same as the last. */
    var steps by mutableStateOf(0)
        private set
    private var attempt = ""
    private var closed = false

    /** What the service may do by itself: the code on screen is scanned or
     *  replaced, or the page is done with. */
    val waits get() = !busy && !broken && (step?.kind == "qr" || step?.kind == "browser")

    private suspend fun advance(next: ChatSignInStep) {
        if (next.kind == "done") {
            attempt = ""
            switching = true
            onDone(next.attempt)
            return
        }
        attempt = next.attempt
        step = next
        steps++
    }

    private fun fail(failure: Exception) {
        val message = failure.message.orEmpty()
        error = signInFailureKey(message)?.let(chats::phrase) ?: message
        broken = true
    }

    fun start() {
        // Not with the screen: what it began has to be given up if that is left.
        scope.launch {
            try {
                val next = chats.signIn("start", service = service)
                if (closed) chats.abandon(next.attempt) else advance(next)
            } catch (failure: CancellationException) {
                throw failure
            } catch (failure: Exception) {
                fail(failure)
            }
        }
    }

    suspend fun poll() {
        val from = step ?: return
        try {
            val next = chats.signIn("poll", attempt = from.attempt)
            if (closed || step !== from || busy) return
            // What was typed was for this step.
            if (next.kind != from.kind) {
                value = ""
                error = ""
            }
            advance(next)
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            if (closed || step !== from || busy) return
            switching = false
            fail(failure)
        }
    }

    fun answer(
        input: String,
        typed: String,
    ) {
        val current = step ?: return
        if (busy) return
        val from = attempt
        busy = true
        switching = input == "qr" || input == "browser"
        error = ""
        broken = false
        scope.launch {
            try {
                val next = chats.signIn(input, attempt = from, value = typed)
                // Left meanwhile, though the account is there if that was all.
                if (closed && next.kind != "done") return@launch
                if (input != "resend" && next.kind == current.kind && next.field == current.field) {
                    error = chats.words(next.field?.wrong ?: "unsupportedStep")
                } else {
                    value = ""
                    answered = true
                }
                advance(next)
            } catch (failure: CancellationException) {
                throw failure
            } catch (failure: Exception) {
                fail(failure)
            } finally {
                busy = false
                switching = false
            }
        }
    }

    fun close() {
        closed = true
        chats.abandon(attempt)
        attempt = ""
    }
}

/** Open the page that adds an account. A chat service picked there earlier is
 *  forgotten, as its page starts to sign in to it; one given in [chatService]
 *  is to be signed in to again. */
internal fun MeronMobileState.showAddAccount(
    section: AddAccountSection,
    chatService: String = "",
) {
    chatSignInService = chatService
    chatSigningInAgain = chatService.isNotEmpty()
    addSection = section
    screen = Screen.AddAccount
}

/** Open the page that signs in again to a chat account on [service], or with
 *  an empty one adds an account. */
internal fun MeronMobileState.openChatSignIn(service: String) {
    previousTopScreen = screen
    showAddAccount(AddAccountSection.Chat, service)
}

/** The add-account page for chats: a service, and then its questions. */
@Composable
internal fun ChatSignInPanel(
    state: MeronMobileState,
    shown: Boolean,
) {
    val chats = state.chats
    var round by remember { mutableStateOf(0) }
    val service = state.chatSignInService
    SetupCard(title = "") {
        if (state.chatSigningInAgain) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ServiceIcon(service, 24.dp)
                Text(serviceName(service), style = MaterialTheme.typography.titleMedium)
            }
        } else {
            Text(chatText("pickService"), style = MaterialTheme.typography.bodyMedium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                chats.services.forEach { one ->
                    FilterChip(
                        selected = one == service,
                        onClick = { state.chatSignInService = one },
                        label = { Text(serviceName(one)) },
                        leadingIcon = { ServiceIcon(one, 18.dp) },
                    )
                }
            }
        }
        if (service in chats.services) {
            if (state.core.remote != null) {
                Text(
                    chatText("keptOnServer"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            key(service, round) {
                val signIn =
                    remember {
                        ChatSignIn(chats, chats.scope, service) { account ->
                            chats.loadAccounts()
                            chats.loadList()
                            // Whoever has gone on to something else stays there.
                            if (state.screen == Screen.AddAccount && state.chatSignInService == service) {
                                chats.showAccount(account)
                                state.chatSignInService = ""
                                state.screen = Screen.Chats
                            }
                        }
                    }
                DisposableEffect(signIn) {
                    signIn.start()
                    onDispose { signIn.close() }
                }
                SignInSteps(state, signIn, shown) { round++ }
            }
        }
    }
}

@Composable
private fun SignInNote(
    signIn: ChatSignIn,
    step: ChatSignInStep,
) {
    val name = serviceName(signIn.service)
    val note =
        when (step.kind) {
            "phone" -> {
                chatText("phoneHint")
            }

            "server" -> {
                chatText("serverHint")
            }

            "username" -> {
                chatText("usernameHint")
            }

            "browser" -> {
                chatText("callbackHint")
            }

            "code" -> {
                chatText(
                    when (step.detail) {
                        "app" -> "codeApp"
                        "sms" -> "codeSms"
                        "call" -> "codeCall"
                        "email" -> "codeEmail"
                        "recovery" -> "recoveryHint"
                        else -> "codeOther"
                    },
                )
            }

            "password" -> {
                val words = chatText(if (signIn.service == "matrix") "plainPassword" else "passwordNote", "service" to name)
                if (step.detail.isEmpty()) words else "$words ${chatText("passwordHint", "hint" to step.detail)}"
            }

            else -> {
                ""
            }
        }
    if (note.isNotEmpty()) {
        Text(note, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun SignInSteps(
    state: MeronMobileState,
    signIn: ChatSignIn,
    shown: Boolean,
    onAgain: () -> Unit,
) {
    val step = signIn.step
    val field = step?.field
    LaunchedEffect(signIn.waits) {
        while (signIn.waits) {
            delay(POLL_MS)
            signIn.poll()
        }
    }
    // The page to sign in on opens by itself, once.
    val page = if (step?.kind == "browser") step.detail else ""
    LaunchedEffect(page) { if (page.isNotEmpty()) state.services.openUrl(page) }

    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (signIn.switching || (step == null && signIn.error.isEmpty())) {
            CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            Text(
                chatText("connecting", "service" to serviceName(signIn.service)),
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.align(Alignment.CenterHorizontally),
            )
            return@Column
        }
        when {
            step == null -> {}

            step.kind == "qr" -> {
                Text(chatText(if (signIn.service == "signal") "qrSignal" else "qrTelegram"), style = MaterialTheme.typography.bodyMedium)
                Box(Modifier.align(Alignment.CenterHorizontally)) { SyncQrImage(step.detail, chatText("useQr")) }
                // Opening it as a link is no way around: Telegram refuses that.
                Text(
                    chatText("qrSameDevice", "service" to serviceName(signIn.service)),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            field == null -> {
                Text(chatText("unsupportedStep"), style = MaterialTheme.typography.bodyMedium)
            }
        }
        if (page.isNotEmpty()) {
            Text(chatText("browserNote"), style = MaterialTheme.typography.bodyMedium)
            OutlinedButton(onClick = { state.services.openUrl(page) }) { Text(chatText("openBrowser")) }
        }
        if (step != null && field != null) {
            SignInNote(signIn, step)
            val submit = {
                if (!signIn.busy && signIn.value.isNotBlank()) {
                    signIn.answer(if (step.kind == "browser") "callback" else step.kind, signIn.value)
                }
            }
            key(field) {
                SetupField(
                    signIn.value,
                    { signIn.value = it },
                    chatText(field.label),
                    isPassword = field.secret,
                    keyboardType = field.keyboard,
                    verbatim = true,
                    readOnly = signIn.busy,
                    // Not from another tab, whose field may be typed in.
                    autoFocus = shown && signIn.answered,
                    onSubmit = submit,
                )
            }
            Button(
                onClick = submit,
                enabled = !signIn.busy && signIn.value.isNotBlank(),
                modifier = Modifier.fillMaxWidth(),
            ) {
                if (signIn.busy) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                } else {
                    Text(chatText("next"))
                }
            }
        }
        ChatProblem(signIn.error)
        SignInOthers(signIn, step, field, onAgain)
    }
}

/** Asks for another code, once the service would send one. */
@Composable
private fun ResendButton(
    signIn: ChatSignIn,
    after: Long,
) {
    var left by remember(signIn.steps) { mutableStateOf(after) }
    LaunchedEffect(signIn.steps) {
        while (left > 0) {
            delay(1_000)
            left--
        }
    }
    TextButton(onClick = { signIn.answer("resend", "") }, enabled = !signIn.busy && left <= 0) {
        Text(if (left > 0) chatText("resendCodeIn", "seconds" to left) else chatText("resendCode"))
    }
}

/** The other ways on from a step. */
@Composable
private fun SignInOthers(
    signIn: ChatSignIn,
    step: ChatSignInStep?,
    field: SignInField?,
    onAgain: () -> Unit,
) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (field == SignInField.Recovery) {
            TextButton(onClick = { signIn.answer("code", "") }, enabled = !signIn.busy) { Text(chatText("skipRecovery")) }
        }
        if (step?.browser == true) {
            TextButton(onClick = { signIn.answer("browser", "") }, enabled = !signIn.busy) { Text(chatText("useBrowser")) }
        }
        step?.resendAfter?.let { ResendButton(signIn, it) }
        if (step?.kind == "phone") {
            TextButton(onClick = { signIn.answer("qr", "") }, enabled = !signIn.busy) { Text(chatText("useQr")) }
        }
        if (step?.kind == "qr" && signIn.service == "telegram" && signIn.error.isEmpty()) {
            TextButton(onClick = onAgain) { Text(chatText("usePhone")) }
        }
        if (signIn.broken) {
            val fresh = step == null || step.kind == "qr"
            OutlinedButton(onClick = onAgain, enabled = !signIn.busy) { Text(chatText(if (fresh) "retry" else "startOver")) }
        }
    }
}
