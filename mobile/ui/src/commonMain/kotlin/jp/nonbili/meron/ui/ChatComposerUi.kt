package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Reply
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.TextFormat
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.InputChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatMember
import jp.nonbili.meron.shared.protocol.ChatMembersParams
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.ChatTypingParams
import jp.nonbili.meron.shared.protocol.CoreCommands
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** How often to say again that the user is typing. */
private const val AGAIN_AFTER_MS = 4_000L

/** Without anything typed for this long, it is over. */
private const val IDLE_MS = 5_000L
private const val MENTION_DELAY_MS = 60L

/** Tells the others in a chat while the user is writing. */
private class TypingNotice(
    private val chats: ChatsState,
    private val chat: ChatRef,
) {
    private var told = 0L
    private var idle: Job? = null

    private fun tell(typing: Boolean) {
        // Nothing depends on whether they hear of it.
        chats.scope.launch { runCatching { chats.run(CoreCommands.chatTyping, ChatTypingParams(chat.accountId, chat.id, typing)) } }
    }

    fun stop() {
        idle?.cancel()
        if (told != 0L) tell(false)
        told = 0
    }

    fun typed(text: String) {
        if (text.isBlank()) return stop()
        idle?.cancel()
        idle =
            chats.scope.launch {
                delay(IDLE_MS)
                stop()
            }
        val now = currentTimeMillis()
        if (now - told < AGAIN_AFTER_MS) return
        told = now
        tell(true)
    }
}

