package jp.nonbili.meron.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import jp.nonbili.meron.shared.protocol.MessageReaction

/** The emoji people reacted with, one chip per emoji, with a count when several did. */
@Composable
internal fun MessageReactions(
    reactions: List<MessageReaction>,
    textColor: Color,
    modifier: Modifier = Modifier,
) {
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
