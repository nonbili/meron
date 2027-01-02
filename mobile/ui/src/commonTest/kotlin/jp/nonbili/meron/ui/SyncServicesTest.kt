package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CalendarItem
import jp.nonbili.meron.shared.TaskListSummary
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

class SyncServicesTest {
    @Test
    fun hiddenCalendarsLeaveTasksAndOtherCalendarsShown() {
        fun item(
            key: String,
            source: String = "event",
            calendar: String = "",
        ) = CalendarItem(id = key, key = key, source = source, title = key, start = 0, end = 0, calendar = calendar)
        val items = listOf(item("here"), item("work", calendar = "c1"), item("home", calendar = "c2"), item("task", source = "task"))
        assertEquals(items, visibleCalendarItems(items, emptySet()))
        assertEquals(listOf("home", "task"), visibleCalendarItems(items, setOf(LOCAL_CALENDAR, "c1")).map { it.key })
    }

    @Test
    fun newEventsGoInASyncedCalendarWhileThisDevicesIsOff() {
        fun calendar(
            id: String,
            writable: Boolean = true,
        ) = SyncedCalendar(id = id, name = id, color = "", writable = writable, accountId = "a", accountName = "a")
        val calendars = listOf(calendar("feed", writable = false), calendar("work"), calendar("home"))
        assertFalse(localCalendarOn(false, calendars))
        assertTrue(localCalendarOn(false, calendars.take(1)))
        assertEquals("", defaultEventCalendar("", calendars, localOn = true))
        assertEquals("work", defaultEventCalendar("", calendars, localOn = false))
        assertEquals("work", defaultEventCalendar("feed", calendars, localOn = false))
        assertEquals("home", defaultEventCalendar("home", calendars, localOn = false))
        assertEquals("work", newEventCalendar("work", "home", calendars, localOn = true))
        assertEquals("", newEventCalendar(LOCAL_CALENDAR, "home", calendars, localOn = true))
        assertEquals("home", newEventCalendar("", "home", calendars, localOn = true))
        // One no longer there is asked about, not replaced.
        assertEquals("gone", newEventCalendar("gone", "home", calendars, localOn = true))
        assertFalse(takesNewEvents("gone", calendars, localOn = true))
        assertFalse(takesNewEvents("feed", calendars, localOn = true))
        assertTrue(takesNewEvents("work", calendars, localOn = true))
        assertFalse(takesNewEvents("", calendars, localOn = false))
    }

    @Test
    fun taskListsGroupByAccountAfterTheLocalOnes() {
        val groups =
            taskListGroups(
                listOf(
                    TaskListSummary("g1", "My Tasks", provider = "google", account = "sam@example.test"),
                    TaskListSummary("local", "My Tasks"),
                    TaskListSummary("c1", "Work", provider = "caldav", account = "sam@example.test"),
                    TaskListSummary("g2", "My Tasks", provider = "google", account = "alex@example.test"),
                    TaskListSummary("g3", "Errands", provider = "google", account = "sam@example.test"),
                ),
            )
        assertEquals(
            listOf(
                "" to listOf("local"),
                "sam@example.test · Google Tasks" to listOf("g1", "g3"),
                "sam@example.test · CalDAV" to listOf("c1"),
                "alex@example.test · Google Tasks" to listOf("g2"),
            ),
            groups.map { group -> group.label to group.lists.map { it.id } },
        )
    }

    @Test
    fun taskListsOfTwoServersWithOneUsernameNameTheirServers() {
        val groups =
            taskListGroups(
                listOf(
                    TaskListSummary("a", "Tasks", provider = "caldav", account = "sam", accountId = "1", server = "https://dav.one.test/"),
                    TaskListSummary("b", "Tasks", provider = "caldav", account = "sam", accountId = "2", server = "https://dav.two.test/"),
                ),
            )
        assertEquals(listOf("sam · CalDAV (dav.one.test)", "sam · CalDAV (dav.two.test)"), groups.map { it.label })
    }

    @Test
    fun plainHttpWarnsOnlyForAnotherMachine() {
        assertTrue(sendsPlainText("http://dav.example.test/"))
        assertTrue(sendsPlainText(" HTTP://192.168.1.5:8080/dav "))
        assertFalse(sendsPlainText("https://dav.example.test/"))
        assertFalse(sendsPlainText("http://localhost:5232/"))
        assertFalse(sendsPlainText("http://127.0.0.1/"))
        assertFalse(sendsPlainText("http://[::1]:8080/"))
    }

