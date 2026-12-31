package jp.nonbili.meron.ui

import kotlin.math.abs

/*
 * The repeat rules the custom repeat editor can say, as the core keeps them in
 * an event's `repeat` (see meron-core/src/calendar/rrule.rs): a plain choice
 * (`weekly`), or an RRULE in a fixed canonical form, so a rule saved without
 * changes compares equal to the one the editor opened with. A port of
 * desktop's lib/repeatRule.ts; weekdays count 0 Monday … 6 Sunday, as RRULE
 * orders them.
 */

internal enum class RepeatFreq { Daily, Weekly, Monthly, Yearly }

internal sealed interface RepeatEnd {
    data object Never : RepeatEnd

    data class Count(
        val count: Int,
    ) : RepeatEnd

    /** The last day. */
    data class Until(
        val date: CivilDate,
    ) : RepeatEnd
}

/** An nth weekday of a month: 1–5, or -1 for the last. */
internal data class NthWeekday(
    val nth: Int,
    val weekday: Int,
)

/** Where in its month a monthly or yearly rule falls. */
internal sealed interface RepeatPlace {
    /** A day of the month, -1 the last. */
    data class Day(
        val day: Int,
    ) : RepeatPlace

    data class Weekdays(
        val days: List<NthWeekday>,
    ) : RepeatPlace

    /** The first (1) or last (-1) business day. */
    data class BusinessDay(
        val nth: Int,
    ) : RepeatPlace
}

internal data class RepeatRule(
    val freq: RepeatFreq,
    val interval: Int = 1,
    /** A weekly rule's days, sorted. */
    val weekdays: List<Int> = emptyList(),
    /** Where in the month a monthly or yearly rule falls; null for the date
     *  the series starts on. */
    val place: RepeatPlace? = null,
    /** A yearly rule's month (1–12), always with a [place] in it. */
    val month: Int? = null,
    /** The day weeks start on, which picks the weeks an every-other-week rule
     *  on several days skips; Monday, RFC 5545's default, otherwise. */
    val weekStart: Int? = null,
    val end: RepeatEnd = RepeatEnd.Never,
)

internal const val MAX_REPEAT_INTERVAL = 999
internal const val MAX_REPEAT_COUNT = 999
private val CODES = listOf("MO", "TU", "WE", "TH", "FR", "SA", "SU")
private const val BUSINESS_DAYS = "MO,TU,WE,TH,FR"

/** The nth weekdays a rule can name, in the order the core keeps them. */
internal val NTHS = listOf(1, 2, 3, 4, 5, -1)
private val PLAIN = mapOf("daily" to RepeatFreq.Daily, "weekly" to RepeatFreq.Weekly, "monthly" to RepeatFreq.Monthly, "yearly" to RepeatFreq.Yearly)

internal fun isPlainRepeat(value: String): Boolean = value in PLAIN

private fun sortedPlaces(days: List<NthWeekday>): List<NthWeekday> = days.distinct().sortedBy { NTHS.indexOf(it.nth) * 7 + it.weekday }

private val NTH_WEEKDAY = Regex("^\\+?(-1|[1-5])(MO|TU|WE|TH|FR|SA|SU)$")

/** A BYDAY within a month, as the core keeps it. */
private fun parsePlaces(
    byDay: String,
    setPos: String?,
): RepeatPlace? {
    if (setPos != null) {
        if (byDay != BUSINESS_DAYS || (setPos != "1" && setPos != "-1")) return null
        return RepeatPlace.BusinessDay(setPos.toInt())
    }
    val days =
        byDay.split(',').map { token ->
            val match = NTH_WEEKDAY.find(token) ?: return null
            NthWeekday(match.groupValues[1].toInt(), CODES.indexOf(match.groupValues[2]))
        }
    return RepeatPlace.Weekdays(sortedPlaces(days))
}

