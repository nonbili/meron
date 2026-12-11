package jp.nonbili.meron

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidScheduledMailPolicyTest {
    @Test
    fun transientTokenFailureOnlyDefersTheAffectedAccount() =
        runBlocking {
            val accounts = listOf("transient", "regular", "fresh")
            val prepared =
                preparedScheduledMailAccounts(accounts) { account ->
                    when (account) {
                        "transient" -> GoogleAccountManagerAuth.TokenRefresh.TransientError
                        "fresh" -> GoogleAccountManagerAuth.TokenRefresh.StillFresh
                        else -> GoogleAccountManagerAuth.TokenRefresh.NotNeeded
                    }
                }
            assertEquals(listOf("regular", "fresh"), prepared)
            assertEquals(130L, nextScheduledMailWake(next = 100L, runFailed = false, now = 100L))
        }

    @Test
    fun runErrorsScheduleAnotherWakeEvenWithoutADeadline() {
        assertEquals(130L, nextScheduledMailWake(next = null, runFailed = true, now = 100L))
        assertEquals(200L, nextScheduledMailWake(next = 200L, runFailed = false, now = 100L))
        assertNull(nextScheduledMailWake(next = null, runFailed = false, now = 100L))
    }

    @Test
    fun attentionOnlyNotifiesForNewFingerprintsWithPermission() {
        val notified = setOf("seen")
        assertFalse(shouldNotifyScheduledMailAttention(emptySet(), notified, hasPermission = true))
        assertFalse(shouldNotifyScheduledMailAttention(notified, notified + "resolved", hasPermission = true))
        assertFalse(shouldNotifyScheduledMailAttention(notified + "new", notified, hasPermission = false))
        assertTrue(shouldNotifyScheduledMailAttention(notified + "new", notified, hasPermission = true))
    }
}
