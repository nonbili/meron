package jp.nonbili.meron.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.filled.EditNote
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatNotice

/** A string about chats; looked up by the part of its key after `chats.`. */
@Composable
@ReadOnlyComposable
internal fun chatText(
    key: String,
    vararg args: Pair<String, Any?>,
): String = tr("chats.$key", args.toMap())

/** A service by its own name, the same in every language. */
internal fun serviceName(service: String): String =
    when (service) {
        "telegram" -> "Telegram"
        "signal" -> "Signal"
        "matrix" -> "Matrix"
        else -> service
    }

/** Whether that is a person. On Telegram, groups and channels write as well. */
internal fun canWriteTo(
    service: String,
    actor: String,
): Boolean = actor.isNotEmpty() && (service != "telegram" || actor[0] in "u@")

/** What a chat is called: the one with oneself as its service calls it. */
@Composable
@ReadOnlyComposable
internal fun chatTitle(
    service: String,
    title: String,
    toSelf: Boolean,
): String =
    when {
        toSelf && service == "signal" -> chatText("noteToSelf")
        toSelf && service == "telegram" -> chatText("savedMessages")
        else -> title.ifEmpty { chatText("unknown") }
    }

@Composable
@ReadOnlyComposable
internal fun ChatsState.titleOf(chat: Chat): String = chatTitle(account(chat.accountId)?.service.orEmpty(), chat.title, chat.toSelf)

private val kindKeys =
    mapOf(
        "photo" to "mediaPhoto",
        "video" to "mediaVideo",
        "audio" to "mediaAudio",
        "voice" to "mediaVoice",
        "sticker" to "mediaSticker",
        "animation" to "mediaAnimation",
        "file" to "mediaFile",
        "poll" to "poll",
        "contact" to "contact",
        "location" to "location",
        "view_once" to "view_once",
        "expired" to "expired",
    )

/** What an attachment, or a message Meron can't show, is; empty if there is no
 *  better word than that. */
@Composable
@ReadOnlyComposable
internal fun chatKindText(kind: String): String = kindKeys[kind]?.let { chatText(it) }.orEmpty()

private val noticeKeys =
    mapOf(
        "created" to "noticeCreated",
        "renamed" to "noticeRenamed",
        "photo_changed" to "noticePhoto",
        "photo_removed" to "noticePhoto",
        "joined" to "noticeJoined",
        "left" to "noticeLeft",
        "pinned" to "noticePinned",
        "call" to "noticeCall",
        "timer" to "noticeTimer",
        "identity_changed" to "noticeIdentity",
    )

@Composable
@ReadOnlyComposable
internal fun chatNoticeText(
    notice: ChatNotice,
    sender: String,
): String {
    if (notice.kind == "custom" && notice.detail.isNotEmpty()) return notice.detail
    val unknown = chatText("unknown")
    val name = sender.ifEmpty { unknown }
    // Joining and leaving may be the sender's own doing.
    val people = notice.names.joinToString(", ") { it.ifEmpty { unknown } }.ifEmpty { name }
    return chatText(noticeKeys[notice.kind] ?: "noticeOther", "name" to name, "people" to people, "detail" to notice.detail)
}

/** The newest message of a chat in a line. */
@Composable
@ReadOnlyComposable
internal fun chatPreviewText(chat: Chat): String {
    if (chat.invited) return chatText("invitedBy", "name" to chat.invitedBy)
    if (chat.request) return chatText("request")
    val last = chat.lastMessage ?: return ""
    val words = last.text.ifEmpty { chatKindText(last.kind) }
    val who =
        when {
            // To oneself, nobody else writes.
            last.outgoing -> if (chat.toSelf) "" else chatText("you")

            chat.kind == "group" -> last.senderName

            else -> ""
        }
    return if (who.isNotEmpty() && words.isNotEmpty()) "$who: $words" else words
}

// The marks are from Simple Icons (CC0), as on the desktop: `ServiceIcon.tsx`.
private const val TELEGRAM =
    "M11.944 0A12 12 0 0 0 0 12a12 12 0 0 0 12 12 12 12 0 0 0 12-12A12 12 0 0 0 12 0a12 12 0 0 0-.056 0zm4.962 7.224c.1-.002.321.023.465.14a.506.506 0 0 1 .171.325c.016.093.036.306.02.472-.18 1.898-.962 6.502-1.36 8.627-.168.9-.499 1.201-.82 1.23-.696.065-1.225-.46-1.9-.902-1.056-.693-1.653-1.124-2.678-1.8-1.185-.78-.417-1.21.258-1.91.177-.184 3.247-2.977 3.307-3.23.007-.032.014-.15-.056-.212s-.174-.041-.249-.024c-.106.024-1.793 1.14-5.061 3.345-.48.33-.913.49-1.302.48-.428-.008-1.252-.241-1.865-.44-.752-.245-1.349-.374-1.297-.789.027-.216.325-.437.893-.663 3.498-1.524 5.83-2.529 6.998-3.014 3.332-1.386 4.025-1.627 4.476-1.635z"
