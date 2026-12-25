package jp.nonbili.meron.ui

import androidx.compose.runtime.staticCompositionLocalOf
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.ThreadSummary
import jp.nonbili.meron.shared.hasReplyQuote
import jp.nonbili.meron.shared.mayQuoteOriginal
import jp.nonbili.meron.shared.replyQuoteAttribution
import jp.nonbili.meron.shared.replyQuotedPlainBody
import jp.nonbili.meron.shared.withoutQuotedTail

/** Answers a message from the reply bar, quoting it. Null where there is no
 *  bar to answer from: a feed, or a conversation beside the open one. */
internal val LocalReplyFromBar = staticCompositionLocalOf<((MessageBody) -> Unit)?> { null }

/** Whether swiping a message left answers it, rather than moving on to the next conversation. */
internal val LocalSwipeMessageToReply = staticCompositionLocalOf { false }

/** Whether the reply bar can answer [message] by name: a message that has been
 *  sent or received, so not a draft or a reply still on its way out. */
internal fun canReplyFromBar(message: MessageBody): Boolean = message.sendStatus == SendStatus.None && !message.inDraftsFolder() && message.messageId.isNotBlank()

/** The message the user chose to answer, as the conversation has it now: its
 *  body may have loaded since. */
internal fun MeronMobileState.chosenReplyTarget(): MessageBody? = quickReplyTarget?.let { chosen -> messages.firstOrNull { it.id == chosen.id } ?: chosen }

/** The message the reply bar answers: the one the user chose, or else the
 *  conversation's own (see [quickReplyParent]). */
internal fun MeronMobileState.quickReplyAnswered(
    thread: ThreadSummary? = selectedCoreThread,
    messages: List<MessageBody> = this.messages,
): MessageBody? =
    chosenReplyTarget()?.takeIf { thread != null && thread.backendThreadId() == quickReplyThreadId }
        ?: quickReplyParent(thread, messages)

/** Answer [message] from the reply bar, quoting it, whatever the bar holds already. */
internal fun MeronMobileState.chooseReplyTarget(message: MessageBody) {
    if (quickReplyThreadId.isBlank() || !canReplyFromBar(message)) return
    setReplyTarget(message)
    quickReplyFocusRequest = QuickReplyFocusRequest(quickReplyFocusRequest.sequence + 1, caret = quickReplyBody.length)
}

/** Back to answering the conversation, with nothing quoted but what the setting quotes. */
internal fun MeronMobileState.clearReplyTarget() {
    if (quickReplyTarget != null) setReplyTarget(null)
}

private fun MeronMobileState.setReplyTarget(message: MessageBody?) {
    quickReplyTarget = message
    ++quickReplyGeneration
    quickReplyFailure = ""
    // The draft carries who it goes to, what it answers and the quote.
    if (!quickReplyIsBlank()) autoSaveQuickReplyDraft()
}

/** The quote for a reply from the bar to [message]: always for one the user
 *  chose, less what it quotes itself, and otherwise as the setting says. */
internal suspend fun MeronMobileState.barReplyQuoteFor(
    message: MessageBody,
    accountId: String,
    chosen: Boolean,
): ReplyQuote? = if (chosen) buildReplyQuote(message.withoutQuotedTail(), accountId) else replyQuoteFor(message, accountId)

/**
 * The quote a draft of a reply to the chosen [message] ends in, which is how it
 * is known again when reopened (see [savedReplyTarget]). Blank for encrypted
 * mail, whose text stays out of the saved draft.
 */
private fun draftReplyQuote(message: MessageBody): String {
    if (message.crypto?.encrypted == true || !message.mayQuoteOriginal() || !hasReplyQuote(message)) return ""
    return replyQuotedPlainBody(message.withoutQuotedTail(), formatMessageFullTimestamp(message.dateEpochSeconds))
}

/** The reply [text] as its draft holds it: with the chosen message's quote under it. */
internal fun withDraftReplyQuote(
    text: String,
    chosen: MessageBody?,
): String {
    if (chosen == null || text.contains(replyQuoteAttribution(chosen, formatMessageFullTimestamp(chosen.dateEpochSeconds)))) return text
    return (text.trimEnd() + draftReplyQuote(chosen)).trim()
}

/** A saved reply's chosen message, and its text without the quote. */
internal class SavedReplyTarget(
    val message: MessageBody,
    val text: String,
)

/**
 * The message a saved [draft] was chosen to answer, among [messages]. One whose
 * quote was edited elsewhere is nobody's choice any more: its text is kept
 * whole. A message whose text a draft doesn't hold can only be told by not being
 * the one the bar would answer anyway.
 */
internal fun MeronMobileState.savedReplyTarget(
    draft: MessageBody,
    messages: List<MessageBody>,
): SavedReplyTarget? {
    val parentId = draft.inReplyTo.normalizedComposeDraftId()
    if (parentId.isBlank()) return null
    val parent = messages.firstOrNull { it.messageId.normalizedComposeDraftId() == parentId && canReplyFromBar(it) } ?: return null
    val quote = draftReplyQuote(parent)
    if (quote.isBlank()) {
        return if (parent.id == quickReplyParent(messages = messages)?.id) null else SavedReplyTarget(parent, draft.body)
    }
    val at = draft.body.lastIndexOf(replyQuoteAttribution(parent, formatMessageFullTimestamp(parent.dateEpochSeconds)))
    if (at < 0 || !sameLines(draft.body.substring(at), quote)) return null
    return SavedReplyTarget(parent, draft.body.substring(0, at).trimEnd())
}

/** Whether two texts are the same but for line endings and trailing space, which mail doesn't keep. */
private fun sameLines(
    a: String,
    b: String,
): Boolean {
    fun lines(text: String) = text.trim().lines().map { it.trimEnd() }
    return lines(a) == lines(b)
}
