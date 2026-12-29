package jp.nonbili.meron.ui

import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarResult
import jp.nonbili.meron.shared.ContactSuggestion
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.formatContactSuggestion
import jp.nonbili.meron.shared.protocol.CoreCommand
import jp.nonbili.meron.shared.protocol.CoreCommands
import jp.nonbili.meron.shared.protocol.Correspondent
import jp.nonbili.meron.shared.protocol.MailMarkPeopleReadParams
import jp.nonbili.meron.shared.protocol.MailMoveParams
import jp.nonbili.meron.shared.protocol.MailMovePersonParams
import jp.nonbili.meron.shared.protocol.MailPersonMessagesParams
import jp.nonbili.meron.shared.protocol.call
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement

// What can be done with the mail of a smart folder that lists people, or of one
// of them. Desktop's states/personMoves.ts and markPeopleRead do the same.

/** Where someone's mail goes, by the role of the folder. */
internal enum class PersonTarget(
    val role: String,
    val label: String,
) {
    Archive("archive", "chats.archive"),
    Junk("junk", "threads.actions.markAsSpam"),
    Trash("trash", "threads.actions.moveToTrash"),
    ;

    /** Usually it is the one message of a stranger, which can be undone. */
    fun asksFirst(person: Correspondent): Boolean = this != Archive && person.placed > 1
}

@Serializable
private data class PeopleFailure(
    val message: String = "",
)

/** Mail that left [folderId], and where it is now, as far as the server told. */
@Serializable
private data class PersonMove(
    @SerialName("account_id") val accountId: String,
    @SerialName("folder_id") val folderId: String,
    @SerialName("target_folder_id") val targetFolderId: String? = null,
    @SerialName("target_uids") val targetUids: List<Long>? = null,
) {
    val canGoBack: Boolean get() = !targetFolderId.isNullOrEmpty() && !targetUids.isNullOrEmpty()
}

/** The core's answer: accounts that failed are told of while the rest went on. */
@Serializable
private data class PeopleResult(
    val moves: List<PersonMove> = emptyList(),
    val failures: List<PeopleFailure> = emptyList(),
) {
    val failure: String get() = failures.joinToString("; ") { it.message }
}

private val peopleJson =
    Json {
        ignoreUnknownKeys = true
        coerceInputValues = true
    }

/** Have [accounts] ready to be signed in to, which can take a while. */
private suspend fun MeronMobileState.readyAccounts(accounts: Collection<String>) {
    withContext(ioDispatcher) {
        val client = MobileMailCommandClient(core)
        accounts.forEach { ensureManagedGoogleToken(client, it) }
    }
}

/** Run [command], and show the folder counts it answers with. */
private suspend fun <P> MeronMobileState.changePeopleMail(
    command: CoreCommand<P, JsonElement>,
    params: P,
): PeopleResult {
    val answer = withContext(ioDispatcher) { core.call(command, params) }
    // Those of the accounts that didn't fail.
    applyCoreFolderUnreadChanges(answer.toString())
    return peopleJson.decodeFromJsonElement(PeopleResult.serializer(), answer)
}

/** Tell of what was done. Not as [MeronMobileState.status], which the lists
 *  being read again right after would clear. */
private fun MeronMobileState.tell(message: String) {
    scope.launch { snackbarHost.showSnackbar(message) }
}

/** Show what the core has of mail that changed in [accounts], wherever it is listed. */
private fun MeronMobileState.reloadPeopleMail(accounts: Collection<String>) {
    reloadPeople()
    recountPeople()
    accounts.forEach { account ->
        // One opened meanwhile was read before their mail changed.
        refreshPersonFor(account)
        reloadVisibleMailboxFor(account, "")
        refreshKanbanColumnsForAccount(account)
        scope.launch { refreshFolderCountsFor(account) }
    }
}

private fun MeronMobileState.peopleAccounts(viewAccount: String): List<String> = viewFoldersOf(viewAccount).map { it.accountId }.distinct()

/** Write to [person] from the account last used with them, not to show them
 *  another address of the user's. */
internal fun MeronMobileState.writeToPerson(person: Correspondent) {
    val viewAccount = selectedCoreAccountId
    val accounts = peopleAccounts(viewAccount)
    val to = formatContactSuggestion(ContactSuggestion(name = person.name, addr = person.addr))
    scope.launch {
        val from =
            person.accountId
                ?: accounts.singleOrNull()
                ?: lastAccountWith(viewAccount, person)
                ?: accounts.firstOrNull()
                ?: defaultSendAccountId()
        // Unless the user went elsewhere meanwhile.
        if (screen == Screen.Mail && selectedCoreAccountId == viewAccount) openComposeTo(to, from, returnScreen = Screen.Mail)
    }
}