private const val SIGNAL =
    "M12 2.25a9.75 9.75 0 0 0-8.539 14.459c.074.134.1.292.064.441l-1.013 4.338 4.338-1.013a.62.62 0 0 1 .441.064A9.7 9.7 0 0 0 12 21.75c5.385 0 9.75-4.365 9.75-9.75S17.385 2.25 12 2.25"
private const val MATRIX =
    "M.632.55v22.9H2.28V24H0V0h2.28v.55zm7.043 7.26v1.157h.033c.309-.443.683-.784 1.117-1.024.433-.245.936-.365 1.5-.365.54 0 1.033.107 1.481.314.448.208.785.582 1.02 1.108.254-.374.6-.706 1.034-.992.434-.287.95-.43 1.546-.43.453 0 .872.056 1.26.167.388.11.716.286.993.53.276.245.489.559.646.951.152.392.23.863.23 1.417v5.728h-2.349V11.52c0-.286-.01-.559-.032-.812a1.755 1.755 0 0 0-.18-.66 1.106 1.106 0 0 0-.438-.448c-.194-.11-.457-.166-.785-.166-.332 0-.6.064-.803.189a1.38 1.38 0 0 0-.48.499 1.946 1.946 0 0 0-.231.696 5.56 5.56 0 0 0-.06.785v4.768h-2.35v-4.8c0-.254-.004-.503-.018-.752a2.074 2.074 0 0 0-.143-.688 1.052 1.052 0 0 0-.415-.503c-.194-.125-.476-.19-.854-.19-.111 0-.259.024-.439.074-.18.051-.36.143-.53.282-.171.138-.319.337-.439.595-.12.259-.18.6-.18 1.02v4.966H5.46V7.81zm15.693 15.64V.55H21.72V0H24v24h-2.28v-.55z"

private class ServiceMark(
    val path: String,
    val disc: Color,
    val mark: Color,
    val inset: Float,
    val size: Float,
)

private fun markOf(service: String): ServiceMark? =
    when (service) {
        "telegram" -> ServiceMark(TELEGRAM, Color.White, Color(0xFF26A5E4), 0f, 1f)
        "signal" -> ServiceMark(SIGNAL, Color(0xFF3A76F0), Color.White, 4.2f, 0.65f)
        "matrix" -> ServiceMark(MATRIX, Color(0xFF0DBD8B), Color.White, 5.4f, 0.55f)
        else -> null
    }

/** A chat service's own mark, as a disc. */
@Composable
internal fun ServiceIcon(
    service: String,
    size: Dp = 16.dp,
) {
    val mark = remember(service) { markOf(service) } ?: return
    val path = remember(service) { PathParser().parsePathString(mark.path).toPath() }
    Canvas(Modifier.size(size)) {
        val unit = this.size.minDimension / 24f
        drawCircle(mark.disc, radius = this.size.minDimension / 2f * 0.96f)
        translate(mark.inset * unit, mark.inset * unit) {
            scale(mark.size * unit, pivot = androidx.compose.ui.geometry.Offset.Zero) { drawPath(path, mark.mark) }
        }
    }
}

/** The picture of a chat. The one with oneself has an icon, as in the service's
 *  own app: one's own picture there would look like a person. */
@Composable
internal fun ChatAvatar(
    chat: Chat?,
    service: String,
    title: String,
    size: Dp,
) {
    val own =
        when {
            chat?.toSelf != true -> null
            service == "signal" -> Icons.Filled.EditNote
            service == "telegram" -> Icons.Filled.Bookmark
            else -> null
        }
    if (own != null) Avatar(title, size, own) else ChatAvatar(title, chat?.avatar.orEmpty(), size)
}

/** A picture of `/media/`, or initials. */
@Composable
internal fun ChatAvatar(
    name: String,
    file: String,
    size: Dp,
) = AccountBadgeAvatar(label = name, avatarUrl = if (file.isEmpty()) "" else "/media/$file", size = size)
