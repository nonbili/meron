package jp.nonbili.meron

import jp.nonbili.meron.shared.CalendarItem
import jp.nonbili.meron.shared.TaskSummary
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.util.TimeZone

class AndroidAgendaModelTest {
    private val tokyo = TimeZone.getTimeZone("Asia/Tokyo")

    // 2026-12-15 10:00 in Tokyo (01:00 UTC).
    private val now = 1_797_296_400L
    private val dayStarts = localDayStarts(now, 3, tokyo)
    private val utcDates = utcDatesOf(dayStarts, tokyo)
    private val hour = 3_600L

    private fun event(
        id: String,
        start: Long,
        end: Long,
        allDay: Boolean = false,
    ) = CalendarItem(id = id, key = id, source = "event", title = id, start = start, end = end, allDay = allDay)

    private fun task(
        id: String,
        dueAt: Long,
        dueHasTime: Boolean = false,
        done: Boolean = false,
    ) = TaskSummary(id = id, listId = "inbox", title = id, dueAt = dueAt, dueHasTime = dueHasTime, done = done)

    @Test
    fun daysStartAtLocalMidnightAndAllDayDatesAtUtcMidnight() {
        // 2026-12-15 00:00 JST and 2026-12-15 00:00 UTC.
        assertEquals(1_797_260_400L, dayStarts[0])
        assertEquals(1_797_292_800L, utcDates[0])
        assertEquals(4, dayStarts.size)
    }

    @Test
    fun laysEventsAndTasksOutByDayDroppingEndedEvents() {
        val today = dayStarts[0]
        val days =
            agendaDays(
                events =
                    listOf(
                        event("ended", today + 8 * hour, today + 9 * hour),
                        event("lunch", today + 12 * hour, today + 13 * hour),
                        event("holiday", utcDates[0], utcDates[0] + 86_400, allDay = true),
                        event("dentist", dayStarts[2] + 15 * hour, dayStarts[2] + 16 * hour),
                    ),
                tasks =
                    listOf(
                        task("late", today - 2 * 86_400, dueHasTime = true),
                        task("call", today + 17 * hour, dueHasTime = true),
                        task("done", today + 11 * hour, done = true),
                        task("someday", 0),
                    ),
                taskListTitles = mapOf("inbox" to "Inbox"),
                now = now,
                dayStarts = dayStarts,
                utcDates = utcDates,
            )
        assertEquals(listOf(0, 2), days.map { it.offset })
        // Untimed first (all-day, then overdue), then by time.
        assertEquals(listOf("late", "holiday", "lunch", "call"), days[0].entries.map { it.title })
        val late = days[0].entries.first()
        assertEquals(today - 2 * 86_400, late.overdueSince)
        assertNull(late.time)
        assertEquals("Inbox", late.detail)
        assertEquals(listOf("dentist"), days[1].entries.map { it.title })
    }

    @Test
    fun aTimedTaskIsOverdueOnceItsTimePassesAndKeepsItsTime() {
        val today = dayStarts[0]
        val days =
            agendaDays(
                events = emptyList(),
                tasks = listOf(task("later", today + 17 * hour, dueHasTime = true), task("missed", today + 9 * hour, dueHasTime = true), task("dayOnly", today)),
                taskListTitles = emptyMap(),
                now = now,
                dayStarts = dayStarts,
                utcDates = utcDates,
            )
        val entries = days.single().entries
        assertEquals(listOf("missed", "dayOnly", "later"), entries.map { it.title })
        assertEquals(today + 9 * hour, entries[0].overdueSince)
        assertEquals(today + 9 * hour, entries[0].time)
        assertNull(entries[1].overdueSince)
        assertNull(entries[2].overdueSince)
    }

    @Test
    fun hiddenCalendarsKeepTheirEventsOffTheAgenda() {
        val local = event("local", now, now + hour)
        val work = event("work", now, now + hour).copy(calendar = "cal-work")
        val home = event("home", now, now + hour).copy(calendar = "cal-home")
        val all = listOf(local, work, home)
        assertEquals(all, agendaVisibleEvents(all, emptySet()))
        assertEquals(listOf("home"), agendaVisibleEvents(all, setOf("local", "cal-work")).map { it.title })
    }