@Composable
internal fun ChatComposer(
    state: MeronMobileState,
    timeline: ChatTimeline,
    chat: Chat,
) {
    val chats = state.chats
    val draft = timeline.draft
    val focus = remember { FocusRequester() }
    val notice = remember(timeline) { TypingNotice(chats, timeline.ref) }
    DisposableEffect(notice) { onDispose { notice.stop() } }
    val about = draft.editing ?: draft.reply
    LaunchedEffect(about) { if (about != null) focus.requestFocus() }
    val submit = {
        if (draft.ready) {
            notice.stop()
            // Goes on when the chat is left meanwhile.
            chats.scope.launch { timeline.submit() }
        }
    }
    Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp)) {
        MentionSuggestions(chats, chat, draft)
        Surface(shape = RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
            Column {
                about?.let { AboutMessage(it, editing = draft.editing != null) { if (draft.editing != null) draft.editing = null else draft.reply = null } }
                if (draft.editing == null) DraftFiles(draft)
                Row(Modifier.padding(4.dp), verticalAlignment = Alignment.Bottom) {
                    if (chat.canSendFiles && draft.editing == null) AttachButton(state, draft)
                    if (draft.editing?.canRetype != false) {
                        FormatButton(blocks = chats.account(chat.accountId)?.canQuote == true) { look ->
                            draft.write(formatChat(draft.shown, look))
                            focus.requestFocus()
                        }
                    }
                    ComposerField(
                        state = state,
                        draft = draft,
                        onTyped = { if (draft.editing == null) notice.typed(it) },
                        onSubmit = submit,
                        modifier = Modifier.weight(1f).focusRequester(focus),
                    )
                    FilledIconButton(onClick = submit, enabled = draft.ready) {
                        if (draft.editing != null) {
                            Icon(Icons.Filled.Check, contentDescription = chatText("save"))
                        } else {
                            Icon(Icons.AutoMirrored.Filled.Send, contentDescription = chatText("send"))
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ComposerField(
    state: MeronMobileState,
    draft: ChatDraft,
    onTyped: (String) -> Unit,
    onSubmit: () -> Unit,
    modifier: Modifier,
) {
    val style = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface)
    BasicTextField(
        value = draft.shown,
        onValueChange = {
            val changed = it.text != draft.shown.text
            draft.write(it)
            if (changed) onTyped(it.text)
        },
        textStyle = style,
        cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
        maxLines = 6,
        modifier =
            modifier.onPreviewKeyEvent { event ->
                shouldSendFromEditor(event, state.sendShortcutMode).also { if (it) onSubmit() }
            },
        decorationBox = { field ->
            Box(Modifier.heightIn(min = 48.dp).padding(horizontal = 8.dp, vertical = 12.dp), contentAlignment = Alignment.CenterStart) {
                if (draft.shown.text.isEmpty()) {
                    Text(chatText("placeholder"), style = style, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                }
                field()
            }
        },
    )
}

/** The message being answered or changed. */
@Composable
private fun AboutMessage(
    message: ChatMessage,
    editing: Boolean,
    onCancel: () -> Unit,
) {
    Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 4.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(
            if (editing) Icons.Filled.Edit else Icons.AutoMirrored.Filled.Reply,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.primary,
            modifier = Modifier.size(18.dp),
        )
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            val name = if (message.outgoing) chatText("you") else message.senderName.ifEmpty { chatText("unknown") }
            Text(
                if (editing) chatText("editing") else chatText("replyingTo", "name" to name),
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                message.maskedWords.replace('\n', ' '),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        IconButton(onClick = onCancel) { Icon(Icons.Filled.Close, contentDescription = chatText("cancel"), modifier = Modifier.size(20.dp)) }
    }
}

@Composable
private fun DraftFiles(draft: ChatDraft) {
    if (draft.files.isEmpty()) return
    LazyRow(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        items(draft.files) { file ->
            val remove = { if (!draft.sending) draft.files -= file }
            InputChip(
                selected = false,
                onClick = remove,
                label = {
                    Text(
                        "${file.name} · ${formatBytes(file.bytes.size.toLong())}",
                        maxLines = 1,
                        overflow = TextOverflow.MiddleEllipsis,
                        modifier = Modifier.widthIn(max = 200.dp),
                    )
                },
                leadingIcon = { Icon(fileIconFor(file.name, file.mimeType), contentDescription = null, modifier = Modifier.size(18.dp)) },
                trailingIcon = {
                    Icon(
                        Icons.Filled.Close,
                        contentDescription = tr("composer.actions.removeAttachment"),
                        modifier = Modifier.size(18.dp),
                    )
                },
            )
        }
    }
}

@Composable
private fun AttachButton(
    state: MeronMobileState,
    draft: ChatDraft,
) {
    IconButton(
        enabled = !draft.sending,
        onClick = {
            state.services.pickFile(listOf("*/*")) { picked ->
                if (picked == null) return@pickFile
                state.scope.launch {
                    val image =
                        if (picked.mimeType.startsWith("image/")) {
                            withContext(ioDispatcher) { decodeImageBitmap(picked.bytes) }
                        } else {
                            null
                        }
                    draft.files += ChatDraftFile(picked.name, picked.mimeType, picked.bytes, image?.width ?: 0, image?.height ?: 0)
                }
            }
        },
    ) {
        Icon(Icons.Filled.AttachFile, contentDescription = chatText("attach"))
    }
}

@Composable
private fun FormatButton(
    /** Whether there are links and quotes here. */
    blocks: Boolean,
    onPick: (ChatLook) -> Unit,
) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Filled.TextFormat, contentDescription = chatText("format")) }
        MeronDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            ChatLook.entries.filter { blocks || (it != ChatLook.Link && it != ChatLook.Quote) }.forEach { look ->
                DropdownMenuItem(
                    text = { Text(chatText(look.key)) },
                    onClick = {
                        open = false
                        onPick(look)
                    },
                )
            }
        }
    }
}

/** Whom to mention, while an `@` is being typed. */
@Composable
private fun MentionSuggestions(
    chats: ChatsState,
    chat: Chat,
    draft: ChatDraft,
) {
    val typed = if (chat.kind == "direct") null else mentionAt(draft.shown)
    var members by remember { mutableStateOf(emptyList<ChatMember>()) }
    LaunchedEffect(typed) {
        if (typed == null) {
            members = emptyList()
            return@LaunchedEffect
        }
        delay(MENTION_DELAY_MS)
        members =
            try {
                chats.run(CoreCommands.chatMembers, ChatMembersParams(chat.accountId, chat.id, typed.second)).members
            } catch (error: CancellationException) {
                throw error
            } catch (_: Exception) {
                // Without them there is nothing to suggest, which is no trouble.
                emptyList()
            }
    }
    if (typed == null || members.isEmpty()) return
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth().padding(bottom = 6.dp),
    ) {
        Column(Modifier.heightIn(max = 220.dp).verticalScroll(rememberScrollState())) {
            members.forEach { member ->
                Row(
                    Modifier.fillMaxWidth().clickable { draft.mention(member, typed.first) }.padding(horizontal = 16.dp, vertical = 10.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        member.name,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (member.handle.isNotEmpty() && member.handle != member.name) {
                        Text(
                            if (member.handle.startsWith("@")) member.handle else "@${member.handle}",
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}