/** A monthly or yearly rule with where in the month its parts say it falls. */
private fun withPlace(
    rule: RepeatRule,
    byDay: String?,
    monthDay: String?,
    setPos: String?,
    month: String?,
): RepeatRule? {
    if (rule.freq != RepeatFreq.Monthly && rule.freq != RepeatFreq.Yearly) return null
    if ((rule.freq == RepeatFreq.Yearly) != (month != null)) return null
    val place =
        when {
            byDay != null && monthDay == null -> parsePlaces(byDay, setPos)
            monthDay != null && byDay == null && setPos == null -> monthDay.toIntOrNull()?.takeIf { it == -1 || it in 1..31 }?.let { RepeatPlace.Day(it) }
            else -> null
        } ?: return null
    return rule.copy(place = place, month = month?.let { value -> value.toIntOrNull()?.takeIf { it in 1..12 } ?: return null })
}

/** A stored repeat (plain or RRULE) as a rule, or null for none or for one
 *  outside what the editor says. */
internal fun parseRepeat(value: String): RepeatRule? {
    PLAIN[value]?.let { return RepeatRule(it) }
    if ('=' !in value) return null
    val parts = mutableMapOf<String, String>()
    for (part in value.split(';')) {
        if (part.isEmpty()) continue
        val pieces = part.split('=')
        if (pieces.size != 2 || pieces[0].isEmpty()) return null
        parts[pieces[0].uppercase()] = pieces[1].uppercase()
    }
    val freq = PLAIN[parts["FREQ"]?.lowercase()] ?: return null
    val interval = (parts["INTERVAL"] ?: "1").toIntOrNull()?.takeIf { it >= 1 } ?: return null
    var rule = RepeatRule(freq, interval)
    val byDay = parts["BYDAY"]
    val monthDay = parts["BYMONTHDAY"]
    val setPos = parts["BYSETPOS"]
    val month = parts["BYMONTH"]
    if (byDay != null && freq == RepeatFreq.Weekly && monthDay == null && setPos == null && month == null) {
        val days = byDay.split(',').map { CODES.indexOf(it) }
        if (days.any { it < 0 }) return null
        val weekStart = parts["WKST"]?.let { code -> CODES.indexOf(code).takeIf { it >= 0 } ?: return null }
        rule = rule.copy(weekdays = days.distinct().sorted(), weekStart = weekStart)
    } else if (byDay != null || monthDay != null || setPos != null || month != null) {
        rule = withPlace(rule, byDay, monthDay, setPos, month) ?: return null
    }
    val count = parts["COUNT"]
    val until = parts["UNTIL"]
    rule =
        when {
            count != null -> {
                rule.copy(end = RepeatEnd.Count(count.toIntOrNull() ?: return null))
            }

            until != null && Regex("^\\d{8}$").matches(until) -> {
                rule.copy(end = RepeatEnd.Until(CivilDate(until.substring(0, 4).toInt(), until.substring(4, 6).toInt(), until.substring(6, 8).toInt())))
            }

            until != null -> {
                return null
            }

            else -> {
                rule
            }
        }
    return rule
}

private fun pad(
    value: Int,
    width: Int,
) = value.toString().padStart(width, '0')

/** `YYYY-MM-DD`, as the core names a series' first day. */
internal fun CivilDate.isoString(): String = "${pad(year, 4)}-${pad(month, 2)}-${pad(day, 2)}"

internal fun parseIsoDate(value: String): CivilDate? {
    val parts = value.split('-')
    if (parts.size != 3) return null
    val year = parts[0].toIntOrNull() ?: return null
    val month = parts[1].toIntOrNull()?.takeIf { it in 1..12 } ?: return null
    val day = parts[2].toIntOrNull()?.takeIf { it in 1..31 } ?: return null
    return CivilDate(year, month, day)
}