    @Test
    fun parsesAccountsAsTheCoreReportsThem() {
        val accounts =
            parseDavAccounts(
                Json
                    .parseToJsonElement(
                        """{"accounts":[{"id":"a1","server_url":"https://dav.example.test/","username":"mira@example.test","google":false,
                        "display_name":"","name":"dav.example.test","last_sync_at":1700000000,"last_error":"","sync_interval":15,
                        "calendars":[{"id":"c1","name":"Work","color":"#ff0000","read_only":true,"enabled":true,"events":true,"tasks":false}]}]}""",
                    ).jsonObject,
            )
        val account = accounts.single()
        assertEquals("dav.example.test", account.name)
        assertEquals(15, account.syncInterval)
        assertEquals(1_700_000_000, account.lastSyncAt)
        assertTrue(account.calendars.single().readOnly)
        assertFalse(account.calendars.single().tasksEnabled)
        assertFalse(account.subscription)
    }

    @Test
    fun parsesASubscription() {
        val answer = """{"accounts":[{"id":"a2","server_url":"https://cal.example.test/town.ics","subscription":true,"due":true,"name":"Town"}]}"""
        val account = parseDavAccounts(Json.parseToJsonElement(answer).jsonObject).single()
        assertTrue(account.subscription && account.due)
    }

    @Test
    fun spellingsOfOneAddressAreTheSame() {
        for (address in listOf("webcal://Cal.example.test/a.ics", " https://cal.example.test/a.ics#x ", "cal.example.test/a.ics")) {
            assertEquals("cal.example.test/a.ics", bareAddress(address))
        }
        assertEquals("http://cal.example.test/a.ics", bareAddress("http://cal.example.test/a.ics"))
    }
}

class CalendarConnectionTest {
    private val t = { key: String, _: Map<String, Any?> -> key }

    private fun account(more: String) = parseDavAccounts(Json.parseToJsonElement("""{"accounts":[{"id":"a1","name":"Work","username":"ada",$more}]}""").jsonObject).single()

    @Test
    fun readsAnAddressAsTyped() {
        val typed = parseWebAddress(" https://ada:secret@Cloud.example.test:8443/dav?x=1 ")!!
        assertEquals("https://cloud.example.test:8443", typed.origin)
        assertEquals("https://Cloud.example.test:8443/dav?x=1", typed.shown)
        assertEquals(parseWebAddress("https://cloud.example.test/dav")!!.origin, parseWebAddress("cloud.example.test")!!.origin)
        assertEquals("http://[::1]:80", parseWebAddress("http://[::1]/dav")!!.origin)
        assertNull(parseWebAddress(""))
        assertNull(parseWebAddress("https://cloud.example.test:port/"))
    }

    @Test
    fun saysHowAnAccountConnectsWithoutItsLogin() {
        val details =
            connectionDetails(
                account(
                    """"server_url":"https://ada:secret@cloud.example.test:8443/dav","home":"https://ada:secret@cloud.example.test:8443/dav/ada/",
                    "calendars":[{"id":"c1","name":"Team","read_only":true,"url":"https://cloud.example.test:8443/dav/ada/team/"}]""",
                ),
                t,
            )
        assertTrue(details.none { "secret" in it.value || "secret" in it.copied })
        val shown = details.associate { it.label to it.value }
        assertEquals("8443", shown["accounts.fields.port"])
        assertEquals("https://cloud.example.test:8443/dav/ada/", shown["settings.calendars.home"])
        assertEquals("settings.calendars.password", shown["settings.account.signInMethod"])
        assertEquals("calendar.readOnly · https://cloud.example.test:8443/dav/ada/team/", shown["Team"])
    }

    @Test
    fun copiesNoSubscriptionAddress() {
        val address = "https://cal.example.test/private-0123abcd/basic.ics"
        val details = connectionDetails(account(""""server_url":"$address","subscription":true,"calendars":[{"id":"c1","name":"Town","url":"$address"}]"""), t)
        assertEquals(address, details.first { it.label == "settings.calendars.server" }.value)
        assertTrue(details.none { "0123abcd" in it.copied })
        assertTrue(details.any { it.copied == "https://cal.example.test/…" })
    }
}

