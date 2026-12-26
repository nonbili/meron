package jp.nonbili.meron.ui

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Forward
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Done
import androidx.compose.material.icons.filled.DoneAll
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.Forum
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatMessageParams
import jp.nonbili.meron.shared.protocol.ChatQuote
import jp.nonbili.meron.shared.protocol.ChatReactParams
import jp.nonbili.meron.shared.protocol.CoreCommands
import kotlinx.coroutines.launch

/** A message, or a line about something that happened. */
@Composable
internal fun ChatBubble(
    state: MeronMobileState,
    timeline: ChatTimeline,
    chat: Chat,
    message: ChatMessage,
    /** Whether it starts a run of messages from one sender. */
    startsTurn: Boolean,
    highlighted: Boolean,
    onDialog: (ChatDialog) -> Unit,
    onPicture: (ChatPicture) -> Unit,
    onShow: (Long) -> Unit,
) {
    val chats = state.chats
    val sender = if (message.outgoing) chatText("you") else message.senderName.ifEmpty { chatText("unknown") }
    val notice = message.notice
    if (notice != null) {
        Box(Modifier.fillMaxWidth().padding(horizontal = 32.dp, vertical = 8.dp), contentAlignment = Alignment.Center) {
            // It may be on a wallpaper.
            Surface(shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                Text(
                    chatNoticeText(notice, sender),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                )
            }
        }
        return
    }
    var menu by remember { mutableStateOf(false) }
    var allEmoji by remember { mutableStateOf(false) }
    val showsSender = !message.outgoing && chat.kind == "group"
    val service = chats.account(chat.accountId)?.service.orEmpty()
    Row(Modifier.fillMaxWidth().padding(top = if (startsTurn) 10.dp else 2.dp)) {
        if (showsSender) {
            Box(Modifier.width(36.dp)) { if (startsTurn) ChatAvatar(sender, message.senderAvatar, 28.dp) }
        }
        Column(
            Modifier.weight(1f).padding(start = if (message.outgoing) 48.dp else 0.dp, end = if (message.outgoing) 0.dp else 40.dp),
            horizontalAlignment = if (message.outgoing) Alignment.End else Alignment.Start,
        ) {
            if (showsSender && startsTurn) {
                Text(
                    sender,
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier =
                        Modifier
                            .clickable(enabled = canWriteTo(service, message.senderId)) {
                                val person = ChatPerson(chat.accountId, message.senderId, sender, avatar = message.senderAvatar)
                                onDialog(ChatDialog.Person(person))
                            }.padding(start = 12.dp, bottom = 2.dp),
                )
            }
            BubbleBody(chats, chat, message, highlighted, onDialog, onPicture, onMenu = { menu = true }, onQuote = { quote ->
                if (quote.chatId == chat.id) onShow(quote.messageId) else chats.open(ChatRef(chat.accountId, quote.chatId), quote.messageId)
            })
            BubbleFooter(chats, timeline, chat, message)
        }
    }
    if (menu) {
        MessageSheet(state, timeline, chat, message, onDialog, onMoreEmoji = { allEmoji = true }) { menu = false }
    }
    if (allEmoji) {
        EmojiPickerSheet(
            state = state,
            mine = message.reactions.filter { it.mine }.map { it.key },
            byMail = false,
            onDismiss = { allEmoji = false },
            onPick = { state.chats.react(chat, message, it, added = true) },
        )
    }
}

@Composable
private fun BubbleBody(
    chats: ChatsState,
    chat: Chat,
    message: ChatMessage,
    highlighted: Boolean,
    onDialog: (ChatDialog) -> Unit,
    onPicture: (ChatPicture) -> Unit,
    onMenu: () -> Unit,
    onQuote: (ChatQuote) -> Unit,
) {
    val colors = LocalChatColors.current
    val text = if (message.outgoing) colors.bubbleOutText else colors.bubbleInText
    val shape = RoundedCornerShape(18.dp)
    val service = chats.account(chat.accountId)?.service.orEmpty()
    Surface(
        shape = shape,
        color = if (message.outgoing) colors.bubbleOut else colors.bubbleIn,
        contentColor = text,
        modifier =
            Modifier
                .shadow(3.dp, shape, clip = false)
                .then(if (highlighted) Modifier.border(2.dp, MaterialTheme.colorScheme.primary, shape) else Modifier)
                .clip(shape)
                .combinedClickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onLongClickLabel = chatText("more"),
                    onLongClick = onMenu,
                    onClick = {},
                ),
    ) {
        Column(Modifier.width(IntrinsicSize.Max).padding(horizontal = 12.dp, vertical = 7.dp)) {
            if (message.forwarded) {
                val from = message.forwardedFrom
                AsideText(if (from.isEmpty()) chatText("forwarded") else chatText("forwardedFrom", "name" to from))
            }
            message.replyTo?.let { Quote(it, text) { onQuote(it) } }
            message.media.forEachIndexed { index, media ->
                ChatMediaView(chats, chat, message.id, index, media, text, onPicture, onMenu)
            }
            if (message.unsupported.isNotEmpty()) {
                val kind = chatKindText(message.unsupported)
                val note = chatText("unsupported", "service" to serviceName(service))
                AsideText(if (kind.isEmpty()) note else "$kind. $note")
            }
            if (message.state == "undecryptable") AsideText(chatText("undecryptable"))
            if (message.runs.isNotEmpty()) {
                ChatRunsText(message, service, text) { actor, name ->
                    onDialog(ChatDialog.Person(ChatPerson(chat.accountId, actor, name)))
                }
            }
            message.preview?.let { LinkCard(chats, chat, message, it, text, onPicture, onMenu) }
            BubbleTime(message, text)
        }
    }
}

