package jp.nonbili.meron.ui

import kotlin.test.Test
import kotlin.test.assertEquals

class ScheduledSendTimeTest {
    private val now = 1_000_000L
    private val tomorrow = 2_000_000L

    // The send time lands on the day named by [day]: "now", "tomorrow", or "later" (some other day).
    private fun format(
        day: String,
        sameYear: Boolean = true,
        compact: Boolean = false,
    ): String =
        formatScheduledSendTime(
            epochSeconds = 5_000,
            today = "Today",
            tomorrow = "Tomorrow",
            compact = compact,
            nowMillis = now,
            tomorrowMillis = tomorrow,
            sameLocalDate = { _, reference -> (day == "now" && reference == now) || (day == "tomorrow" && reference == tomorrow) },
            sameLocalYear = { _, _ -> sameYear },
            dateFormatter = { _, style ->
                when (style) {
                    DateStyle.Time -> "16:30"
                    DateStyle.Weekday -> "Mon"
                    DateStyle.MonthDay -> "Dec 14"
                    DateStyle.MonthDayYear -> "Jan 4, 2027"
                    DateStyle.FullTimestamp -> "Mon, Jan 4, 2027, 16:30"
                    else -> ""
                }
            },
        )

    @Test
    fun todayNamesTheDay() {
        assertEquals("Today, 16:30", format("now"))
        assertEquals("16:30", format("now", compact = true))
    }

    @Test
    fun tomorrowNamesTheDay() {
        assertEquals("Tomorrow, 16:30", format("tomorrow"))
        assertEquals("Tomorrow, 16:30", format("tomorrow", compact = true))
    }

    @Test
    fun laterThisYearLeavesOutTheYear() {
        assertEquals("Mon, Dec 14, 16:30", format("later"))
        assertEquals("Dec 14, 16:30", format("later", compact = true))
    }

    @Test
    fun anotherYearSpellsItOut() {
        assertEquals("Mon, Jan 4, 2027, 16:30", format("later", sameYear = false))
        assertEquals("Jan 4, 2027", format("later", sameYear = false, compact = true))
    }
}
