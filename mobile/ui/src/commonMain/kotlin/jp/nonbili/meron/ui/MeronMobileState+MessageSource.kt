package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.MessageSource
import jp.nonbili.meron.shared.MessageSourceParams
import jp.nonbili.meron.shared.MobileMailCommandClient
import jp.nonbili.meron.shared.SendStatus
import jp.nonbili.meron.shared.folderIsDrafts
import jp.nonbili.meron.shared.parseMessageRawResponse
import jp.nonbili.meron.shared.parseMessageSourceResponse
import jp.nonbili.meron.shared.requireCoreOk
import jp.nonbili.meron.shared.threadIdIsRss
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.io.encoding.Base64
import kotlin.io.encoding.ExperimentalEncodingApi

/** The "Show original" view of one message: its source once fetched from the server. */
internal data class MessageSourceView(
    /** This opening of the view: a reply from an earlier one, even of the same message, is stale. */
    val session: Long,
    val message: MessageBody,
    val threadId: String,
    val accountId: String,
    val loading: Boolean = true,
    val source: MessageSource? = null,
    val error: String = "",
    val saving: Boolean = false,
    /** What became of the last copy or save, shown in the view: the app's
     *  snackbar sits behind it. Blank when there is nothing to say. */
    val notice: String = "",
)

private var lastMessageSourceSession = 0L

/** The view if [session] is still the one open. */
private fun MeronMobileState.openMessageSourceView(session: Long): MessageSourceView? = messageSourceView?.takeIf { it.session == session }

/** Updates the view if [session] is still the one open: another opening must not be touched. */
private fun MeronMobileState.updateMessageSourceView(
    session: Long,
    change: (MessageSourceView) -> MessageSourceView,
) {
    openMessageSourceView(session)?.let { messageSourceView = change(it) }
}

/** Whether the message sits in Drafts: by the folder's role first, since a
 *  localized Drafts folder's name can miss, then by its name. */
internal fun MessageBody.inDraftsFolder(): Boolean = folderRole == "drafts" || folderIsDrafts(folderId)

/** Whether [message] has a server copy whose original can be shown: not a feed item, a draft, or a send not yet synced. */
internal fun messageHasOriginal(
    message: MessageBody,
    isRss: Boolean,
): Boolean =
    !isRss &&
        !message.inDraftsFolder() &&
        message.sendStatus == SendStatus.None &&
        !message.id.startsWith("local-send-") &&
        !message.id.startsWith("local-draft-")

/** Opens the message's original source, fetched from the server once the view is up. */
internal fun MeronMobileState.showMessageSource(message: MessageBody) {
    val thread = selectedCoreThread ?: return
    val threadId = thread.backendThreadId()
    if (!messageHasOriginal(message, threadIdIsRss(threadId))) return
    if (!coreLoaded) {
        status = coreUnavailableMessage
        return
    }
    messageSourceView = MessageSourceView(session = ++lastMessageSourceSession, message = message, threadId = threadId, accountId = thread.accountId)
    loadMessageSource()
}

internal fun MeronMobileState.loadMessageSource() {
    val view = messageSourceView ?: return
    messageSourceView = view.copy(loading = true, error = "")
    scope.launch {
        val result =
            runCatching {
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    val response =
                        withManagedGoogleAuth(client, view.accountId) {
                            client.messageSource(MessageSourceParams(view.threadId, view.message.id, view.message.folderId))
                        }
                    parseMessageSourceResponse(requireCoreOk(response))
                }
            }
        // Closed, or another message opened, while this one loaded.
        val current = openMessageSourceView(view.session) ?: return@launch
        messageSourceView =
            result.fold(
                onSuccess = { current.copy(loading = false, source = it) },
                onFailure = { current.copy(loading = false, error = it.message.orEmpty()) },
            )
    }
}

/** Copies the shown source; false when the clipboard refused it. */
internal fun MeronMobileState.copyMessageSource(): Boolean {
    val view = messageSourceView ?: return false
    val source = view.source ?: return false
    // The clipboard has a size limit of its own; past it, copying fails rather than truncates.
    val copied = runCatching { services.copyText(trs("chat.actions.showOriginal"), source.source) }
    updateMessageSourceView(view.session) {
        it.copy(notice = copied.exceptionOrNull()?.let { error -> trsError("mail.toast.copyFailed", error) }.orEmpty())
    }
    return copied.isSuccess
}

/** Saves the whole message, fetched again in full (the view holds at most the display limit), as .eml. */
@OptIn(ExperimentalEncodingApi::class)
internal fun MeronMobileState.saveMessageSource() {
    val view = messageSourceView ?: return
    if (view.saving) return
    messageSourceView = view.copy(saving = true, notice = "")
    scope.launch {
        val result =
            runCatching {
                withContext(ioDispatcher) {
                    val client = MobileMailCommandClient(core)
                    val response =
                        withManagedGoogleAuth(client, view.accountId) {
                            client.messageSource(MessageSourceParams(view.threadId, view.message.id, view.message.folderId, raw = true))
                        }
                    val data = parseMessageRawResponse(requireCoreOk(response))
                    if (data.isEmpty()) error("The message is empty")
                    Base64.Default.decode(data)
                }
            }

        fun done(notice: String) {
            updateMessageSourceView(view.session) { it.copy(saving = false, notice = notice) }
        }
        result
            .onSuccess { bytes ->
                // Closed meanwhile: a save picker for a view no longer there would come from nowhere.
                if (openMessageSourceView(view.session) == null) return@onSuccess
                services.saveFile(bytes, emlFilename(view.message.subject), "message/rfc822") { saved ->
                    saved
                        .onSuccess { done(if (it) trs("chat.messageSaved") else "") }
                        .onFailure { done(trsError("chat.couldNotSaveMessage", it)) }
                }
            }.onFailure {
                done(trsError("chat.couldNotSaveMessage", it))
            }
    }
}

/** Filename bytes before the extension, inside the common 255-byte name limit, as on the desktop. */
private const val EML_NAME_MAX_BYTES = 120

/** A filename for a message's .eml: its subject without what a file system rejects. */
internal fun emlFilename(subject: String): String {
    val cleaned =
        subject
            .filterNot { it.code < 0x20 || it.code == 0x7f || it in "/\\:*?\"<>|" }
            .trim(' ', '.')
    // Whole characters only, up to the byte limit in UTF-8.
    var bytes = 0
    var end = 0
    while (end < cleaned.length) {
        val width = if (cleaned[end].isHighSurrogate() && end + 1 < cleaned.length) 2 else 1
        val size = cleaned.substring(end, end + width).encodeToByteArray().size
        if (bytes + size > EML_NAME_MAX_BYTES) break
        bytes += size
        end += width
    }
    return cleaned.substring(0, end).trimEnd(' ', '.').ifEmpty { "message" } + ".eml"
}
