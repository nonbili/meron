package jp.nonbili.meron.ui

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The bundled list, searched as the desktop's `emoji.test.ts` does. */
class EmojiCatalogTest {
    private val json = File("src/commonMain/composeResources/files/emoji.json").readText()
    private val categories = parseEmojiCatalog(json)

    private fun find(query: String) = searchEmoji(categories, query).map { it.emoji }

    @Test
    fun hasTheUsualReactionsAndNoEmojiTwice() {
        val all = categories.flatMap { category -> category.emoji.map { it.emoji } }
        assertTrue(all.size > 1500)
        assertEquals(all.size, all.toSet().size)
        assertTrue(all.containsAll(ReactionEmoji))
    }

    @Test
    fun everyCategoryHasItsName() {
        val english = File("../../locales/en.json").readText()
        (categories.map { it.id } + "recent").forEach { assertTrue("\"chat.emoji.$it\"" in english, it) }
    }

    @Test
    fun findsEmojiByTheStartOfTheirWordsBestNamesFirst() {
        assertEquals("🚣", find("  Rowing ").first())
        assertEquals("🔥", find("fire").first())
        assertEquals(listOf("👍"), find("+1"))
        assertEquals(listOf("👎"), find("-1"))
        assertEquals(listOf("🦖"), find("T-Rex"))
        assertEquals(listOf("🪅"), find("pinata"))
        assertEquals(listOf("🇨🇼"), find("curaçao"))
        assertEquals(listOf("1️⃣"), find("1️⃣"))
        assertEquals(emptyList(), find("zzzz"))
        assertEquals(emptyList(), find("-"))
    }

    @Test
    fun leavesOutWhatTheDeviceCannotDraw() {
        val shown = parseEmojiCatalog(json) { it == "🔥" }
        assertEquals(listOf("🔥"), shown.single().emoji.map { it.emoji })
    }
}
