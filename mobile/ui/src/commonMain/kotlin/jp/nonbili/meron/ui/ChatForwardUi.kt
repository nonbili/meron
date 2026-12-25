package jp.nonbili.meron.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatForwardParams
import jp.nonbili.meron.shared.protocol.ChatListParams
import jp.nonbili.meron.shared.protocol.ChatMessage
import jp.nonbili.meron.shared.protocol.CoreCommands
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** The chats that a message can go on to, archived ones last. */
internal suspend fun ChatsState.forwardTargets(message: ChatMessage): List<Chat> =
    listOf(false, true)
        .flatMap { run(CoreCommands.chatList, ChatListParams(archived = it)).chats }
        .filter { chat ->
            chat.canSend &&
                (chat.canSendFiles || message.media.isEmpty()) &&
                !chat.invited &&
                !chat.request &&
                !paused(chat.accountId)
        }

/** Send a message on to another chat, and say so. */
internal suspend fun ChatsState.forward(
    from: Chat,
    message: ChatMessage,
    to: Chat,
    title: String,
) {
    if (command(CoreCommands.chatForward, ChatForwardParams(from.accountId, message.id, to.accountId, to.id))) {
        say(words("forwardedTo", mapOf("name" to title)))
    }
}

/** Pick the chat that a message goes on to. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ForwardSheet(
    chats: ChatsState,
    from: Chat,
    message: ChatMessage,
    onClose: () -> Unit,
) {
    var typed by remember { mutableStateOf("") }
    var found by remember { mutableStateOf<List<Chat>?>(null) }
    var error by remember { mutableStateOf("") }
    LaunchedEffect(Unit) {
        try {
            found = chats.forwardTargets(message)
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            error = failure.message.orEmpty()
        }
    }
    val shown = found?.map { it to chats.titleOf(it) }?.filter { it.second.contains(typed.trim(), ignoreCase = true) }
    MeronModalBottomSheet(onDismissRequest = onClose) {
        Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(chatText("forwardTo"), style = MaterialTheme.typography.titleMedium)
            SetupField(typed, { typed = it }, chatText("searchForward"))
            ChatProblem(error)
            if (error.isEmpty() && shown.isNullOrEmpty()) {
                Text(
                    chatText(if (shown == null) "loadingMore" else "noResults"),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            LazyColumn(Modifier.heightIn(max = 420.dp)) {
                items(shown.orEmpty(), key = { (chat, _) -> "${chat.accountId}:${chat.id}" }) { (chat, title) ->
                    TargetRow(chats, chat, title) {
                        onClose()
                        // Goes on without the sheet: a file may have to be fetched first.
                        chats.scope.launch { chats.forward(from, message, chat, title) }
                    }
                }
            }
        }
    }
}

@Composable
private fun TargetRow(
    chats: ChatsState,
    chat: Chat,
    title: String,
    onClick: () -> Unit,
) {
    val account = chats.account(chat.accountId)?.takeIf { chats.accounts.size > 1 }
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ChatAvatar(chat, chats.account(chat.accountId)?.service.orEmpty(), title, 36.dp)
        Column {
            Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (account != null) {
                Text(
                    "${account.name} (${serviceName(account.service)})",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