@Composable
private fun AsideText(text: String) = Text(text, style = MaterialTheme.typography.bodySmall, fontStyle = FontStyle.Italic)

@Composable
private fun BubbleTime(
    message: ChatMessage,
    color: Color,
) {
    val faint = color.copy(alpha = 0.7f)
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.End),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (message.edited) Text(chatText("edited"), fontSize = 11.sp, lineHeight = 14.sp, color = faint)
        Text(formatDate(message.date, DateStyle.Time), fontSize = 11.sp, lineHeight = 14.sp, color = faint)
        if (message.outgoing) {
            val (icon, key) =
                when {
                    message.state == "pending" -> Icons.Filled.Schedule to "pending"
                    message.state == "failed" || message.state == "uncertain" -> Icons.Filled.ErrorOutline to message.state
                    message.seen -> Icons.Filled.DoneAll to "seen"
                    else -> Icons.Filled.Done to "sent"
                }
            Icon(icon, contentDescription = chatText(key), tint = if (message.seen) color else faint, modifier = Modifier.size(14.dp))
        }
    }
}

@Composable
private fun Quote(
    quote: ChatQuote,
    color: Color,
    onClick: () -> Unit,
) {
    Row(
        Modifier
            .height(IntrinsicSize.Min)
            .clip(RoundedCornerShape(6.dp))
            .clickable(enabled = quote.messageId != 0L, onClick = onClick)
            .padding(bottom = 4.dp),
    ) {
        Surface(color = color.copy(alpha = 0.5f), modifier = Modifier.width(3.dp).fillMaxHeight()) {}
        Column(Modifier.padding(start = 8.dp)) {
            if (quote.messageId == 0L) {
                AsideText(chatText("goneQuote"))
            } else {
                Text(
                    if (quote.outgoing) chatText("you") else quote.senderName.ifEmpty { chatText("unknown") },
                    style = MaterialTheme.typography.labelMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    quote.text.replace('\n', ' '),
                    style = MaterialTheme.typography.bodySmall,
                    color = color.copy(alpha = 0.8f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/** What goes under a message: its thread, its reactions, and what to do about
 *  one that wasn't sent. */
@Composable
private fun BubbleFooter(
    chats: ChatsState,
    timeline: ChatTimeline,
    chat: Chat,
    message: ChatMessage,
) {
    if (timeline.thread.isEmpty() && message.thread.isNotEmpty() && (message.inThread || message.replies > 0)) {
        TextButton(onClick = { chats.open(timeline.ref, within = message) }) {
            Icon(Icons.Filled.Forum, contentDescription = null, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text(if (message.inThread) chatText("inThread") else chatText("replies", "count" to message.replies))
        }
    }
    if (message.reactions.isNotEmpty()) {
        FlowRow(
            Modifier.padding(top = 3.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            message.reactions.forEach { reaction ->
                // Not a Surface that can be clicked, which keeps room around it.
                Surface(
                    shape = CircleShape,
                    color = if (reaction.mine) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier =
                        Modifier
                            .clip(CircleShape)
                            .clickable(enabled = chat.canReact) { chats.react(chat, message, reaction.key, !reaction.mine) }
                            .semantics { selected = reaction.mine },
                ) {
                    Text(
                        if (reaction.count > 1) "${reaction.key} ${reaction.count}" else reaction.key,
                        fontSize = 14.sp,
                        lineHeight = 18.sp,
                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                    )
                }
            }
        }
    }
    if (message.stuck) {
        val reason = chatText(message.state)
        Text(
            if (message.error.isEmpty()) reason else "$reason: ${message.error}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.error,
        )
        val params = ChatMessageParams(chat.accountId, message.id)
        Row {
            if (!chats.paused(chat.accountId)) {
                TextButton(onClick = { chats.scope.launch { chats.command(CoreCommands.chatResend, params) } }) {
                    Text(chatText("resend"))
                }
            }
            TextButton(onClick = { chats.scope.launch { chats.command(CoreCommands.chatDiscard, params) } }) {
                Text(chatText("discard"))
            }
        }
    }
}

private val ChatMessage.stuck get() = state == "failed" || state == "uncertain"

private fun ChatsState.react(
    chat: Chat,
    message: ChatMessage,
    key: String,
    added: Boolean,
) {
    scope.launch { command(CoreCommands.chatReact, ChatReactParams(chat.accountId, message.id, key, added)) }
}

/** What can be done with a message. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun MessageSheet(
    state: MeronMobileState,
    timeline: ChatTimeline,
    chat: Chat,
    message: ChatMessage,
    onDialog: (ChatDialog) -> Unit,
    /** Shows every emoji to react with. */
    onMoreEmoji: () -> Unit,
    onDismiss: () -> Unit,
) {
    val chats = state.chats
    val sent = message.state == "ok"
    val words = message.words
    val draft = timeline.draft
    val action: @Composable (ImageVector, String, Boolean, () -> Unit) -> Unit = { icon, label, danger, run ->
        val color = if (danger) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
        ListItem(
            headlineContent = { Text(label, color = color) },
            leadingContent = { Icon(icon, contentDescription = null, tint = color) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier =
                Modifier.clickable {
                    onDismiss()
                    run()
                },
        )
    }
    MeronModalBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(bottom = 16.dp)) {
            if (chat.canReact && sent) {
                ReactionChoices(
                    message,
                    onMore = {
                        onDismiss()
                        onMoreEmoji()
                    },
                ) { key, added ->
                    onDismiss()
                    chats.react(chat, message, key, added)
                }
            }
            if (chat.canSend && chat.canReply && sent) {
                action(Icons.AutoMirrored.Filled.Reply, chatText("reply"), false) {
                    draft.editing = null
                    draft.reply = message
                }
            }
            if (chat.canSend && sent && timeline.thread.isEmpty() && message.thread.isNotEmpty()) {
                action(Icons.Filled.Forum, chatText("replyInThread"), false) { chats.open(timeline.ref, within = message) }
            }
            if (message.canForward && !chats.paused(chat.accountId)) {
                action(Icons.AutoMirrored.Filled.Forward, chatText("forward"), false) { onDialog(ChatDialog.Forward(chat, message)) }
            }
            if (words.isNotEmpty()) {
                action(Icons.Filled.ContentCopy, chatText("copy"), false) { state.services.copyText("", words) }
            }
            val canDownload = chats.account(chat.accountId)?.canDownload == true
            message.media.forEachIndexed { index, media ->
                if (media.file.isNotEmpty() || canDownload) {
                    action(Icons.Filled.Save, chatText("saveFile"), false) { state.saveChatMedia(chat, message.id, index, media) }
                }
            }
            val inTime = { until: Long? -> until == null || currentTimeMillis() < until }
            if (chat.canEdit && inTime(message.editUntil) && message.outgoing && !message.forwarded && sent && words.isNotEmpty()) {
                action(Icons.Filled.Edit, chatText("edit"), false) { draft.editing = message }
            }
            if (sent && chat.canDeleteForMe) {
                action(Icons.Filled.Delete, chatText("deleteForMe"), true) { onDialog(ChatDialog.Delete(chat, message, forEveryone = false)) }
            }
            if (sent && if (message.outgoing) chat.canDelete && inTime(message.deleteUntil) else chat.canDeleteOthers) {
                action(Icons.Filled.Delete, chatText("deleteForEveryone"), true) {
                    onDialog(ChatDialog.Delete(chat, message, forEveryone = true))
                }
            }
        }
    }
}

@Composable
private fun ReactionChoices(
    message: ChatMessage,
    onMore: () -> Unit,
    onPick: (String, Boolean) -> Unit,
) {
    val mine = message.reactions.filter { it.mine }.map { it.key }
    val react = chatText("react")
    // As wide as there is room for: a small phone fits no nine of full size.
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp)) {
        ReactionEmoji.forEach { emoji ->
            Surface(
                onClick = { onPick(emoji, emoji !in mine) },
                shape = CircleShape,
                color = if (emoji in mine) MaterialTheme.colorScheme.primaryContainer else Color.Transparent,
                modifier =
                    Modifier.weight(1f).height(48.dp).semantics {
                        contentDescription = "$react $emoji"
                        selected = emoji in mine
                    },
            ) {
                Box(contentAlignment = Alignment.Center) { Text(emoji, fontSize = 24.sp, fontWeight = FontWeight.Normal) }
            }
        }
        IconButton(onClick = onMore, modifier = Modifier.weight(1f).height(48.dp)) {
            Icon(Icons.Filled.Add, contentDescription = tr("chat.emoji.more"), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
