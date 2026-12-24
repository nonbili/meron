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
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import jp.nonbili.meron.shared.protocol.Chat
import jp.nonbili.meron.shared.protocol.ChatMember
import jp.nonbili.meron.shared.protocol.ChatMembersParams
import jp.nonbili.meron.shared.protocol.CoreCommands
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private const val SEARCH_DELAY_MS = 300L

/** Somebody on a chat service. [actor] is as `chat.writeTo` takes it. */
internal data class ChatPerson(
    val accountId: String,
    val actor: String,
    val name: String,
    val handle: String = "",
    val avatar: String = "",
)

/** Somebody that was mentioned, wrote or is in a chat, and a way to write to them. */
@Composable
internal fun PersonDialog(
    chats: ChatsState,
    person: ChatPerson,
    onClose: () -> Unit,
) {
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    val account = chats.account(person.accountId)
    val name = person.name.ifEmpty { chatText("unknown") }
    MeronAlertDialog(
        onDismissRequest = onClose,
        title = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                ChatAvatar(name, person.avatar, 40.dp)
                Text(name, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (person.handle.isNotEmpty() && person.handle != name) Text(person.handle)
                ChatProblem(error)
            }
        },
        confirmButton = {
            if (account != null && !account.paused && account.canJoin && canWriteTo(account.service, person.actor)) {
                TextButton(
                    enabled = !busy,
                    onClick = {
                        busy = true
                        error = ""
                        scope.launch {
                            try {
                                chats.writeTo(person)
                                onClose()
                            } catch (failure: CancellationException) {
                                throw failure
                            } catch (failure: Exception) {
                                error = failure.message.orEmpty()
                            } finally {
                                busy = false
                            }
                        }
                    },
                ) { Text(chatText("messagePerson")) }
            }
        },
        dismissButton = { TextButton(onClick = onClose) { Text(chatText("close")) } },
    )
}

/** Who is in a chat. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MembersSheet(
    chats: ChatsState,
    chat: Chat,
    show: (ChatDialog?) -> Unit,
) {
    var typed by remember { mutableStateOf("") }
    var members by remember { mutableStateOf<List<ChatMember>?>(null) }
    // Once the service has said who everybody is, it isn't asked again.
    var complete by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf("") }
    val words = typed.trim()
    LaunchedEffect(words) {
        if (complete) return@LaunchedEffect
        if (words.isNotEmpty()) delay(SEARCH_DELAY_MS)
        try {
            val found = chats.run(CoreCommands.chatMembers, ChatMembersParams(chat.accountId, chat.id, words, all = true))
            members = found.members
            complete = found.complete && words.isEmpty()
            error = ""
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            error = failure.message.orEmpty()
        }
    }
    val shown = members?.filter { it.name.contains(words, ignoreCase = true) || it.handle.contains(words, ignoreCase = true) }
    MeronModalBottomSheet(onDismissRequest = { show(null) }) {
        Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(chatText("members"), style = MaterialTheme.typography.titleMedium)
            SetupField(typed, { typed = it }, chatText("searchMembers"))
            ChatProblem(error)
            when {
                shown == null -> if (error.isEmpty()) Note(chatText("loadingMore"))
                shown.isEmpty() -> Note(chatText("noResults"))
                !complete && words.isEmpty() -> Note(chatText("membersPartial"))
            }
            LazyColumn(Modifier.heightIn(max = 420.dp)) {
                items(shown.orEmpty(), key = { it.actor }) { member ->
                    MemberRow(member) {
                        show(ChatDialog.Person(ChatPerson(chat.accountId, member.actor, member.name, member.handle, member.avatar)))
                    }
                }
            }
        }
    }
}

@Composable
private fun Note(text: String) = Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun MemberRow(
    member: ChatMember,
    onClick: () -> Unit,
) {
    val name = member.name.ifEmpty { chatText("unknown") }
    Row(
        Modifier.fillMaxWidth().clickable(enabled = !member.isSelf, onClick = onClick).padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        ChatAvatar(name, member.avatar, 36.dp)
        Column {
            Text(if (member.isSelf) "$name (${chatText("you")})" else name, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (member.handle.isNotEmpty() && member.handle != member.name) {
                Text(
                    member.handle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
