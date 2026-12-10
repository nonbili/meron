package jp.nonbili.meron.shared

import kotlin.test.Test
import kotlin.test.assertEquals

class QuietHoursTest {
    @Test
    fun readsStoredRangesEnabledOrNot() {
        val response =
            """{"id":1,"result":{"prefs":{"quiet_hours":[""" +
                """{"enabled":true,"start":"22:30","end":"07:00"},""" +
                """{"enabled":false,"start":"12:00","end":"13:00"}]}}}"""
        assertEquals(
            listOf(
                QuietRange(enabled = true, start = 22 * 60 + 30, end = 7 * 60),
                QuietRange(enabled = false, start = 12 * 60, end = 13 * 60),
            ),
            parseQuietHoursPref(response),
        )
    }

    @Test
    fun dropsMalformedRanges() {
        assertEquals(emptyList(), parseQuietHoursPref("""{"id":1,"result":{"prefs":{}}}"""))
        assertEquals(
            listOf(QuietRange(enabled = true, start = 9 * 60, end = 10 * 60)),
            parseQuietHoursPref(
                """{"id":1,"result":{"prefs":{"quiet_hours":[""" +
                    """{"enabled":true,"start":"25:00","end":"07:00"},""" +
                    """{"start":"22:00","end":"07:00"},""" +
                    """{"enabled":true,"start":"7:00","end":"08:00"},""" +
                    """{"enabled":true,"start":"+7:00","end":"08:00"},""" +
                    """{"enabled":true,"start":"09:00","end":"10:00"}]}}}""",
            ),
        )
    }

    @Test
    fun writesTheSpellingTheCoreReads() {
        assertEquals(
            """[{"enabled":true,"start":"22:00","end":"07:05"},{"enabled":false,"start":"12:00","end":"13:00"}]""",
            listOf(
                QuietRange(enabled = true, start = 22 * 60, end = 7 * 60 + 5),
                QuietRange(enabled = false, start = 12 * 60, end = 13 * 60),
            ).quietHoursJson(),
        )
    }
}
