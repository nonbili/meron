package jp.nonbili.meron.ui

import jp.nonbili.meron.ui.resources.Res
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json

/** An emoji the reaction picker offers, with its English [name] and the [words] a search looks at. */
internal data class Emoji(
    val emoji: String,
    val name: String,
    val words: List<String>,
)

internal data class EmojiCategory(
    val id: String,
    val emoji: List<Emoji>,
)

/** Whether this device's fonts have [emoji]; an older one shows an empty box, or its parts. */
internal expect fun canDrawEmoji(emoji: String): Boolean

private var loadedEmoji: List<EmojiCategory>? = null

/** Every emoji this device can show, by category; read when first asked for. */
internal suspend fun loadEmoji(): List<EmojiCategory> =
    loadedEmoji ?: withContext(ioDispatcher) {
        parseEmojiCatalog(Res.readBytes("files/emoji.json").decodeToString(), ::canDrawEmoji)
    }.also { loadedEmoji = it }

/** The list `scripts/emoji/generate.ts` writes, for the desktop too. */
internal fun parseEmojiCatalog(
    json: String,
    canDraw: (String) -> Boolean = { true },
): List<EmojiCategory> =
    Json
        .decodeFromString<Map<String, List<String>>>(json)
        .map { (id, entries) -> EmojiCategory(id, entries.map(::parseEmoji).filter { canDraw(it.emoji) }) }
        .filter { it.emoji.isNotEmpty() }

private fun parseEmoji(entry: String): Emoji {
    val emoji = entry.substringBefore(' ')
    val name = entry.substringAfter(' ').substringBeforeLast(';')
    return Emoji(emoji, name, wordsOf("$name ${entry.substringAfterLast(';')}"))
}

/** "+1" and "-1" are words: they name the thumbs. */
private val WORD = Regex("""[+-]\d+|[\p{L}\p{N}]+""")

/** The accented letters of the names, all countries' and the piñata's. */
private val PLAIN_LETTERS =
    listOf("áàâãäå" to 'a', "ç" to 'c', "éèêë" to 'e', "íìîï" to 'i', "ñ" to 'n', "óòôõö" to 'o', "úùûü" to 'u')
        .flatMap { (accented, plain) -> accented.map { it to plain } }
        .toMap()

private fun wordsOf(text: String): List<String> {
    val plain = text.lowercase().map { PLAIN_LETTERS[it] ?: it }.joinToString("")
    return WORD.findAll(plain).map { it.value }.toList()
}

/**
 * The emoji with a word starting with each word of [query], best first: the
 * one named so, names that start with it, then whole words over parts of one.
 * An emoji finds itself. Mirrors desktop's `searchEmoji`.
 */
internal fun searchEmoji(
    categories: List<EmojiCategory>,
    query: String,
): List<Emoji> {
    val all = categories.flatMap { it.emoji }
    val text = query.trim().lowercase()
    all.firstOrNull { it.emoji == text }?.let { return listOf(it) }
    val terms = wordsOf(text)
    if (terms.isEmpty()) return emptyList()
    return all
        .filter { item -> terms.all { term -> item.words.any { it.startsWith(term) } } }
        .sortedBy { item ->
            val name = item.name.lowercase()
            when {
                name == text -> 0
                name.startsWith(text) -> 1
                item.words.containsAll(terms) -> 2
                else -> 3
            }
        }
}
