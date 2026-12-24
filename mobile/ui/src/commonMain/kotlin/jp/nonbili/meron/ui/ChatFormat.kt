package jp.nonbili.meron.ui

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue

/** How a part of a message can look, as the desktop's `compose.ts`. */
internal enum class ChatLook(
    val key: String,
    val mark: String = "",
) {
    Bold("look_bold", "**"),
    Italic("look_italic", "_"),
    Strikethrough("look_strikethrough", "~~"),
    Code("look_code", "`"),
    Spoiler("look_spoiler", "||"),
    Link("look_link"),
    Quote("look_quote"),
}

private const val URL_START = "https://"

/** Give what is selected a look, or take it away again. */
internal fun formatChat(
    value: TextFieldValue,
    look: ChatLook,
): TextFieldValue {
    val text = value.text
    val from = value.selection.min
    val to = value.selection.max
    if (look == ChatLook.Quote) return quoteLines(text, from, to)
    // Marks go right next to the words.
    val selected = text.substring(from, to)
    val blank = selected.isBlank()
    val start = if (blank) from else from + selected.length - selected.trimStart().length
    val end = if (blank) to else to - (selected.length - selected.trimEnd().length)
    val words = text.substring(start, end)
    val put = { a: Int, b: Int, with: String, selection: TextRange -> TextFieldValue(text.replaceRange(a, b, with), selection) }
    if (look == ChatLook.Link) {
        val at = start + words.length + 3
        val selection = if (words.isEmpty()) TextRange(start + 1) else TextRange(at, at + URL_START.length)
        return put(start, end, "[$words]($URL_START)", selection)
    }
    if (look == ChatLook.Code && '\n' in words) {
        return put(start, end, "```\n$words\n```", TextRange(start + 4, start + 4 + words.length))
    }
    val mark = look.mark
    val size = mark.length
    return when {
        start >= size && text.startsWith(mark, start - size) && text.startsWith(mark, end) -> {
            put(start - size, end + size, words, TextRange(start - size, end - size))
        }

        words.length > 2 * size && words.startsWith(mark) && words.endsWith(mark) -> {
            val bare = words.substring(size, words.length - size)
            put(start, end, bare, TextRange(start, start + bare.length))
        }

        else -> {
            put(start, end, mark + words + mark, TextRange(start + size, end + size))
        }
    }
}

private fun quoteLines(
    text: String,
    from: Int,
    to: Int,
): TextFieldValue {
    val start = if (from == 0) 0 else text.lastIndexOf('\n', from - 1) + 1
    val end = text.indexOf('\n', to).let { if (it < 0) text.length else it }
    val lines = text.substring(start, end).split('\n')
    val quoted = lines.all { it.startsWith("> ") }
    val changed = lines.joinToString("\n") { if (quoted) it.drop(2) else "> $it" }
    return TextFieldValue(text.replaceRange(start, end, changed), TextRange(start + changed.length))
}
