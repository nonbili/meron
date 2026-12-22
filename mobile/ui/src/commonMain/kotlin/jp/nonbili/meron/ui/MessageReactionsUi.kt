package jp.nonbili.meron.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.protocol.MessageReaction

/** The emoji offered, the desktop's (`REACTION_EMOJI`). */
internal val ReactionEmoji = listOf("👍", "❤️", "😂", "🎉", "😮", "😢", "🙏", "👀")

/** Reacts to a message; null where that can't be done. */
internal val LocalReactToMessage = staticCompositionLocalOf<((MessageBody, String) -> Unit)?> { null }

/** Offers every emoji to react to a message with; null where that can't be done. */
internal val LocalShowEmojiPicker = staticCompositionLocalOf<((MessageBody) -> Unit)?> { null }

/** The user's reactions by message id (see [MeronMobileState.ownReactions]). */
internal val LocalOwnReactions = compositionLocalOf<Map<String, List<String>>> { emptyMap() }

/** Every reaction to show on a message: those the core knows, and the user's
 *  [own] not among them yet. */
internal fun shownReactions(
    message: MessageBody,
    own: Map<String, List<String>>,
): List<MessageReaction> {
    val known = message.reactions.filter { it.outgoing }.map { it.emoji }
    return message.reactions +
        own[message.id].orEmpty().filter { it !in known }.map { MessageReaction(emoji = it, fromName = "", fromAddr = "", outgoing = true) }
}

/** The usual emoji to react to a message with, at the top of its menu. */
@Composable
internal fun ReactionPicker(
    message: MessageBody,
    // Shows every emoji.
    onMore: () -> Unit,
    onPick: (String) -> Unit,
) {
    val mine = shownReactions(message, LocalOwnReactions.current).filter { it.outgoing }.map { it.emoji }
    val more = tr("chat.emoji.more")
    Column(Modifier.width(REACTION_CELL * REACTIONS_PER_ROW + 16.dp).padding(horizontal = 8.dp)) {
        FlowRow(maxItemsInEachRow = REACTIONS_PER_ROW) {
            ReactionEmoji.forEach { EmojiCell(it, it, it in mine, onPick) }
            Box(
                contentAlignment = Alignment.Center,
                modifier =
                    Modifier
                        .size(REACTION_CELL)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClick = onMore)
                        .semantics { contentDescription = more },
            ) {
                Icon(Icons.Filled.Add, contentDescription = null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        ReactionNote(Modifier.padding(4.dp))
    }
}

/** An emoji to react with, called [name] by screen readers. */
@Composable
internal fun EmojiCell(
    emoji: String,
    name: String,
    reacted: Boolean,
    onPick: (String) -> Unit,
) {
    val label = tr("chat.actions.react")
    Box(
        contentAlignment = Alignment.Center,
        modifier =
            Modifier
                .size(REACTION_CELL)
                .clip(CircleShape)
                .clickable(enabled = !reacted, role = Role.Button) { onPick(emoji) }
                // Keeps two reacted with side by side apart.
                .padding(2.dp)
                .background(if (reacted) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent, CircleShape)
                .semantics {
                    contentDescription = "$label $name"
                    selected = reacted
                },
    ) {
        Text(emoji, fontSize = 22.sp, modifier = Modifier.clearAndSetSemantics {})
    }
}

/** People whose mail app doesn't know reactions get a message for each. */
@Composable
internal fun ReactionNote(modifier: Modifier = Modifier) {
    Text(
        tr("chat.reactNote"),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

internal val REACTION_CELL = 48.dp
private const val REACTIONS_PER_ROW = 5

/** The emoji people reacted with, one chip per emoji, with a count when several did. */
@Composable
internal fun MessageReactions(
    message: MessageBody,
    textColor: Color,
    modifier: Modifier = Modifier,
) {
    val reactions = shownReactions(message, LocalOwnReactions.current)
    if (reactions.isEmpty()) return
    val you = tr("chat.you")
    FlowRow(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        reactions.groupBy { it.emoji }.forEach { (emoji, group) ->
            val names = group.joinToString { if (it.outgoing) you else it.fromName.ifBlank { it.fromAddr } }
            Surface(
                shape = RoundedCornerShape(50),
                color = textColor.copy(alpha = 0.08f),
                modifier = Modifier.clearAndSetSemantics { contentDescription = "$emoji $names" },
            ) {
                Text(
                    if (group.size > 1) "$emoji ${group.size}" else emoji,
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                    color = textColor,
                    fontSize = 14.sp,
                )
            }
        }
    }
}