/** The rule as the core keeps it: a plain choice when it says no more. */
internal fun formatRepeat(rule: RepeatRule): String {
    val weekdays = if (rule.freq == RepeatFreq.Weekly) rule.weekdays else emptyList()
    val month = if (rule.freq == RepeatFreq.Yearly) rule.month else null
    val place = if (rule.freq == RepeatFreq.Monthly || month != null) rule.place else null
    val freq = rule.freq.name.lowercase()
    if (rule.interval == 1 && weekdays.isEmpty() && place == null && rule.end == RepeatEnd.Never) return freq
    val parts = mutableListOf("FREQ=${freq.uppercase()}")
    if (rule.interval != 1) parts += "INTERVAL=${rule.interval}"
    if (weekdays.isNotEmpty()) parts += "BYDAY=" + weekdays.sorted().joinToString(",") { CODES[it] }
    if (place != null && month != null) parts += "BYMONTH=$month"
    when (place) {
        is RepeatPlace.Day -> {
            parts += "BYMONTHDAY=${place.day}"
        }

        is RepeatPlace.Weekdays -> {
            parts += "BYDAY=" + sortedPlaces(place.days).joinToString(",") { "${it.nth}${CODES[it.weekday]}" }
        }

        is RepeatPlace.BusinessDay -> {
            parts += "BYDAY=$BUSINESS_DAYS"
            parts += "BYSETPOS=${place.nth}"
        }

        null -> {}
    }
    // Written only where it picks the weeks, as the core keeps it.
    val weekStart = rule.weekStart
    if (weekStart != null && weekStart != 0 && rule.interval > 1 && weekdays.size > 1) parts += "WKST=${CODES[weekStart]}"
    when (val end = rule.end) {
        is RepeatEnd.Count -> {
            parts += "COUNT=${end.count}"
        }

        is RepeatEnd.Until -> {
            parts += "UNTIL=${end.date.isoString().replace("-", "")}"
        }

        RepeatEnd.Never -> {}
    }
    return parts.joinToString(";")
}

/** A date's weekday, Monday 0. */
internal fun ruleWeekday(date: CivilDate): Int = (date.weekday + 6) % 7

internal fun daysInMonth(
    year: Int,
    month: Int,
): Int {
    val next = if (month == 12) CivilDate(year + 1, 1, 1) else CivilDate(year, month + 1, 1)
    return (next.epochDay - CivilDate(year, month, 1).epochDay).toInt()
}

/** Which of its weekday in the month a date is (1–5), and whether it is the
 *  last of them. */
internal fun weekdayPlace(date: CivilDate): Pair<Int, Boolean> = ((date.day + 6) / 7) to (date.day + 7 > daysInMonth(date.year, date.month))

private fun CivilDate.isOn(day: NthWeekday): Boolean {
    val (nth, last) = weekdayPlace(this)
    return ruleWeekday(this) == day.weekday && (if (day.nth == -1) last else nth == day.nth)
}

/** Whether a date is at [place] in its month. */
private fun CivilDate.isAt(place: RepeatPlace): Boolean {
    val inMonth = daysInMonth(year, month)
    return when (place) {
        is RepeatPlace.Day -> {
            day == (if (place.day == -1) inMonth else place.day)
        }

        is RepeatPlace.Weekdays -> {
            place.days.any { isOn(it) }
        }

        is RepeatPlace.BusinessDay -> {
            val weekday = ruleWeekday(this)
            val left = inMonth - day
            // The month's end day, or the business day nearest it over a weekend.
            weekday < 5 && (if (place.nth == 1) day == 1 || (weekday == 0 && day <= 3) else left == 0 || (weekday == 4 && left <= 2))
        }
    }
}

/** A moved place, or the nearest week free if [taken] has its weekday there
 *  already, so that a series keeps as many dates. A fifth is also the last. */
private fun freePlace(
    place: NthWeekday,
    taken: List<NthWeekday>,
): NthWeekday {
    fun week(nth: Int) = if (nth == -1) 5 else nth

    fun isFree(nth: Int) = taken.none { it.weekday == place.weekday && week(it.nth) == week(nth) }
    if (isFree(place.nth)) return place
    val nearest = listOf(1, 2, 3, 4, -1).filter { isFree(it) }.minByOrNull { abs(week(it) - week(place.nth)) }
    return NthWeekday(nearest ?: place.nth, place.weekday)
}

/** A place in the month moved with its series, as the core moves it: one that
 *  holds the new start already stays. */
