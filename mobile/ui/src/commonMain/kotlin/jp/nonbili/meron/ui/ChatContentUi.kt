package jp.nonbili.meron.ui

import androidx.compose.foundation.Image
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.MessageAttachment
import jp.nonbili.meron.shared.ThreadGalleryImage
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatLinkPreview
import jp.nonbili.meron.shared.protocol.ChatMedia
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatTextRun
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Pictures up to this size are fetched as they come into view. */
internal const val FETCHED_UNASKED = 10L * 1024 * 1024
private const val PICTURE_BOX = 260f
private const val STICKER_BOX = 150f

/** What a message may open: never a local file or a script. */
private val safeLink = Regex("^(https?|mailto|tel):", RegexOption.IGNORE_CASE)

// What Telegram takes for somebody's name. It isn't part of an address.
// A lookahead rather than a negated class, as in `bareUrl`.
private val telegramName = Regex("""(^|(?![\p{L}\p{N}_@./])[\s\S])(@[a-zA-Z][a-zA-Z0-9_]{2,31})(?![\p{L}\p{N}_@])""")

/** Where the parts of a text that say by themselves what they are begin and
 *  end: addresses, and with [names] Telegram's names. */
internal fun chatTextMarks(
    text: String,
    names: Boolean,
): List<Triple<Int, Int, String>> {
    val links = findBareUrls(text).map { Triple(it.start, it.end, it.href) }
    if (!names) return links
    val found =
        telegramName.findAll(text).mapNotNull { match ->
            val group = match.groups[2]!!.value
            val start = match.range.last + 1 - group.length
            Triple(start, start + group.length, "").takeIf { links.none { link -> it.first < link.second && link.first < it.second } }
        }
    return (links + found).sortedBy { it.first }
}

private class RunStyles(
    val link: TextLinkStyles,
    val mention: SpanStyle,
    val code: Color,
    val quote: Color,
)

private fun AnnotatedString.Builder.appendPlain(
    text: String,
    names: Boolean,
    styles: RunStyles,
    onOpen: (String) -> Unit,
    onPerson: (actor: String, name: String) -> Unit,
) {
    var at = 0
    for ((start, end, url) in chatTextMarks(text, names)) {
        append(text.substring(at, start))
        val words = text.substring(start, end)
        if (url.isEmpty()) {
            appendMention(words, words, styles, onPerson)
        } else {
            withLink(LinkAnnotation.Url(url, styles.link) { onOpen(url) }) { append(words) }
        }
        at = end
    }
    append(text.substring(at))
}

private fun AnnotatedString.Builder.appendMention(
    words: String,
    actor: String,
    styles: RunStyles,
    onPerson: (actor: String, name: String) -> Unit,
) {
    val look = TextLinkStyles(styles.mention)
    withLink(LinkAnnotation.Clickable("person", look) { onPerson(actor, words) }) { append(words) }
}

private fun spanOf(
    run: ChatTextRun,
    styles: RunStyles,
): SpanStyle {
    val lines =
        listOfNotNull(
            TextDecoration.Underline.takeIf { "underline" in run.styles },
            TextDecoration.LineThrough.takeIf { "strikethrough" in run.styles },
        )
    val code = "code" in run.styles || "pre" in run.styles
    val base = if ("mention" in run.styles) styles.mention else SpanStyle()
    return base.merge(
        SpanStyle(
            fontWeight = if ("bold" in run.styles) FontWeight.SemiBold else null,
            fontStyle = if ("italic" in run.styles || "quote" in run.styles) FontStyle.Italic else null,
            fontFamily = if (code) FontFamily.Monospace else null,
            background = if (code) styles.code else Color.Unspecified,
            color = if ("quote" in run.styles) styles.quote else base.color,
            textDecoration = if (lines.isEmpty()) null else TextDecoration.combine(lines),
        ),
    )
}

