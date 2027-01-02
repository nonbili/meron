package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.protocol.ChatMedia
import java.io.ByteArrayOutputStream
import java.util.zip.GZIPOutputStream
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class StickerDrawingTest {
    private fun packed(bytes: ByteArray): ByteArray = ByteArrayOutputStream().also { out -> GZIPOutputStream(out).use { it.write(bytes) } }.toByteArray()

    private fun drawing(
        shapes: String = "",
        more: String = "",
    ) = """{"v":"5.5.2","fr":60,"ip":0,"op":180,"w":512,"h":512,"layers":[{"ty":4,"shapes":[$shapes]}]$more}"""

    private fun refused(json: String) {
        assertFailsWith<IllegalArgumentException> { stickerDrawingJson(json.encodeToByteArray()) }
    }

    @Test
    fun readsADrawingPackedOrNot() {
        val json = drawing("""{"ty":"gr","it":[{"ty":"el"},{"ty":"fl"}]}""")
        assertEquals(json, stickerDrawingJson(packed(json.encodeToByteArray())))
        assertEquals(json, stickerDrawingJson(json.encodeToByteArray()))
    }

    @Test
    fun refusesWhatIsNoDrawing() {
        assertTrue(runCatching { stickerDrawingJson(byteArrayOf()) }.isFailure)
        assertTrue(runCatching { stickerDrawingJson("nonsense".encodeToByteArray()) }.isFailure)
        assertTrue(runCatching { stickerDrawingJson(byteArrayOf(0x1f, 0x8b.toByte(), 1, 2, 3)) }.isFailure)
        refused("[]")
        refused("""{"v":"5.5.2"}""")
    }

    @Test
    fun refusesWhatUnpacksToTooMuch() {
        assertTrue(runCatching { stickerDrawingJson(packed(ByteArray(LARGEST_DRAWING + 1) { ' '.code.toByte() })) }.isFailure)
    }

    @Test
    fun refusesDrawingsThatNeedOtherFiles() {
        refused(drawing(more = ""","assets":[{"id":"a","u":"https://example.com/","p":"seen.png"}]"""))
        refused(drawing(more = ""","fonts":{"list":[]}"""))
        refused(drawing(more = ""","chars":[]"""))
        stickerDrawingJson(drawing(more = ""","assets":[{"id":"a","layers":[]}]""").encodeToByteArray())
    }

    @Test
    fun refusesDrawingsThatLieTooDeep() {
        refused(drawing("""{"ty":"gr","it":[""".repeat(200) + "]}".repeat(200)))
        // Brackets in a name are none.
        stickerDrawingJson(drawing("""{"ty":"el","nm":"\"${"[".repeat(200)}"}""").encodeToByteArray())
    }

    @Test
    fun refusesDrawingsThatRepeatThemselvesTooOften() {
        fun copies(times: String) = drawing("""{"ty":"el"},{"ty":"rp","c":{"k":$times}}""")
        stickerDrawingJson(copies("12").encodeToByteArray())
        refused(copies("1000000000"))
        refused(copies("""[{"t":0,"s":[1]},{"t":60,"s":[1000000000]}]"""))
        refused(drawing("""{"ty":"sr","pt":{"k":1000000000}}"""))
        // Each holds ten of the one before.
        val nested =
            (1..9).joinToString(",") { level ->
                """{"id":"$level","layers":[${List(10) { """{"ty":0,"refId":"${level - 1}"}""" }.joinToString(",")}]}"""
            }
        refused("""{"layers":[{"ty":0,"refId":"9"}],"assets":[$nested]}""")
        refused("""{"layers":[{"ty":0,"refId":"a"}],"assets":[{"id":"a","layers":[{"ty":0,"refId":"a"}]}]}""")
    }

    @Test
    fun refusesDrawingsWhoseLayersLieTooDeep() {
        // Each holds the one before.
        fun nested(
            levels: Int,
            first: String,
        ) = (1..levels).joinToString(",", prefix = """{"layers":[$first],"assets":[""", postfix = "]}") { level ->
            """{"id":"$level","layers":[{"ty":0,"refId":"${level - 1}"}]}"""
        }
        stickerDrawingJson(nested(20, """{"ty":0,"refId":"20"}""").encodeToByteArray())
        refused(nested(50_000, """{"ty":0,"refId":"50000"}"""))
        // Also when its parts were seen before the whole.
        refused(nested(100, (1..100).joinToString(",") { """{"ty":0,"refId":"$it"}""" }))

        fun followers(count: Int) = (1..count).joinToString(",", prefix = """{"layers":[""", postfix = "]}") { """{"ty":4,"ind":$it,"parent":${it + 1}}""" }
        stickerDrawingJson(followers(50).encodeToByteArray())
        refused(followers(50_000))
        refused("""{"layers":[{"ty":4,"ind":1,"parent":1}]}""")
    }

    @Test
    fun tellsWhichStickersMove() {
        fun sticker(mime: String) = ChatMedia(kind = "sticker", mime = mime)
        assertEquals(StickerMotion.DRAWING, sticker("application/x-tgsticker").motion)
        assertEquals(StickerMotion.DRAWING, sticker("video/lottie+json").motion)
        assertEquals(StickerMotion.VIDEO, sticker("video/webm").motion)
        assertEquals(null, ChatMedia(kind = "video", mime = "video/webm").motion)
        assertEquals(null, sticker("image/webp").motion)
        assertTrue(sticker("").isPicture && sticker("image/apng").isPicture)
        assertFalse(ChatMedia(kind = "file").isPicture)
    }

    @Test
    fun aVideosPageCanFetchNothing() {
        val page = videoStickerPage(byteArrayOf(1, 2, 3), "video/webm\"'</script>")
        assertTrue("default-src 'none'; media-src blob:" in page)
        assertTrue("atob('AQID')" in page && "type: 'video/webm'" in page)
    }
}
