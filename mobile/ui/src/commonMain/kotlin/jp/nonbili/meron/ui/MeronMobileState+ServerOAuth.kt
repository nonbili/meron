package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.RemoteMeronCore
import jp.nonbili.meron.shared.parseServerOAuthBegin
import jp.nonbili.meron.shared.parseServerOAuthComplete
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * A Gmail or Outlook mailbox added to a Meron server: the server runs the
 * sign-in (oauth.gmailBegin / oauth.outlookBegin) and keeps the tokens. The
 * provider sends the browser back to an address on this device, where the
 * host listens, and the server finishes the sign-in from it
 * (oauth.completeRedirect). [reconnect] names a mailbox to sign in to
 * again. False where the open profile isn't a server's, whose sign-in is the
 * app's own.
 */
internal fun MeronMobileState.signInThroughServer(
    provider: String,
    reconnect: String? = null,
): Boolean {
    val session = core.remote ?: return false
    // Two begins at once would race at the server, where the later one to
    // arrive replaces the other's sign-in.
    if (serverSignInJob?.isActive == true) return true
    val begin = if (provider == "gmail") "oauth.gmailBegin" else "oauth.outlookBegin"
    val label = if (provider == "gmail") "Google" else "Outlook"
    // The form's names, as they are now: the activity may be another by the
    // time the browser comes back.
    val names = displayName.trim() to senderName.trim()
    val listening =
        services.listenForOAuthRedirect { address ->
            ServerOAuthRedirects.pending.value = ServerOAuthRedirect(session, address, reconnect, names.first, names.second)
        }
    if (listening == null) {
        status = trs("mobile.android.oauthBrowserLaunchFailed")
        return true
    }
    val params =
        buildJsonObject {
            put("redirect_uri", listening.address)
            reconnect?.let { put("id", it) }
        }.toString()
    serverSignInJob =
        scope.launch {
            runCatching { withContext(ioDispatcher) { parseServerOAuthBegin(core.invoke(begin, params)) } }
                .onSuccess { (url, state) ->
                    listening.expect(state)
                    status = trs("mobile.status.openedProviderSignIn", mapOf("provider" to label))
                    services.openOAuthUrl(
                        url = url,
                        callbackScheme = "http",
                        onCallback = {},
                        onFailure = { message ->
                            listening.stop()
                            status = withReason(trs("mobile.android.oauthBrowserLaunchFailed"), message) { key, args -> trs(key, args) }
                        },
                    )
                }.onFailure {
                    listening.stop()
                    if (it is CancellationException) throw it
                    errorBanner = it.message ?: trs("mobile.status.addAccountFailed")
                    status = trsError("mobile.status.addAccountFailed", it)
                }
        }
    return true
}

internal fun MeronMobileState.finishServerSignIn(redirect: ServerOAuthRedirect) {
    // A reconnect is finished where it was asked for: on Add account, a
    // retry would add the mailbox again rather than reconnect it.
    if (redirect.reconnect == null) {
        addSection = 0
        screen = Screen.AddAccount
    }
    status = trs("accounts.oauth.finishingSignIn")
    val params =
        buildJsonObject {
            put("url", redirect.address)
            put("display_name", redirect.displayName)
            put("sender_name", redirect.senderName)
        }.toString()
    scope.launch {
        runCatching { withContext(ioDispatcher) { parseServerOAuthComplete(core.invoke("oauth.completeRedirect", params)) } }
            .onSuccess { email ->
                errorBanner = null
                status = trs("mobile.status.accountConnected", mapOf("account" to email))
                screen = Screen.Mail
                // The mailbox is the server's now: a list that fails to load
                // here loads with the next.
                runCatching { withContext(ioDispatcher) { MobileMailCommandClient(core).listAccounts() } }
                    .onSuccess { accounts ->
                        applyAccounts(accounts, preferEmail = email.ifBlank { null })
                        val account = coreAccounts.firstOrNull { it.email.equals(email, ignoreCase = true) }
                        account?.let { selectedCoreAccountId = it.id }
                        syncCoreThreads(accountOverride = account?.id ?: selectedCoreAccountId, folderOverride = INBOX_FOLDER, syncFirst = true)
                    }.onFailure { if (it is CancellationException) throw it }
            }.onFailure {
                if (it is CancellationException) throw it
                errorBanner = it.message ?: trs("mobile.status.oauthExchangeFailed")
                status = trsError("mobile.status.oauthExchangeFailed", it)
            }
    }
}

/** The redirect a host heard for a sign-in [session] began, which only that
 *  session finishes: the code it carries is for that server alone. */
internal class ServerOAuthRedirect(
    val session: RemoteMeronCore,
    val address: String,
    val reconnect: String?,
    val displayName: String,
    val senderName: String,
)

/** The redirect a host heard for a server's sign-in, until its session's
 *  state, on screen now, finishes it. */
internal object ServerOAuthRedirects {
    val pending = MutableStateFlow<ServerOAuthRedirect?>(null)
}

/** Where the host's listener sends the browser once it has the address a
 *  server's sign-in came back to: the app, in front again. */
const val SERVER_OAUTH_RETURN = "jp.nonbili.meron.oauth://oauth/server"
