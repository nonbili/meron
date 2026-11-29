package jp.nonbili.meron.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.text.contextmenu.builder.item
import androidx.compose.foundation.text.contextmenu.modifier.appendTextContextMenuComponents
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.text.selection.rememberSelectionState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier

private object QuoteInReplyKey

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal actual fun QuotableSelectionContainer(
    onQuote: ((String) -> Unit)?,
    content: @Composable () -> Unit,
) {
    if (onQuote == null) {
        SelectionContainer(content = content)
        return
    }
    val selection = rememberSelectionState()
    val latestOnQuote = rememberUpdatedState(onQuote)
    val label = tr("chat.actions.quoteInReply")
    SelectionContainer(
        state = selection,
        modifier =
            Modifier.appendTextContextMenuComponents {
                if (selection.selectedTexts.any { it.text.isNotBlank() }) {
                    item(key = QuoteInReplyKey, label = label) {
                        val text = selection.selectedTexts.joinToString("\n") { it.text }
                        close()
                        selection.clear()
                        if (text.isNotBlank()) latestOnQuote.value(text)
                    }
                }
            },
        content = content,
    )
}
