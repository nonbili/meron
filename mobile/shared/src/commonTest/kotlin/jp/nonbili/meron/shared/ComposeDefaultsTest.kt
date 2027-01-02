package jp.nonbili.meron.shared

import jp.nonbili.meron.shared.protocol.ComposeDefaults
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class ComposeDefaultsTest {
    private val defaults = ComposeDefaults(replyTo = "team@example.com", cc = "Records <records@example.com>, ada@example.com", bcc = "archive@example.com")

    @Test
    fun nobodyAlreadyReachedIsAddedAgain() {
        val (addressed, added) = Addressing(to = "ADA@example.com", cc = "Archive <archive@example.com>").withDefaults(defaults)

        assertEquals(listOf("Records <records@example.com>"), added.cc)
        assertTrue(added.bcc.isEmpty())
        assertTrue(sameRecipients("archive@example.com, records@example.com", addressed.cc))
        assertEquals("", addressed.bcc)
        assertEquals("team@example.com", addressed.replyTo)
    }

    @Test
    fun withoutDefaultsNothingChanges() {
        val own = Addressing(to = "a@example.com", cc = "half typ", replyTo = "me@example.com")
        assertEquals(own to AddedDefaults(), own.withDefaults(null))
        assertEquals("me@example.com", own.withDefaults(defaults).first.replyTo)
    }

    @Test
    fun anotherAccountsDefaultsReplaceTheOldOnesButNotWhatWasTyped() {
        val (addressed, added) = Addressing(to = "them@example.com").withDefaults(defaults)
        val typed = addressed.copy(cc = addressed.cc + "bob@example.com, car")

        val (next, nextAdded) = typed.withDefaultsSwapped(added, ComposeDefaults(cc = "new@example.com"))

        assertEquals("bob@example.com, new@example.com, car", next.cc)
        assertEquals("", next.bcc.trim())
        assertEquals("", next.replyTo)
        assertEquals(listOf("new@example.com"), nextAdded.cc)
        // One the user cleared stays cleared.
        val cleared = addressed.copy(replyTo = "")
        val (kept, keptAdded) = cleared.withDefaultsSwapped(added, ComposeDefaults(replyTo = "other@example.com"))
        assertEquals("", kept.replyTo)
        assertEquals("", kept.withDefaultsSwapped(keptAdded, defaults).first.replyTo)
    }

    @Test
    fun aReplySentDirectlyCarriesFinishedLists() {
        val params = SendMailParams(accountId = "a", to = "them@example.com", subject = "Re: Hi", body = "Hi", cc = "bob@example.com").withDefaults(defaults)

        assertEquals("bob@example.com, Records <records@example.com>, ada@example.com", params.cc)
        assertEquals("archive@example.com", params.bcc)
        assertEquals("team@example.com", params.replyTo)
    }

    @Test
    fun accountsAreReadWithTheirDefaults() {
        fun read(value: String) = parseAccountListResponse("""{"accounts":[{"id":"acc","email":"me@example.com","compose_defaults":$value}]}""").single().composeDefaults

        assertEquals(ComposeDefaults(replyTo = "team@example.com", bcc = "archive@example.com"), read("""{"reply_to":"team@example.com","cc":"","bcc":"archive@example.com"}"""))
        assertNull(read("null"))
    }
}