class RepeatRuleTest {
    @Test
    fun keepsTheCanonicalFormTheCoreStores() {
        for (stored in listOf(
            "weekly",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE",
            "FREQ=MONTHLY;BYDAY=-1FR;COUNT=6",
            "FREQ=MONTHLY;BYMONTHDAY=20;UNTIL=20270630",
            "FREQ=YEARLY;INTERVAL=3",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;WKST=SU",
            "FREQ=MONTHLY;BYDAY=1TH,3TH",
            "FREQ=MONTHLY;INTERVAL=2;BYDAY=1MO,3WE,-1FR;COUNT=4",
            "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
            "FREQ=MONTHLY;BYMONTHDAY=-1",
            "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH",
            "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
        )) {
            assertEquals(stored, formatRepeat(parseRepeat(stored)!!))
        }
        assertEquals("daily", formatRepeat(parseRepeat("FREQ=DAILY")!!))
        assertEquals("FREQ=MONTHLY;BYDAY=1MO,3WE", formatRepeat(parseRepeat("FREQ=MONTHLY;BYDAY=3WE,1MO,1MO")!!))
        assertEquals("FREQ=WEEKLY;BYDAY=MO,WE", formatRepeat(parseRepeat("FREQ=WEEKLY;BYDAY=WE,MO,WE")!!))
        // A week start is kept only where it picks the weeks.
        assertEquals("FREQ=WEEKLY;BYDAY=TU,TH", formatRepeat(parseRepeat("FREQ=WEEKLY;BYDAY=TU,TH;WKST=SU")!!))
    }

    @Test
    fun leavesOutWhatTheEditorCannotSay() {
        assertNull(parseRepeat(""))
        assertNull(parseRepeat("custom"))
        assertNull(parseRepeat("FREQ=HOURLY"))
        assertNull(parseRepeat("FREQ=DAILY;BYDAY=MO"))
        for (rule in listOf(
            "FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=-1",
            "FREQ=MONTHLY;BYDAY=TH",
            "FREQ=MONTHLY;BYDAY=6TH",
            "FREQ=MONTHLY;BYMONTHDAY=-2",
            "FREQ=MONTHLY;BYMONTHDAY=3;BYDAY=1TH",
            "FREQ=MONTHLY;BYMONTH=3;BYDAY=1TH",
            "FREQ=YEARLY;BYDAY=1TH",
            "FREQ=YEARLY;BYMONTH=3",
            "FREQ=WEEKLY;BYDAY=TH;BYSETPOS=1",
        )) {
            assertNull(parseRepeat(rule), rule)
        }
    }

    private fun day(value: String) = parseIsoDate(value)!!