private fun movedPlace(
    place: RepeatPlace,
    from: CivilDate,
    to: CivilDate,
): RepeatPlace {
    if (to.isAt(place)) return place
    if (place !is RepeatPlace.Weekdays) return RepeatPlace.Day(to.day)
    val weekday = ruleWeekday(to)
    val (nth, last) = weekdayPlace(to)
    // A lone one is where the series starts, whatever it said.
    if (place.days.size == 1 && !from.isOn(place.days[0])) return RepeatPlace.Weekdays(listOf(NthWeekday(nth, weekday)))
    // All of them move as far as the start does, so that any date of the
    // series dragged elsewhere is what lands there.
    // Into another month, by the weeks between if that is less: the last
    // Thursday is one week back from the first.
    val within = nth - weekdayPlace(from).first
    val across = ((to.epochDay - from.epochDay) / 7).toInt()
    val sameMonth = to.year == from.year && to.month == from.month
    val weeks = if (sameMonth || abs(within) <= abs(across)) within else across
    val shift = weekday + 7 - ruleWeekday(from)
    // The one it starts on goes first, to where the start is.
    val (atStart, others) = place.days.partition { from.isOn(it) }
    val moved =
        atStart.map { NthWeekday(if (it.nth == -1 && last) -1 else nth, weekday) } +
            others.map {
                val week = if (it.nth == -1 || it.nth + weeks > 5) -1 else maxOf(it.nth + weeks, 1)
                NthWeekday(week, (it.weekday + shift) % 7)
            }
    val days = moved.fold(emptyList<NthWeekday>()) { taken, day -> taken + freePlace(day, taken) }
    return RepeatPlace.Weekdays(sortedPlaces(if (days.any { to.isOn(it) }) days else days + NthWeekday(nth, weekday)))
}

/** Whether a series starting on [first] falls on [date], its end aside. */
private fun RepeatRule.fallsOn(
    first: CivilDate,
    date: CivilDate,
): Boolean {
    val years = date.year - first.year
    return when (freq) {
        RepeatFreq.Daily -> {
            (date.epochDay - first.epochDay) % interval == 0L
        }

        RepeatFreq.Weekly -> {
            // 1 January 1970 was a Thursday.
            fun week(day: CivilDate) = (day.epochDay + 3 - (weekStart ?: 0)).floorDiv(7L)
            val on = if (weekdays.isEmpty()) ruleWeekday(date) == ruleWeekday(first) else ruleWeekday(date) in weekdays
            on && (week(date) - week(first)) % interval == 0L
        }

        RepeatFreq.Monthly -> {
            (years * 12 + date.month - first.month) % interval == 0 && date.isAt(place ?: RepeatPlace.Day(first.day))
        }

        RepeatFreq.Yearly -> {
            years % interval == 0 && date.month == (month ?: first.month) && date.isAt(place ?: RepeatPlace.Day(first.day))
        }
    }
}

/** How far ahead a rule's dates are looked for. */
private const val LOOK_AHEAD_DAYS = 366L * 40

/** The first date on or after [from] the rule can start on, or null for one no
 *  month has (31 April): RFC 5545 leaves a start its rule leaves out to each
 *  client to read its own way, so the editor never makes one. */
internal fun firstDate(
    rule: RepeatRule,
    from: CivilDate,
): CivilDate? {
    // Every start is one of the rule's own but at a place in the month.
    val place = rule.place.takeIf { rule.freq == RepeatFreq.Monthly || (rule.freq == RepeatFreq.Yearly && rule.month != null) } ?: return from
    // A fifth weekday in February can be 28 years off.
    return (0..LOOK_AHEAD_DAYS).asSequence().map { from.plusDays(it) }.firstOrNull { date ->
        (rule.freq != RepeatFreq.Yearly || date.month == rule.month) && date.isAt(place)
    }
}

/** The next dates, at most [limit], of a series starting on [first], from
 *  [after] on. Dates of its own that a saved series skips are not known here. */
internal fun upcomingDates(
    rule: RepeatRule,
    first: CivilDate,
    limit: Int,
    after: CivilDate = first,
): List<CivilDate> {
    var dates = (0..(after.epochDay - first.epochDay).coerceAtLeast(0) + LOOK_AHEAD_DAYS).asSequence().map { first.plusDays(it) }
    (rule.end as? RepeatEnd.Until)?.let { end -> dates = dates.takeWhile { it <= end.date } }
    dates = dates.filter { rule.fallsOn(first, it) }
    (rule.end as? RepeatEnd.Count)?.let { dates = dates.take(it.count) }
    return dates.filter { it >= after }.take(limit).toList()
}

/** Whether some months or years have no such date (a 31st, 29 February, a
 *  fifth Friday), and so are skipped. */