/** The words of a message, with their look. */
@Composable
internal fun ChatRunsText(
    message: ChatMessage,
    service: String,
    color: Color,
    /** Shows who a mention is of. */
    onPerson: (actor: String, name: String) -> Unit,
) {
    val uriHandler = LocalUriHandler.current
    val accent = if (message.outgoing) color else MaterialTheme.colorScheme.primary
    // What is hidden isn't there until it is uncovered: a link would open.
    val showPerson by rememberUpdatedState(onPerson)
    var uncovered by rememberSaveable(message.id) { mutableStateOf(false) }
    val styles =
        remember(color, accent) {
            RunStyles(
                link = TextLinkStyles(SpanStyle(color = accent, textDecoration = TextDecoration.Underline)),
                mention = SpanStyle(color = accent, fontWeight = FontWeight.Medium),
                code = color.copy(alpha = 0.1f),
                quote = color.copy(alpha = 0.75f),
            )
        }
    val text =
        remember(message.runs, styles, uncovered) {
            val onOpen = { url: String ->
                runCatching { uriHandler.openUri(url) }
                Unit
            }
            buildAnnotatedString {
                message.runs.forEach { run ->
                    if ("spoiler" in run.styles && !uncovered) {
                        withLink(LinkAnnotation.Clickable("spoiler", TextLinkStyles(SpanStyle(color = styles.quote))) { uncovered = true }) {
                            append(run.text.replace(Regex("\\S"), "▒"))
                        }
                        return@forEach
                    }
                    withStyle(spanOf(run, styles)) {
                        when {
                            safeLink.containsMatchIn(run.url) -> {
                                withLink(LinkAnnotation.Url(run.url, styles.link) { onOpen(run.url) }) { append(run.text) }
                            }

                            "code" in run.styles || "pre" in run.styles -> {
                                append(run.text)
                            }

                            // One of everybody has nobody to show.
                            "mention" in run.styles && run.actor.isNotEmpty() -> {
                                appendMention(run.text, run.actor, styles) { actor, name -> showPerson(actor, name) }
                            }

                            else -> {
                                val names = service == "telegram" && "mention" !in run.styles
                                appendPlain(run.text, names, styles, onOpen) { actor, name -> showPerson(actor, name) }
                            }
                        }
                    }
                }
            }
        }
    Text(text, style = messageBodyTextStyle(MaterialTheme.typography.bodyLarge), color = color)
}

/** A picture shown on the whole screen. */
internal class ChatPicture(
    val file: String,
    val name: String,
    val mimeType: String,
)

/** Whether it can be shown as a picture. */
internal val ChatMedia.isPicture
    get() =
        (kind in setOf("photo", "sticker", "animation") && mime in setOf("image/jpeg", "image/png", "image/webp", "image/gif")) ||
            // Matrix's may not say what they are, and Signal's may be this.
            (kind == "sticker" && (mime.isEmpty() || mime == "image/apng"))

/** Whether it can be listened to. */
private val ChatMedia.isSound get() = kind == "voice" || kind == "audio" || mime.startsWith("audio/")

/** What to call it when saved; many have no name of their own. A sender chose
 *  it, so it names no folder. */
internal fun chatFileName(
    media: ChatMedia,
    messageId: Long,
    file: String,
): String {
    val extension = file.substringAfterLast('/').substringAfterLast('.', "")
    val name =
        media.name
            .substringAfterLast('/')
            .substringAfterLast('\\')
            .trim()
            .trimStart('.')
    return name.ifEmpty { "${media.kind.ifEmpty { "file" }}-$messageId" + if (extension.isEmpty()) "" else ".$extension" }
}

private suspend fun chatFileBytes(file: String): ByteArray? = if (file.isEmpty()) null else loadImageBytes("/media/$file")

internal fun MeronMobileState.saveChatMedia(
    chat: Chat,
    messageId: Long,
    index: Int,
    media: ChatMedia,
) {
    scope.launch {
        val file = chats.download(chat.accountId, messageId, index, media)
        val bytes = chatFileBytes(file)
        if (bytes == null) {
            status = trs("chats.downloadFailed")
        } else {
            services.saveFile(bytes, chatFileName(media, messageId, file), media.mime) { result ->
                result.exceptionOrNull()?.let { status = it.message.orEmpty() }
            }
        }
    }
}