    @Test
    fun previewsTheDatesTheCoreExpandsThemTo() {
        // The same as places_in_the_month_expand_to_their_dates in the core.
        for (series in listOf(
            listOf("FREQ=MONTHLY;BYDAY=1TH,3TH", "2026-10-01", "2026-10-15", "2026-11-05", "2026-11-19"),
            listOf("FREQ=MONTHLY;INTERVAL=2;BYDAY=1MO,3WE", "2026-10-05", "2026-10-21", "2026-12-07", "2026-12-16"),
            listOf("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1", "2026-10-01", "2026-11-02", "2026-12-01", "2027-01-01"),
            listOf("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "2026-10-30", "2026-11-30", "2026-12-31", "2027-01-29"),
            listOf("FREQ=MONTHLY;BYMONTHDAY=-1", "2026-12-31", "2027-01-31", "2027-02-28", "2027-03-31"),
            listOf("monthly", "2026-12-31", "2027-01-31", "2027-03-31", "2027-05-31"),
            listOf("yearly", "2028-02-29", "2032-02-29", "2036-02-29", "2040-02-29"),
            listOf("FREQ=YEARLY;BYMONTH=11;BYDAY=4TH", "2026-11-26", "2027-11-25", "2028-11-23", "2029-11-22"),
            // Weeks counted from the day they start on.
            listOf("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU", "2026-10-05", "2026-10-11", "2026-10-19", "2026-10-25"),
            listOf("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU;WKST=SU", "2026-10-05", "2026-10-18", "2026-10-19", "2026-11-01"),
        )) {
            val dates = series.drop(1)
            assertEquals(dates, upcomingDates(parseRepeat(series[0])!!, day(dates[0]), 4).map { it.isoString() }, series[0])
        }

        fun ending(end: String) = upcomingDates(parseRepeat("FREQ=DAILY;$end")!!, day("2026-10-01"), 9, day("2026-10-02")).map { it.isoString() }
        assertEquals(listOf("2026-10-02", "2026-10-03"), ending("COUNT=3"))
        assertEquals(listOf("2026-10-02"), ending("UNTIL=20261002"))
    }

    @Test
    fun startsOnTheNextDateItHas() {
        fun from(
            repeat: String,
            date: String,
        ) = firstDate(parseRepeat(repeat)!!, day(date))?.isoString()
        assertEquals("2026-12-18", from("FREQ=MONTHLY;INTERVAL=2;BYDAY=3FR", "2026-11-24"))
        assertEquals("2026-11-20", from("FREQ=MONTHLY;BYDAY=3FR", "2026-11-20"))
        assertEquals("2104-02-29", from("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29", "2096-03-01"))
        assertNull(from("FREQ=YEARLY;BYMONTH=4;BYMONTHDAY=31", "2026-11-20"))
        assertEquals("2026-11-20", from("monthly", "2026-11-20"))
    }

    @Test
    fun saysWhenSomeMonthsOrYearsAreSkipped() {
        fun skips(
            repeat: String,
            date: String = "2026-10-01",
        ) = skipsDates(parseRepeat(repeat)!!, day(date))
        assertTrue(skips("monthly", "2026-10-31"))
        assertFalse(skips("monthly", "2026-10-28"))
        assertTrue(skips("yearly", "2028-02-29"))
        assertFalse(skips("yearly", "2026-10-31"))
        assertFalse(skips("FREQ=MONTHLY;BYMONTHDAY=-1"))
        assertTrue(skips("FREQ=MONTHLY;BYDAY=1TH,5TH"))
    }

    @Test
    fun changesItsUnitFromTheEventsOwnDay() {
        fun to(
            repeat: String,
            freq: RepeatFreq,
        ) = formatRepeat(withFreq(parseRepeat(repeat)!!, freq, day("2026-10-31")))
        assertEquals("FREQ=MONTHLY;BYMONTHDAY=31", to("daily", RepeatFreq.Monthly))
        assertEquals("yearly", to("FREQ=MONTHLY;BYMONTHDAY=12", RepeatFreq.Yearly))
        assertEquals("FREQ=YEARLY;BYMONTH=10;BYDAY=1TH", to("FREQ=MONTHLY;BYDAY=1TH", RepeatFreq.Yearly))
        assertEquals("FREQ=MONTHLY;BYDAY=1TH", to("FREQ=YEARLY;BYMONTH=3;BYDAY=1TH", RepeatFreq.Monthly))
        assertEquals("FREQ=WEEKLY;BYDAY=SA", to("FREQ=YEARLY;BYMONTH=3;BYDAY=1TH", RepeatFreq.Weekly))
    }

    @Test
    fun startsTheCustomEditorFromTheEventsOwnDay() {
        // Friday 20 November 2026: the third Friday, not the last.
        val day = CivilDate(2026, 11, 20)
        assertEquals(listOf(4), initialRule("", day).weekdays)
        assertEquals(RepeatPlace.Day(20), initialRule("monthly", day).place)
        assertEquals(3 to false, weekdayPlace(day))
        assertEquals(4 to true, weekdayPlace(CivilDate(2026, 11, 27)))
    }

    @Test
    fun movesWithItsSeriesAsTheCoreMovesIt() {
        val friday = CivilDate(2026, 11, 20)
        val tuesday = CivilDate(2026, 11, 24)
        assertEquals("FREQ=WEEKLY;BYDAY=TU,FR;COUNT=4", alignRepeat("FREQ=WEEKLY;BYDAY=MO,FR;COUNT=4", friday, tuesday))
        assertEquals("FREQ=WEEKLY;BYDAY=TU,SA", alignRepeat("FREQ=WEEKLY;BYDAY=TU,FR", friday, tuesday))
        assertEquals("FREQ=MONTHLY;BYMONTHDAY=24", alignRepeat("FREQ=MONTHLY;BYMONTHDAY=20", friday, tuesday))
        assertEquals("FREQ=MONTHLY;BYDAY=4TU", alignRepeat("FREQ=MONTHLY;BYDAY=3FR", friday, tuesday))
        assertEquals("FREQ=MONTHLY;BYDAY=-1TU", alignRepeat("FREQ=MONTHLY;BYDAY=-1FR", CivilDate(2026, 11, 27), tuesday))
        assertEquals("weekly", alignRepeat("weekly", friday, tuesday))
        val thursday = day("2026-11-05")
        val two = "FREQ=MONTHLY;BYDAY=1TH,3TH"
        assertEquals(two, alignRepeat(two, thursday, day("2026-11-19")))
        assertEquals("FREQ=MONTHLY;BYDAY=1FR,3FR", alignRepeat(two, thursday, day("2026-11-06")))
        assertEquals("FREQ=MONTHLY;BYDAY=2FR,4FR", alignRepeat(two, thursday, day("2026-11-13")))
        assertEquals("FREQ=MONTHLY;BYDAY=1FR,3TH", alignRepeat("FREQ=MONTHLY;BYDAY=1TH,3WE", thursday, day("2026-11-06")))
        // The date dragged from the 19th to the 26th is one of them.
        assertEquals("FREQ=MONTHLY;BYDAY=2TH,4TH", alignRepeat(two, thursday, day("2026-11-12")))
        // And from the 19th to the 12th, though the first date leaves its month.
        assertEquals("FREQ=MONTHLY;BYDAY=2TH,5TH", alignRepeat(two, thursday, day("2026-10-29")))
        // None lands on another: the series keeps as many dates.
        assertEquals("FREQ=MONTHLY;BYDAY=1FR,2FR", alignRepeat("FREQ=MONTHLY;BYDAY=1TH,2TH", day("2026-11-12"), day("2026-11-06")))
        assertEquals("FREQ=MONTHLY;BYDAY=1FR,2FR", alignRepeat("FREQ=MONTHLY;BYDAY=1TH,3TH", day("2026-11-19"), day("2026-12-04")))
        assertEquals("FREQ=MONTHLY;BYDAY=4FR,5FR", alignRepeat("FREQ=MONTHLY;BYDAY=3TH,4TH", day("2026-10-15"), day("2026-10-30")))
        // A server's start its own rule leaves out.
        assertEquals("FREQ=MONTHLY;BYDAY=1FR", alignRepeat("FREQ=MONTHLY;BYDAY=1TH", day("2026-11-04"), day("2026-11-06")))
        assertEquals(two, alignRepeat(two, day("2026-11-04"), day("2026-11-04")))
        val business = "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=1"
        assertEquals(business, alignRepeat(business, day("2026-11-02"), day("2026-12-01")))
        assertEquals("FREQ=MONTHLY;BYMONTHDAY=5", alignRepeat(business, day("2026-11-02"), thursday))
        assertEquals("FREQ=YEARLY;BYMONTH=12;BYDAY=2TH", alignRepeat("FREQ=YEARLY;BYMONTH=11;BYDAY=1TH", thursday, day("2026-12-10")))
        // An every-other-week rule's weeks move with it.
        assertEquals(
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TU;WKST=TU",
            alignRepeat("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,SU", CivilDate(2026, 10, 11), CivilDate(2026, 10, 12)),
        )
    }

    @Test
    fun describesEachPart() {
        // Echo keys and values, so the shape can be checked without a catalog.
        val t = { key: String, values: Map<String, Any?> ->
            "${key.removePrefix("calendar.repeat.")}(${values.entries.joinToString(",") { "${it.key}=${it.value}" }})"
        }
        val count = describeRepeat(parseRepeat("FREQ=MONTHLY;BYDAY=-1FR;COUNT=6")!!, t)
        assertTrue(count.startsWith("summaryCount(rule=summaryOnNthWeekdays(rule=everyMonths(count=1),days=nthWeekday(nth=nthLast(),weekday="), count)
        assertTrue(count.endsWith(",count=6)"), count)
        assertTrue(describeRepeat(parseRepeat("FREQ=MONTHLY;BYDAY=5FR")!!, t).contains("nth=nth5()"))
        val yearly = describeRepeat(parseRepeat("FREQ=YEARLY;BYMONTH=11;BYDAY=1MO,3WE")!!, t)
        assertTrue(yearly.startsWith("summaryInMonth(rule=summaryOnNthWeekdays(rule=everyYears(count=1),days=nthWeekday(nth=nth1(),"), yearly)
    }
}