private suspend fun MeronMobileState.lastAccountWith(
    viewAccount: String,
    person: Correspondent,
): String? =
    try {
        withContext(ioDispatcher) {
            core.call(CoreCommands.mailPersonMessages, MailPersonMessagesParams(accountId = viewAccount, addr = person.addr, limit = 1))
        }.messages.lastOrNull()?.accountId?.ifBlank { null }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (failure: Throwable) {
        Log.w("People", "last account failed", failure)
        null
    }

/** Mark read the mail counted in the smart folder on screen, or only that with
 *  [person]. The rest of the mail in its folders isn't shown there, and stays. */
internal fun MeronMobileState.markPeopleRead(person: Correspondent? = null) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (!showsPeople()) return
    val viewAccount = selectedCoreAccountId
    val accounts = peopleAccounts(viewAccount)

    // What is counted depends on the grouping as well as the folders.
    fun view() = customViewFor(viewAccount)?.let { Triple(it.folders, it.query, it.groupBy) }
    val asked = view()
    people.showRead(viewAccount, person)
    scope.launch {
        readMarkMutex.withLock {
            try {
                readyAccounts(accounts)
                // That, or an earlier write, can have taken a while. The core
                // marks what the view holds by now, which after an edit is not
                // what was asked for.
                if (view() == asked) {
                    val result =
                        changePeopleMail(
                            CoreCommands.mailMarkPeopleRead,
                            MailMarkPeopleReadParams(accountId = viewAccount, addr = person?.addr, onlyAccount = person?.accountId),
                        )
                    check(result.failures.isEmpty()) { result.failure }
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: Throwable) {
                Log.w("People", "mark read failed", failure)
                tell(trsError("notification.markReadFailed", failure))
            }
        }
        reloadPeopleMail(accounts)
    }
}

/** Archive, report as spam or move to Trash the mail with [person] that is in
 *  the folders of the smart folder on screen. That takes them out of its list,
 *  until they write again. */
internal fun MeronMobileState.movePerson(
    person: Correspondent,
    target: PersonTarget,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (!showsPeople()) return
    val viewAccount = selectedCoreAccountId
    val accounts = peopleAccounts(viewAccount)
    val show = people.leave(viewAccount, person)
    scope.launch {
        try {
            // A mark on its way names the messages by where they are now.
            val result =
                readMarkMutex.withLock {
                    readyAccounts(accounts)
                    changePeopleMail(
                        CoreCommands.mailMovePerson,
                        MailMovePersonParams(
                            accountId = viewAccount,
                            addr = person.addr,
                            onlyAccount = person.accountId,
                            targetRole = target.role,
                            // Mail that came in since hasn't been seen, nor asked about.
                            placedKey = person.placedKey,
                        ),
                    )
                }
            tellMoved(result, target, accounts)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (failure: Throwable) {
            Log.w("People", "move failed", failure)
            showTransferFailure("mail.toast.moveFailed", failure)
        } finally {
            show()
        }
        reloadPeopleMail(accounts)
    }
}

private fun MeronMobileState.tellMoved(
    result: PeopleResult,
    target: PersonTarget,
    accounts: List<String>,
) {
    val failure = result.failure.takeIf { result.failures.isNotEmpty() }?.let { trsError("mail.toast.moveFailed", IllegalStateException(it)) }
    if (result.moves.isEmpty()) {
        if (result.failures.isNotEmpty()) {
            showTransferFailure("mail.toast.moveFailed", IllegalStateException(result.failure))
        } else if (target == PersonTarget.Archive) {
            tell(trs("mail.toast.alreadyArchived"))
        }
        return
    }
    // Of several accounts, some can have failed.
    val moved = listOfNotNull(trs("common.movedTo", mapOf("place" to trs("folders.roles.${target.role}"))), failure).joinToString(". ")
    // Only where every copy is known can all of it go back.
    if (!result.moves.all { it.canGoBack }) {
        tell(moved)
        return
    }
    scope.launch {
        val answer = snackbarHost.showSnackbar(message = moved, actionLabel = trs("buttons.undo"), duration = SnackbarDuration.Long)
        if (answer == SnackbarResult.ActionPerformed) movePersonBack(result.moves, accounts)
    }
}

private suspend fun MeronMobileState.movePersonBack(
    moves: List<PersonMove>,
    accounts: List<String>,
) {
    var failure: Throwable? = null
    readMarkMutex.withLock {
        moves.forEach { move ->
            val ids = move.targetUids.orEmpty().map { it.toString() }
            // One account out of reach leaves the others to go back.
            try {
                readyAccounts(listOf(move.accountId))
                changePeopleMail(
                    CoreCommands.mailMove,
                    MailMoveParams(
                        threadId = "${move.accountId}#${move.targetFolderId}#${ids.first()}",
                        targetFolderId = move.folderId,
                        messageIds = ids,
                    ),
                )
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Throwable) {
                Log.w("People", "move back failed", error)
                if (failure == null) failure = error
            }
        }
    }
    tell(failure?.let { trsError("mobile.status.undoFailed", it) } ?: trs("mobile.status.restored"))
    reloadPeopleMail(accounts)
}