internal fun chatDuration(ms: Long): String {
    val seconds = (ms + 500) / 1000
    return "${seconds / 60}:${(seconds % 60).toString().padStart(2, '0')}"
}

/** An attachment: a picture, or a row that opens the file. */
@Composable
internal fun ChatMediaView(
    chats: ChatsState,
    chat: Chat,
    messageId: Long,
    index: Int,
    media: ChatMedia,
    color: Color,
    onPicture: (ChatPicture) -> Unit,
    onMenu: () -> Unit,
) {
    val key = chats.downloadKey(chat.accountId, messageId, index, media)
    val state = chats.downloads[key]
    var fetched by rememberSaveable(key) { mutableStateOf("") }
    // A cover of its own, for each file that takes the place of another.
    var covered by rememberSaveable(key, media.spoiler) { mutableStateOf(media.spoiler) }
    // A sticker that turned out not to be one that can be shown.
    var unshown by remember(key) { mutableStateOf(false) }
    val file = media.file.ifEmpty { fetched }
    val motion = media.motion?.takeIf { media.size <= FETCHED_UNASKED }
    val available = file.isNotEmpty() || (chats.account(chat.accountId)?.canDownload == true)
    val services = LocalPlatformServices.current
    val name = media.name.ifEmpty { chatKindText(media.kind).ifEmpty { chatText("mediaFile") } }
    val sounds = chats.sounds
    val fetch: suspend () -> String = { chats.download(chat.accountId, messageId, index, media).also { fetched = it } }
    when {
        covered && available -> {
            MediaRow(Icons.Filled.VisibilityOff, chatText("coveredMedia"), "", color, null, onMenu) { covered = false }
        }

        motion != null && available && !unshown -> {
            FetchUnasked(key, file, state, media, fetch)
            StickerMedia(motion, media, file, name, state, color, { unshown = true }, onMenu) {
                chats.scope.launch { fetch() }
            }
        }

        media.isPicture && available && !unshown -> {
            FetchUnasked(key, file, state, media, fetch)
            PictureMedia(media, file, name, state, color, { unshown = media.kind == "sticker" }, onMenu) {
                if (file.isEmpty()) {
                    chats.scope.launch { fetch() }
                } else {
                    onPicture(ChatPicture(file, chatFileName(media, messageId, file), media.mime))
                }
            }
        }

        media.isSound && available && sounds != null && key !in sounds.unplayable -> {
            SoundMedia(sounds, key, media, color, onMenu) { chatFileBytes(file.ifEmpty { fetch() }) }
        }

        else -> {
            val details =
                listOfNotNull(
                    media.durationMs.takeIf { it > 0 }?.let(::chatDuration),
                    media.size.takeIf { it > 0 }?.let(::formatBytes),
                ).joinToString(" · ")
            val service = serviceName(chats.account(chat.accountId)?.service.orEmpty())
            val note =
                when {
                    state?.error?.isNotEmpty() == true -> chatText("downloadFailed")
                    available -> details
                    chats.paused(chat.accountId) -> chatText("pausedMedia")
                    else -> chatText("mediaElsewhere", "service" to service)
                }
            val noApp = tr("mobile.status.noAppForAttachment")
            val blocked = tr("mobile.status.attachmentBlocked")
            MediaRow(fileIconFor(media.name, media.mime), name, note, color, state.takeIf { file.isEmpty() && available } ?: idle.takeIf { file.isEmpty() && available }, onMenu) {
                if (available && state?.busy != true) {
                    chats.scope.launch {
                        val here = file.ifEmpty { fetch() }
                        val bytes = chatFileBytes(here) ?: return@launch
                        val result = withContext(ioDispatcher) { services.openFile(bytes, chatFileName(media, messageId, here), media.mime) }
                        when (result) {
                            AttachmentOpenResult.Opened -> {}

                            AttachmentOpenResult.Unsupported -> {
                                chats.say(noApp)
                            }

                            AttachmentOpenResult.Blocked -> {
                                chats.say(blocked)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Fetches what is shown by itself, once. */
@Composable
private fun FetchUnasked(
    key: String,
    file: String,
    state: ChatDownload?,
    media: ChatMedia,
    fetch: suspend () -> String,
) {
    LaunchedEffect(key, file, state) {
        if (file.isEmpty() && state == null && media.size <= FETCHED_UNASKED) fetch()
    }
}

/** Nothing has been tried yet. */
private val idle = ChatDownload(busy = false)

@Composable
private fun DownloadMark(
    state: ChatDownload,
    color: Color,
) {
    if (state.busy) {
        CircularProgressIndicator(Modifier.size(20.dp), color = color, strokeWidth = 2.dp)
    } else {
        Icon(
            if (state.error.isEmpty()) Icons.Filled.Download else Icons.Filled.ErrorOutline,
            contentDescription = chatText(if (state.error.isEmpty()) "download" else "downloadFailed"),
            tint = color,
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
private fun MediaRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    name: String,
    note: String,
    color: Color,
    download: ChatDownload?,
    onMenu: () -> Unit,
    onClick: () -> Unit,
) {
    Surface(
        color = color.copy(alpha = 0.08f),
        contentColor = color,
        shape = RoundedCornerShape(10.dp),
        modifier = Modifier.padding(vertical = 3.dp).clip(RoundedCornerShape(10.dp)).combinedClickable(onLongClick = onMenu, onClick = onClick),
    ) {
        Row(
            Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(22.dp))
            Column(Modifier.weight(1f, fill = false)) {
                Text(name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (note.isNotEmpty()) Text(note, style = MaterialTheme.typography.bodySmall, color = color.copy(alpha = 0.75f))
            }
            if (download != null) DownloadMark(download, color)
        }
    }
}

@Composable
private fun PictureMedia(
    media: ChatMedia,
    file: String,
    name: String,
    state: ChatDownload?,
    color: Color,
    onFail: () -> Unit,
    onMenu: () -> Unit,
    onClick: () -> Unit,
) {
    var bitmap by remember(file) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(file) {
        if (file.isNotEmpty()) {
            bitmap = loadImageBitmapRef("/media/$file", CHAT_PICTURE_BYTES)
            if (bitmap == null) onFail()
        }
    }
    val image = bitmap
    MediaFrame(media, name, image?.width ?: 4, image?.height ?: 3, onMenu, onClick) {
        if (image != null) {
            Image(image, contentDescription = name, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
        } else {
            NotYetShown(file, state, color)
        }
    }
}

/** A sticker that moves. A tap stops it, or starts it again. */
@Composable
private fun StickerMedia(
    motion: StickerMotion,
    media: ChatMedia,
    file: String,
    name: String,
    state: ChatDownload?,
    color: Color,
    onFail: () -> Unit,
    onMenu: () -> Unit,
    onFetch: () -> Unit,
) {
    val quiet = prefersStill()
    var still by rememberSaveable(file) { mutableStateOf(quiet) }
    MediaFrame(media, name, 1, 1, onMenu, { if (file.isEmpty()) onFetch() else still = !still }) {
        if (file.isEmpty()) {
            NotYetShown(file, state, color)
        } else {
            key(file) { MovingSticker(motion, media, name, still, onFail) { chatFileBytes(file) } }
        }
    }
}

@Composable
private fun NotYetShown(
    file: String,
    state: ChatDownload?,
    color: Color,
) {
    Surface(color = color.copy(alpha = 0.08f), modifier = Modifier.fillMaxSize()) {}
    if (file.isEmpty()) DownloadMark(state ?: idle, color)
}

/** As large as a picture is shown: as its message says, or else as
 *  [imageWidth] and [imageHeight] do. */
@Composable
private fun MediaFrame(
    media: ChatMedia,
    name: String,
    imageWidth: Int,
    imageHeight: Int,
    onMenu: () -> Unit,
    onClick: () -> Unit,
    content: @Composable () -> Unit,
) {
    val box = if (media.kind == "sticker") STICKER_BOX else PICTURE_BOX
    val known = media.width > 0 && media.height > 0
    // Its place is kept from the start, so that nothing moves when it comes.
    val width = if (known) media.width.toFloat() else imageWidth.toFloat()
    val height = if (known) media.height.toFloat() else imageHeight.toFloat()
    val ratio = (width / height).coerceIn(0.4f, 3f)
    Box(
        Modifier
            .padding(vertical = 3.dp)
            .width(minOf(box, box * ratio).dp)
            .aspectRatio(ratio)
            .clip(RoundedCornerShape(10.dp))
            .combinedClickable(onClickLabel = name, onLongClick = onMenu, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        content()
    }
}

/** Plenty for how wide pictures are shown among messages. */
private const val CHAT_PICTURE_BYTES = 1024L * 1024L * 4L

/** What a link in a message leads to. */
@Composable
internal fun LinkCard(
    chats: ChatsState,
    chat: Chat,
    message: ChatMessage,
    preview: ChatLinkPreview,
    color: Color,
    onPicture: (ChatPicture) -> Unit,
    onMenu: () -> Unit,
) {
    if (!safeLink.containsMatchIn(preview.url)) return
    val uriHandler = LocalUriHandler.current
    val host =
        preview.url
            .substringAfter("://")
            .substringBefore('/')
            .substringBefore('?')
            .substringAfterLast('@')
    Surface(
        color = color.copy(alpha = 0.08f),
        contentColor = color,
        shape = RoundedCornerShape(10.dp),
        modifier =
            Modifier
                .padding(vertical = 4.dp)
                .clip(RoundedCornerShape(10.dp))
                .combinedClickable(onLongClick = onMenu, onClick = { runCatching { uriHandler.openUri(preview.url) } }),
    ) {
        Column(Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) {
            // What the site is called can be the sender's word, so where it is comes first.
            Text(
                if (preview.site.isEmpty() || preview.site.equals(host, ignoreCase = true)) host else "$host · ${preview.site}",
                style = MaterialTheme.typography.labelMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (preview.title.isNotEmpty()) {
                Text(
                    preview.title,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (preview.description.isNotEmpty()) {
                Text(preview.description, style = MaterialTheme.typography.bodySmall, maxLines = 3, overflow = TextOverflow.Ellipsis)
            }
            preview.picture?.takeIf { it.isPicture }?.let {
                ChatMediaView(chats, chat, message.id, message.media.size, it, color, onPicture, onMenu)
            }
        }
    }
}

@Composable
internal fun ChatPictureViewer(
    state: MeronMobileState,
    picture: ChatPicture,
    onClose: () -> Unit,
) {
    val ref = "/media/${picture.file}"
    val attachment = MessageAttachment(filename = picture.name, mimeType = picture.mimeType)
    val withBytes: (PlatformServices.(ByteArray) -> Unit) -> Unit = { run ->
        state.scope.launch { loadImageBytes(ref)?.let { state.services.run(it) } }
    }
    ThreadImageGallery(
        images = listOf(ThreadGalleryImage(attachment, ref, picture.name, "")),
        index = 0,
        onIndexChange = {},
        onClose = onClose,
        onSave = {
            withBytes { bytes ->
                saveFile(bytes, picture.name, picture.mimeType) { result ->
                    result.exceptionOrNull()?.let { state.status = it.message.orEmpty() }
                }
            }
        },
        onShare = { withBytes { shareFile(it, picture.name, picture.mimeType) } },
        onCopy = { withBytes { copyImage(it, picture.mimeType, picture.name) } },
        loadImageAttachment = { loadImageBitmapRef(ref) },
    )
}
