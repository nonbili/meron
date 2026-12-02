package jp.nonbili.meron.ui

import jp.nonbili.meron.shared.CalendarItem

/**
 * A calendar date with no zone, for the month grid. Mirrors desktop's
 * lib/calendarGrid.ts: days are local dates; the core sends all-day items as
 * UTC midnights (end exclusive) and timed ones as instants, so the two are
 * placed on days differently.
 */
internal data class CivilDate(
    val year: Int,
    val month: Int,
    val day: Int,
) : Comparable<CivilDate> {
    /** Days since 1970-01-01. */
    val epochDay: Long
        get() = daysFromCivil(year, month, day)

    /** 0 Sunday … 6 Saturday. */
    val weekday: Int
        get() = ((epochDay + 4).mod(7L)).toInt()

    /** This date's UTC midnight, as the core stores all-day bounds. */
    val utcSeconds: Long
        get() = epochDay * DAY_SECONDS

    fun plusDays(days: Long): CivilDate = fromEpochDay(epochDay + days)

    override fun compareTo(other: CivilDate): Int = epochDay.compareTo(other.epochDay)

    companion object {
        fun fromEpochDay(epochDay: Long): CivilDate {
            val (year, month, day) = civilFromDays(epochDay)
            return CivilDate(year, month, day)
        }

        /** The calendar date a UTC midnight names. */
        fun ofUtcSeconds(epochSeconds: Long): CivilDate = fromEpochDay(epochSeconds.floorDiv(DAY_SECONDS))
    }
}

internal const val DAY_SECONDS = 86_400L

/** The six weeks a month view shows for [year]/[month], starting on
 *  [weekStart] (0 Sunday … 6 Saturday). Always 42 days. */
internal fun monthGrid(
    year: Int,
    month: Int,
    weekStart: Int = 0,
): List<CivilDate> {
    val first = CivilDate(year, month, 1)
    val offset = (first.weekday - weekStart).mod(7)
    val start = first.plusDays(-offset.toLong())
    return List(42) { start.plusDays(it.toLong()) }
}

/** The ISO 8601 week number (1–53) of [day]: weeks start on Monday, and
 *  week 1 is the one holding the year's first Thursday. Mirrors desktop's
 *  isoWeek. */
internal fun isoWeek(day: CivilDate): Int {
    // The Thursday of this ISO week decides its year.
    val thursday = day.plusDays((3 - (day.weekday + 6).mod(7)).toLong())
    return ((thursday.epochDay - CivilDate(thursday.year, 1, 1).epochDay) / 7).toInt() + 1
}

/** The ISO week number to label a row of seven days with, whichever day it
 *  starts on: its middle day falls in the ISO week holding most of the row. */
internal fun rowWeekNumber(row: List<CivilDate>): Int = isoWeek(row[minOf(3, row.lastIndex)])

/** The month [months] after [year]/[month]. */
internal fun shiftMonth(
    year: Int,
    month: Int,
    months: Int,
): Pair<Int, Int> {
    val index = year * 12 + (month - 1) + months
    return index.floorDiv(12) to index.mod(12) + 1
}

/**
 * Whether [item] happens on local [day]. [localMidnight] is the epoch second
 * a local date starts at (see [epochSecondsForLocalDate]), passed in so this
 * stays testable.
 */
internal fun occursOn(
    item: CalendarItem,
    day: CivilDate,
    localMidnight: (CivilDate) -> Long,
): Boolean {
    if (item.allDay) {
        val date = day.utcSeconds
        return item.start <= date && date < maxOf(item.end, item.start + DAY_SECONDS)
    }
    val dayStart = localMidnight(day)
    val dayEnd = localMidnight(day.plusDays(1))
    if (item.end <= item.start) return item.start in dayStart until dayEnd
    return item.start < dayEnd && item.end > dayStart
}

/** The range `calendar.events` is asked for a grid: a day either side, for
 *  all-day items in zones east or west of UTC. */
internal fun gridRange(
    days: List<CivilDate>,
    localMidnight: (CivilDate) -> Long,
): Pair<Long, Long> = localMidnight(days.first()) - DAY_SECONDS to localMidnight(days.last().plusDays(1)) + DAY_SECONDS