internal fun skipsDates(
    rule: RepeatRule,
    first: CivilDate,
): Boolean {
    if (rule.freq != RepeatFreq.Monthly && rule.freq != RepeatFreq.Yearly) return false
    return when (val place = rule.place ?: RepeatPlace.Day(first.day)) {
        is RepeatPlace.Weekdays -> place.days.any { it.nth == 5 }
        is RepeatPlace.BusinessDay -> false
        is RepeatPlace.Day -> if (rule.freq == RepeatFreq.Yearly) place.day == 29 && (rule.month ?: first.month) == 2 else place.day > 28
    }
}

/** A stored repeat moved with its series, from starting on [from] to [to]:
 *  weekly days move by as many days, a place in the month becomes the new
 *  start's, as the core moves an existing series'. One that has not moved is
 *  left as it is, even if its rule leaves its start out. */
internal fun alignRepeat(
    value: String,
    from: CivilDate,
    to: CivilDate,
): String {
    var rule = (if (isPlainRepeat(value) || from == to) null else parseRepeat(value)) ?: return value
    val weekday = ruleWeekday(to)
    if (rule.freq == RepeatFreq.Weekly && rule.weekdays.isNotEmpty()) {
        val shift = (to.epochDay - from.epochDay).mod(7L).toInt()
        val days = rule.weekdays.map { (it + shift) % 7 }.toMutableSet()
        // The weeks move with the days, so an every-other-week rule keeps the
        // same weeks.
        if (rule.interval > 1 && rule.weekdays.size > 1) rule = rule.copy(weekStart = ((rule.weekStart ?: 0) + shift) % 7)
        days += weekday
        rule = rule.copy(weekdays = days.sorted())
    }
    rule = rule.copy(place = rule.place?.let { movedPlace(it, from, to) }, month = rule.month?.let { to.month })
    return formatRepeat(rule)
}

/** A rule to start the custom editor from: the one given, or one repeating
 *  as the plain choice does, from the event's first day. */
internal fun initialRule(
    value: String,
    first: CivilDate,
): RepeatRule {
    var rule = parseRepeat(value) ?: RepeatRule(RepeatFreq.Weekly)
    if (rule.freq == RepeatFreq.Weekly && rule.weekdays.isEmpty()) rule = rule.copy(weekdays = listOf(ruleWeekday(first)))
    if (rule.freq == RepeatFreq.Monthly && rule.place == null) rule = rule.copy(place = RepeatPlace.Day(first.day))
    return rule
}

/** The rule repeating by another unit, from the event's first day on: a weekly
 *  one always has that day, and a place chosen in the month is kept between
 *  months and years. */
internal fun withFreq(
    rule: RepeatRule,
    freq: RepeatFreq,
    first: CivilDate,
): RepeatRule =
    when (freq) {
        RepeatFreq.Daily -> {
            rule.copy(freq = freq, month = null)
        }

        RepeatFreq.Weekly -> {
            rule.copy(freq = freq, weekdays = (rule.weekdays + ruleWeekday(first)).distinct().sorted(), month = null)
        }

        RepeatFreq.Monthly -> {
            rule.copy(freq = freq, place = rule.place ?: RepeatPlace.Day(first.day), month = null)
        }

        RepeatFreq.Yearly -> {
            // Every year on the event's own date needs no saying; another day
            // may be one its month does not have, so only the end of the month
            // is kept.
            val kept = rule.place?.takeIf { it !is RepeatPlace.Day || it.day == -1 }
            rule.copy(freq = freq, place = kept, month = kept?.let { first.month })
        }
    }

/** The rule with the parts it leaves to the series' first day said: "every
 *  month" on the 20th is every month on day 20. */
internal fun spelledOut(
    rule: RepeatRule,
    first: CivilDate,
): RepeatRule =
    when {
        rule.freq == RepeatFreq.Weekly && rule.weekdays.isEmpty() -> rule.copy(weekdays = listOf(ruleWeekday(first)))
        rule.freq == RepeatFreq.Monthly && rule.place == null -> rule.copy(place = RepeatPlace.Day(first.day))
        rule.freq == RepeatFreq.Yearly && rule.place == null -> rule.copy(place = RepeatPlace.Day(first.day), month = first.month)
        else -> rule
    }

