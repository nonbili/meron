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
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.FormatBold
import androidx.compose.material.icons.filled.FormatItalic
import androidx.compose.material.icons.filled.FormatQuote
import androidx.compose.material.icons.filled.FormatStrikethrough
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Mic
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.HorizontalDivider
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
import androidx.compose.ui.graphics.vector.ImageVector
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
import kotlin.io.encoding.Base64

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
    val voice = voiceMessageInput(state, timeline)
    voice?.let { VoiceNoteEffects(it) }
    val recording = voice?.notes?.recording == true
    val submit = {
        if (draft.ready && !recording) {
            notice.stop()
            // Goes on when the chat is left meanwhile.
            chats.scope.launch { timeline.submit() }
        }
    }
    Column(Modifier.fillMaxWidth()) {
        MentionSuggestions(chats, chat, draft)
        // As mail's reply card: the text, and the controls on a line under it.
        ChatFooterCard {
            Column(Modifier.padding(4.dp)) {
                about?.let { AboutMessage(it, editing = draft.editing != null) { if (draft.editing != null) draft.editing = null else draft.reply = null } }
                if (draft.editing == null) DraftFiles(draft)
                ComposerField(
                    state = state,
                    draft = draft,
                    onTyped = { if (draft.editing == null) notice.typed(it) },
                    onSubmit = submit,
                    modifier = Modifier.fillMaxWidth().focusRequester(focus),
                )
                Row(
                    Modifier.fillMaxWidth().padding(start = 2.dp, end = 4.dp, bottom = 2.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (voice != null && recording) {
                        VoiceNoteStrip(voice.notes, Modifier.weight(1f)) {
                            // It is in the draft once this returns, and stays there if it can't go.
                            voice.notes.finish()
                            chats.scope.launch { timeline.submitVoice() }
                        }
                    } else {
                        Box(Modifier.weight(1f)) {
                            ComposerMenu(
                                attach = chat.canSendFiles && draft.editing == null,
                                formats = draft.editing?.canRetype != false,
                                blocks = chats.account(chat.accountId)?.canQuote == true,
                                enabled = !draft.sending,
                                onAttach = { attachFiles(state, draft) },
                                onPick = { look ->
                                    draft.write(formatChat(draft.shown, look))
                                    focus.requestFocus()
                                },
                            )
                        }
                        if (voice != null && chat.canSendFiles && draft.isEmpty) {
                            FilledIconButton(
                                onClick = {
                                    // Or it would be heard in the message.
                                    chats.sounds?.pause()
                                    voice.start()
                                },
                                enabled = !draft.sending,
                                modifier = Modifier.size(40.dp),
                            ) {
                                Icon(Icons.Filled.Mic, contentDescription = chatText("recordVoice"), modifier = Modifier.size(20.dp))
                            }
                        } else {
                            FilledIconButton(onClick = submit, enabled = draft.ready, modifier = Modifier.size(40.dp)) {
                                if (draft.editing != null) {
                                    Icon(Icons.Filled.Check, contentDescription = chatText("save"), modifier = Modifier.size(20.dp))
                                } else {
                                    Icon(Icons.AutoMirrored.Filled.Send, contentDescription = chatText("send"), modifier = Modifier.size(20.dp))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Recording a voice message, or null without a microphone. One that isn't sent
 *  waits among the draft's files, as when the chat is left meanwhile. */
private fun voiceMessageInput(
    state: MeronMobileState,
    timeline: ChatTimeline,
): VoiceNoteInput? {
    val notes = state.voiceNotes ?: return null
    val draft = timeline.draft
    val ref = timeline.ref
    return VoiceNoteInput(
        notes,
        target = "${ref.accountId}:${ref.id}#${timeline.thread}",
        onRecorded = { note ->
            draft.files +=
                ChatDraftFile(note.displayName, note.mimeType, Base64.Default.decode(note.dataBase64), voice = true, durationMs = notes.elapsedMs)
        },
    )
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
            Box(Modifier.padding(start = 14.dp, end = 14.dp, top = 12.dp, bottom = 4.dp)) {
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
                        if (file.voice) "${chatText("mediaVoice")} · ${chatDuration(file.durationMs)}" else "${file.name} · ${formatBytes(file.bytes.size.toLong())}",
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

private fun attachFiles(
    state: MeronMobileState,
    draft: ChatDraft,
) {
    state.services.pickFiles(listOf("*/*")) { picked ->
        state.scope.launch {
            picked.forEach { file ->
                val image =
                    if (file.mimeType.startsWith("image/")) {
                        withContext(ioDispatcher) { decodeImageBitmap(file.bytes) }
                    } else {
                        null
                    }
                draft.files += ChatDraftFile(file.name, file.mimeType, file.bytes, image?.width ?: 0, image?.height ?: 0)
            }
        }
    }
}

/** The + of the composer: attach files, or give what is selected a look. */
@Composable
private fun ComposerMenu(
    attach: Boolean,
    /** Whether the text can have looks. */
    formats: Boolean,
    /** Whether there are links and quotes here. */
    blocks: Boolean,
    enabled: Boolean,
    onAttach: () -> Unit,
    onPick: (ChatLook) -> Unit,
) {
    if (!attach && !formats) return
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }, enabled = enabled) {
            Icon(Icons.Filled.Add, contentDescription = tr("chat.moreActions"))
        }
        MeronDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            if (attach) {
                DropdownMenuItem(
                    text = { Text(chatText("attach")) },
                    leadingIcon = { Icon(Icons.Filled.AttachFile, contentDescription = null) },
                    onClick = {
                        open = false
                        onAttach()
                    },
                )
            }
            if (attach && formats) HorizontalDivider()
            if (formats) {
                ChatLook.entries.filter { blocks || (it != ChatLook.Link && it != ChatLook.Quote) }.forEach { look ->
                    DropdownMenuItem(
                        text = { Text(chatText(look.key)) },
                        leadingIcon = { Icon(look.icon, contentDescription = null) },
                        onClick = {
                            open = false
                            onPick(look)
                        },
                    )
                }
            }
        }
    }
}

private val ChatLook.icon: ImageVector
    get() =
        when (this) {
            ChatLook.Bold -> Icons.Filled.FormatBold
            ChatLook.Italic -> Icons.Filled.FormatItalic
            ChatLook.Strikethrough -> Icons.Filled.FormatStrikethrough
            ChatLook.Code -> Icons.Filled.Code
            ChatLook.Spoiler -> Icons.Filled.VisibilityOff
            ChatLook.Link -> Icons.Filled.Link
            ChatLook.Quote -> Icons.Filled.FormatQuote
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
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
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
