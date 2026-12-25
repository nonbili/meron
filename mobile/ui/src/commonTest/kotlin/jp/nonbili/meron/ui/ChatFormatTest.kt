package jp.nonbili.meron.ui

import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import jp.nonbili.meron.shared.protocol.ChatMedia
import jp.nonbili.meron.shared.protocol.ChatMember
import jp.nonbili.meron.shared.protocol.ChatMention
import kotlin.test.Test
import kotlin.test.assertEquals

class ChatFormatTest {
    /** Reads `[` and `]` as the ends of what is selected. */
    private fun selected(text: String): TextFieldValue {
        val start = text.indexOf('⟦')
        val end = text.indexOf('⟧') - 1
        return TextFieldValue(text.replace("⟦", "").replace("⟧", ""), TextRange(start, end))
    }

    private fun shown(value: TextFieldValue) =
        value.text.substring(0, value.selection.min) + "⟦" +
            value.text.substring(value.selection.min, value.selection.max) + "⟧" + value.text.substring(value.selection.max)

    private fun check(
        before: String,
        look: ChatLook,
        after: String,
    ) = assertEquals(after, shown(formatChat(selected(before), look)))

    @Test
    fun aLookIsPutRightNextToTheWordsAndTakenAwayAgain() {
        check("a ⟦word ⟧b", ChatLook.Bold, "a **⟦word⟧** b")
        check("a **⟦word⟧** b", ChatLook.Bold, "a ⟦word⟧ b")
        check("⟦**word**⟧", ChatLook.Bold, "⟦word⟧")
        check("⟦⟧", ChatLook.Spoiler, "||⟦⟧||")
        check("⟦a\nb⟧", ChatLook.Code, "```\n⟦a\nb⟧\n```")
    }

    @Test
    fun aLinkSelectsWhatIsStillMissing() {
        check("⟦here⟧", ChatLook.Link, "[here](⟦https://⟧)")
        check("⟦⟧", ChatLook.Link, "[⟦⟧](https://)")
    }

    @Test
    fun aQuoteTakesWholeLines() {
        check("a\nb⟦b\nc⟧c\nd", ChatLook.Quote, "a\n> bb\n> cc⟦⟧\nd")
        check("⟦⟧> a", ChatLook.Quote, "a⟦⟧")
    }

    @Test
    fun aNameIsBeingTypedAfterAnAtSign() {
        fun at(text: String) = mentionAt(TextFieldValue(text, TextRange(text.length)))
        assertEquals(3 to "ad", at("hi @ad"))
        assertEquals(0 to "", at("@"))
        assertEquals(1 to "ad", at("你@ad"))
        assertEquals(null, at("ada@example.org"))
        assertEquals(null, at("@ada l"))
    }

    @Test
    fun aMentionStaysOnlyWhileItsNameDoes() {
        val draft = ChatDraft()
        draft.write(TextFieldValue("hi @a", TextRange(5)))
        draft.mention(ChatMember(id = "7", name = "Ada", text = "@Ada"), 3)
        assertEquals("hi @Ada ", draft.text.text)
        assertEquals(listOf(ChatMention("@Ada", "7")), draft.mentionsIn("hi @Ada "))
        draft.write(TextFieldValue("hi "))
        draft.write(TextFieldValue("hi @Ada"))
        assertEquals(emptyList(), draft.mentionsIn("hi @Ada"))
    }

    @Test
    fun whatIsTypedWhileSendingStays() {
        val draft = ChatDraft()
        draft.write(TextFieldValue("one two"))
        draft.sent("one")
        assertEquals(" two", draft.text.text)
        draft.sent("something else")
        assertEquals(" two", draft.text.text)
    }

    @Test
    fun telegramNamesDoNotStartInsideAWordOrPath() {
        assertEquals(emptyList(), chatTextMarks("a_@alice /@alice .@alice @@alice a@alice 1@alice", names = true))
        assertEquals(listOf(Triple(1, 7, ""), Triple(9, 13, "")), chatTextMarks("(@alice) @bob", names = true))
    }

    @Test
    fun telegramNamesAreMarkedAndAddressesAreNot() {
        val text = "ask @ada_l or me@example.org at https://example.org/@bob"
        val names = chatTextMarks(text, names = true).filter { it.third.isEmpty() }.map { text.substring(it.first, it.second) }
        assertEquals(listOf("@ada_l"), names)
        assertEquals(emptyList(), chatTextMarks("@ada_l", names = false))
    }

    @Test
    fun aFileNameNamesNoFolder() {
        assertEquals("b.pdf", chatFileName(ChatMedia(kind = "file", name = "../a\\b.pdf"), 3, "chats/x/y.pdf"))
        assertEquals("photo-3.jpg", chatFileName(ChatMedia(kind = "photo"), 3, "chats/x/y.jpg"))
    }

    @Test
    fun filesAreFoundWithTheirAccount() {
        val account = "0123abcd-0123-4567-89ab-0123456789ab"
        assertEquals("chat/$account/files/12.jpg", chatFilePath("chats/$account/12.jpg"))
        assertEquals(null, chatFilePath("chats/$account/../12.jpg"))
        assertEquals(null, chatFilePath("chats/$account/.."))
        assertEquals(null, chatFilePath("chats/x/12.jpg"))
    }
}