/** Weekday names, Monday first: 5 January 1970 was a Monday. */
internal fun weekdayNames(style: DateStyle): List<String> = (0 until 7).map { formatDate(localMidnight(CivilDate(1970, 1, 5 + it)) * 1000, style) }

/** Month names, January first. */
internal fun monthNames(): List<String> = (1..12).map { formatDate(localMidnight(CivilDate(1970, it, 1)) * 1000, DateStyle.Month) }

/** The word for which of its weekday in the month: "third", "last". */
internal fun nthKey(nth: Int): String = if (nth in 1..5) "calendar.repeat.nth$nth" else "calendar.repeat.nthLast"

private fun everyKey(freq: RepeatFreq): String =
    when (freq) {
        RepeatFreq.Daily -> "calendar.repeat.everyDays"
        RepeatFreq.Weekly -> "calendar.repeat.everyWeeks"
        RepeatFreq.Monthly -> "calendar.repeat.everyMonths"
        RepeatFreq.Yearly -> "calendar.repeat.everyYears"
    }

/** [text] with where in the month: "Every year on the fourth Thursday of
 *  November". */
private fun describePlace(
    text: String,
    place: RepeatPlace,
    month: Int?,
    t: (String, Map<String, Any?>) -> String,
): String {
    val placed =
        when (place) {
            is RepeatPlace.Day -> {
                if (place.day != -1) {
                    if (month == null) return t("calendar.repeat.summaryOnMonthDay", mapOf("rule" to text, "day" to place.day))
                    // A leap year, so 29 February is a date in it.
                    val date = formatDate(localMidnight(CivilDate(2028, month, place.day)) * 1000, DateStyle.YearlyDay)
                    return t("calendar.repeat.summaryOnDate", mapOf("rule" to text, "date" to date))
                }
                t("calendar.repeat.summaryLastDay", mapOf("rule" to text))
            }

            is RepeatPlace.BusinessDay -> {
                t(if (place.nth == 1) "calendar.repeat.summaryFirstBusinessDay" else "calendar.repeat.summaryLastBusinessDay", mapOf("rule" to text))
            }

            is RepeatPlace.Weekdays -> {
                val names = weekdayNames(DateStyle.WeekdayLong)
                val days =
                    sortedPlaces(place.days).joinToString(", ") {
                        t("calendar.repeat.nthWeekday", mapOf("nth" to t(nthKey(it.nth), emptyMap()), "weekday" to names[it.weekday]))
                    }
                t("calendar.repeat.summaryOnNthWeekdays", mapOf("rule" to text, "days" to days))
            }
        }
    return if (month == null) placed else t("calendar.repeat.summaryInMonth", mapOf("rule" to placed, "month" to monthNames()[month - 1]))
}

/** The rule in words: "Every 2 weeks on Mon, Wed, until Jun 30, 2027". */
internal fun describeRepeat(
    rule: RepeatRule,
    t: (String, Map<String, Any?>) -> String,
): String {
    var text = t(everyKey(rule.freq), mapOf("count" to rule.interval))
    val place = rule.place
    if (rule.freq == RepeatFreq.Weekly && rule.weekdays.isNotEmpty()) {
        val names = weekdayNames(DateStyle.Weekday)
        text = t("calendar.repeat.summaryOnDays", mapOf("rule" to text, "days" to rule.weekdays.sorted().joinToString(", ") { names[it] }))
    }
    if (place != null && (rule.freq == RepeatFreq.Monthly || rule.freq == RepeatFreq.Yearly)) {
        text = describePlace(text, place, rule.month.takeIf { rule.freq == RepeatFreq.Yearly }, t)
    }
    when (val end = rule.end) {
        is RepeatEnd.Count -> {
            text = t("calendar.repeat.summaryCount", mapOf("rule" to text, "count" to end.count))
        }

        is RepeatEnd.Until -> {
            text = t("calendar.repeat.summaryUntil", mapOf("rule" to text, "date" to formatDate(localMidnight(end.date) * 1000, DateStyle.MonthDayYear)))
        }

        RepeatEnd.Never -> {}
    }
    return text
}
