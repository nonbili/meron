package jp.nonbili.meron.ui

import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarResult
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.requireCoreOk
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** How long a reaction can be undone. */
internal const val REACTION_UNDO_MS = 5_000L

/**
 * React to a message. The reaction is an email, which can't be taken back once
 * sent, so it goes out only when its Undo has passed. Mirrors desktop's
 * `reactToMessage`.
 */
internal fun MeronMobileState.reactToMessage(
    message: MessageBody,
    emoji: String,
    undoMs: Long = REACTION_UNDO_MS,
) {
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    if (shownReactions(message, ownReactions).any { it.outgoing && it.emoji == emoji }) return
    showOwnReaction(message.id, emoji, shown = true)
    // One held back before this one goes out now: its Undo makes way.
    snackbarHost.currentSnackbarData?.dismiss()
    // Whatever is wrong with it, sending it says so.
    scope.launch(ioDispatcher) { runCatching { MobileMailCommandClient(core).prepareReaction(message.id, emoji) } }
    scope.launch {
        // Timed here rather than by the snackbar, which only counts down while
        // a screen shows it.
        val answer =
            try {
                withTimeoutOrNull(undoMs) {
                    snackbarHost.showSnackbar(
                        message = trs("chat.reacting", mapOf("emoji" to emoji)),
                        actionLabel = trs("buttons.undo"),
                        duration = SnackbarDuration.Indefinite,
                    )
                }
            } catch (_: CancellationException) {
                // The app's screen is gone, and its Undo with it: sent now.
                null
            }
        if (answer == SnackbarResult.ActionPerformed) {
            showOwnReaction(message.id, emoji, shown = false)
            return@launch
        }
        runCatching {
            withContext(ioDispatcher + NonCancellable) {
                val client = MobileMailCommandClient(core)
                // A message's id starts with its account's.
                val accountId = message.id.substringBefore('#')
                requireCoreOk(withManagedGoogleAuth(client, accountId) { client.react(message.id, emoji) })
            }
        }.onFailure {
            if (it is CancellationException) throw it
            showOwnReaction(message.id, emoji, shown = false)
            status = trsError("chat.reactFailed", it)
        }
    }
}

private fun MeronMobileState.showOwnReaction(
    messageId: String,
    emoji: String,
    shown: Boolean,
) {
    val others = ownReactions[messageId].orEmpty() - emoji
    ownReactions = ownReactions + (messageId to if (shown) others + emoji else others)
}