    @Test
    fun aLongEventIsAllDayOnTheDaysItCoversWhole() {
        val trip = event("trip", dayStarts[0] + 18 * hour, dayStarts[2] + 9 * hour)
        val days = agendaDays(listOf(trip), emptyList(), emptyMap(), now, dayStarts, utcDates)
        assertEquals(listOf(0, 1, 2), days.map { it.offset })
        assertEquals(listOf(dayStarts[0] + 18 * hour, null, dayStarts[2]), days.map { it.entries.single().time })
    }

    @Test
    fun undatedTasksAreOpenOnesWithoutADueDate() {
        val undated = agendaUndatedTasks(listOf(task("a", 0), task("b", 0, done = true), task("c", now)), emptyMap())
        assertEquals(listOf("a"), undated.map { it.title })
    }

    @Test
    fun daysStartAtMidnightAfterAClockChangeSkipsOne() {
        // Santiago springs forward at midnight on 2026-09-06: that day starts
        // at 01:00, the days after it at midnight again.
        val santiago = TimeZone.getTimeZone("America/Santiago")
        val starts = localDayStarts(1_788_580_800L, 2, santiago) // 2026-09-05 00:00 -04
        assertEquals(listOf(1_788_580_800L, 1_788_667_200L, 1_788_750_000L), starts)
    }

    @Test
    fun allFeedsTimelinesNameTheirFolderInBase64Url() {
        assertEquals("rss-a#rss#all", agendaAllFeedsThreadId("rss-a", ""))
        assertEquals("rss-a#rss#all.VGVjaA", agendaAllFeedsThreadId("rss-a", "Tech"))
        assertEquals("rss-a#rss#all.VGVjaC9OZXdz", agendaAllFeedsThreadId("rss-a", "Tech/News"))
        assertEquals("rss-a#rss#all.bmV3cz8-", agendaAllFeedsThreadId("rss-a", "news?>"))
    }

    @Test
    fun feedScopesRoundTripFolderNamesWithSlashes() {
        assertNull(parseAgendaFeedScope(AGENDA_ALL_FEEDS))
        assertEquals("rss-a" to "", parseAgendaFeedScope(agendaFeedScope("rss-a")))
        assertEquals("rss-a" to "Tech/News", parseAgendaFeedScope(agendaFeedScope("rss-a", "Tech/News")))
    }

    @Test
    fun feedSourcesArePickedTogetherAndAllFeedsExcludesThem() {
        val offered = listOf(AGENDA_ALL_FEEDS, "rss-a\nLinux", "rss-a\nNews", "rss-a\nTech")
        val one = toggleAgendaFeedScope(emptyList(), "rss-a\nTech", offered)
        assertEquals(listOf("rss-a\nTech"), one)
        val two = toggleAgendaFeedScope(one, "rss-a\nLinux", offered)
        assertEquals(listOf("rss-a\nLinux", "rss-a\nTech"), two)
        assertEquals(listOf("rss-a\nLinux"), toggleAgendaFeedScope(two, "rss-a\nTech", offered))
        assertEquals(emptyList<String>(), toggleAgendaFeedScope(two, AGENDA_ALL_FEEDS, offered))
        assertEquals(emptyList<String>(), toggleAgendaFeedScope(one, "rss-a\nTech", offered))
        assertEquals(listOf("rss-a\nNews"), toggleAgendaFeedScope(listOf("gone"), "rss-a\nNews", offered))
    }

    @Test
    fun manyFeedSourcesShareTheArticleLimit() {
        assertEquals(20, agendaFeedLimit(20, 0))
        assertEquals(5, agendaFeedLimit(5, 2))
        assertEquals(10, agendaFeedLimit(20, 10))
        assertEquals(1, agendaFeedLimit(20, 300))
    }
}
