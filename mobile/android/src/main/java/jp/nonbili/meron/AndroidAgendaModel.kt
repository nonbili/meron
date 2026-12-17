package jp.nonbili.meron

import jp.nonbili.meron.shared.CalendarItem
import jp.nonbili.meron.shared.TaskSummary
import org.json.JSONArray
import org.json.JSONObject

private const val DAY_SECONDS = 86_400L

/** What the agenda widget shows, as its configure screen saved it. */
internal data class AgendaSettings(
    val events: Boolean = true,
    val tasks: Boolean = true,
    val undatedTasks: Boolean = false,
    val feeds: Boolean = true,
    /** The feed sources listed, each in a section of its own: RSS account
     *  ids, or an account id and one of its feed folders (see
     *  [agendaFeedScope]). Empty for every feed in one section. */
    val feedScopes: List<String> = emptyList(),
    /** Articles listed per source. */
    val feedCount: Int = DEFAULT_AGENDA_FEED_COUNT,
    /** Today and the days after it: 1, 3 or 7. */
    val days: Int = 1,
    val header: Boolean = true,
    val twoLines: Boolean = false,
    val opacity: Int = AndroidUnreadWidget.DEFAULT_OPACITY,
    val colors: WidgetColors = WidgetColors.System,
    /** A percentage of the layouts' text sizes; see [WIDGET_TEXT_SCALES]. */
    val textScale: Int = DEFAULT_WIDGET_TEXT_SCALE,
)

internal fun AgendaSettings.toJson(): String =
    JSONObject()
        .put("events", events)
        .put("tasks", tasks)
        .put("undated_tasks", undatedTasks)
        .put("feeds", feeds)
        .put("feed_scopes", JSONArray(feedScopes))
        .put("feed_count", feedCount.coerceIn(AGENDA_FEED_COUNTS))
        .put("days", days)
        .put("header", header)
        .put("two_lines", twoLines)
        .put("opacity", opacity.coerceIn(0, 100))
        .put("colors", colors.storageValue)
        .put("text_scale", widgetTextScale(textScale))
        .toString()

/** Settings saved by [toJson]; a missing or unknown value keeps its default. */
internal fun agendaSettingsFromJson(raw: String): AgendaSettings {
    val defaults = AgendaSettings()
    return runCatching {
        val json = JSONObject(raw)
        AgendaSettings(
            events = json.optBoolean("events", defaults.events),
            tasks = json.optBoolean("tasks", defaults.tasks),
            undatedTasks = json.optBoolean("undated_tasks", defaults.undatedTasks),
            feeds = json.optBoolean("feeds", defaults.feeds),
            feedScopes =
                json.optJSONArray("feed_scopes")?.let { scopes -> List(scopes.length()) { scopes.getString(it) } }
                    // Saved when a widget followed a single source.
                    ?: listOf(json.optString("feed_scope")).filter { it != AGENDA_ALL_FEEDS },
            feedCount = json.optInt("feed_count", defaults.feedCount).coerceIn(AGENDA_FEED_COUNTS),
            days = json.optInt("days", defaults.days).takeIf { it in AGENDA_DAY_CHOICES } ?: defaults.days,
            header = json.optBoolean("header", defaults.header),
            twoLines = json.optBoolean("two_lines", defaults.twoLines),
            opacity = json.optInt("opacity", defaults.opacity).coerceIn(0, 100),
            colors = WidgetColors.fromStorage(json.optString("colors", defaults.colors.storageValue)),
            textScale = widgetTextScale(json.optInt("text_scale", defaults.textScale)),
        )
    }.getOrDefault(defaults)
}

/** Every feed of every RSS account. */
internal const val AGENDA_ALL_FEEDS = ""

internal const val DEFAULT_AGENDA_FEED_COUNT = 10

/** How many articles per source the configure screen offers. */
internal val AGENDA_FEED_COUNTS = 1..20

/** Articles listed over all sources: they travel in one binder transaction. */
private const val FEED_TOTAL_LIMIT = 100

/** Articles each of [sources] sources lists when [count] were asked for:
 *  fewer once there are so many sources that the list would grow too long. */
internal fun agendaFeedLimit(
    count: Int,
    sources: Int,
): Int = count.coerceAtMost(FEED_TOTAL_LIMIT / sources.coerceAtLeast(1)).coerceAtLeast(1)

/** The [selected] scopes after the configure screen's [scope] is tapped, in
 *  the order it offers them ([offered]). Every feed excludes the rest, and is
 *  what remains once nothing else is picked. Scopes no longer offered drop out. */
internal fun toggleAgendaFeedScope(
    selected: List<String>,
    scope: String,
    offered: List<String>,
): List<String> {
    if (scope == AGENDA_ALL_FEEDS) return emptyList()
    val picked = if (scope in selected) selected - scope else selected + scope
    return offered.filter { it in picked }
}

/** The range choices the configure screen offers. */
internal val AGENDA_DAY_CHOICES = listOf(1, 3, 7)

/** A feed scope naming one feed folder of an account, or the whole account
 *  when [folder] is empty. Folder names may hold "/", so a newline splits. */
internal fun agendaFeedScope(
    accountId: String,
    folder: String = "",
): String = if (folder.isEmpty()) accountId else "$accountId\n$folder"

/** The account and folder ("" for all of its feeds) a scope names, or null
 *  for [AGENDA_ALL_FEEDS]. */
internal fun parseAgendaFeedScope(scope: String): Pair<String, String>? {
    if (scope == AGENDA_ALL_FEEDS) return null
    val split = scope.indexOf('\n')
    return if (split < 0) scope to "" else scope.substring(0, split) to scope.substring(split + 1)
}

/** The "All" timeline of an RSS account's feeds (`<account>#rss#all`), or of
 *  one feed folder's (`<account>#rss#all.<folder, base64url>`), as the core
 *  names it. */
internal fun agendaAllFeedsThreadId(
    accountId: String,
    folder: String,
): String = if (folder.isEmpty()) "$accountId#rss#all" else "$accountId#rss#all.${base64UrlNoPadding(folder.encodeToByteArray())}"

/** Base64url without padding: java.util.Base64 needs API 26, android.util's
 *  does nothing in unit tests. */
internal fun base64UrlNoPadding(bytes: ByteArray): String {
    val alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
    val out = StringBuilder()
    var i = 0
    while (i < bytes.size) {
        val b0 = bytes[i].toInt() and 0xFF
        val b1 = if (i + 1 < bytes.size) bytes[i + 1].toInt() and 0xFF else 0
        val b2 = if (i + 2 < bytes.size) bytes[i + 2].toInt() and 0xFF else 0
        val chunk = (b0 shl 16) or (b1 shl 8) or b2
        val chars = minOf(4, (bytes.size - i) * 8 / 6 + 1)
        for (k in 0 until chars) out.append(alphabet[(chunk shr (18 - 6 * k)) and 0x3F])
        i += 3
    }
    return out.toString()
}

internal enum class AgendaKind { EVENT, TASK }

/** One event or task on one day of the agenda. */
internal data class AgendaEntry(
    val key: String,
    val kind: AgendaKind,
    val title: String,
    /** A location, or a task's list. */
    val detail: String,
    /** Epoch seconds the entry starts that day, or null for one without a
     *  time there: an all-day event, a day-long stretch of a longer one, or a
     *  task due on the day. */
    val time: Long?,
    /** A task past due (its time today, or a day before today): when it
     *  was due. Such a task shows on today. */
    val overdueSince: Long? = null,
)

/** One day of the agenda. [offset] is 0 for today. */
internal data class AgendaDay(
    val offset: Int,
    val entries: List<AgendaEntry>,
)

/**
 * Lays [events] and open [tasks] out by day. [dayStarts] holds the local
 * midnight of each shown day and of the day after the last; [utcDates] the
 * same dates' UTC midnights, which is how all-day events name their dates.
 * Events already over by [now] are left out, and tasks due before today land
 * on today, overdue. Days with nothing on them are left out.
 */
internal fun agendaDays(
    events: List<CalendarItem>,
    tasks: List<TaskSummary>,
    taskListTitles: Map<String, String>,
    now: Long,
    dayStarts: List<Long>,
    utcDates: List<Long>,
): List<AgendaDay> {
    val dayCount = dayStarts.size - 1
    val today = dayStarts.first()
    return (0 until dayCount).mapNotNull { offset ->
        val dayStart = dayStarts[offset]
        val dayEnd = dayStarts[offset + 1]
        val onDay =
            events.mapNotNull { event -> eventEntry(event, dayStart, dayEnd, utcDates[offset], now) } +
                tasks.mapNotNull { task ->
                    if (task.done || task.dueAt <= 0) return@mapNotNull null
                    // As the app counts it: a timed task once its time has
                    // passed, a day-only one once its day has.
                    val overdue = task.dueAt < if (task.dueHasTime) now else today
                    val due = if (task.dueAt < today) offset == 0 else task.dueAt in dayStart until dayEnd
                    if (!due) return@mapNotNull null
                    AgendaEntry(
                        key = "task:${task.id}",
                        kind = AgendaKind.TASK,
                        title = task.title,
                        detail = taskListTitles[task.listId].orEmpty(),
                        // A task due on an earlier day shows that day, not a time.
                        time = task.dueAt.takeIf { task.dueHasTime && task.dueAt >= today },
                        overdueSince = task.dueAt.takeIf { overdue },
                    )
                }
        // Overdue tasks first, then untimed entries, then by time.
        val sorted = onDay.sortedWith(compareBy({ it.overdueSince == null }, { it.time != null }, { it.time ?: it.overdueSince ?: 0L }))
        sorted.takeIf { it.isNotEmpty() }?.let { AgendaDay(offset, it) }
    }
}

private fun eventEntry(
    event: CalendarItem,
    dayStart: Long,
    dayEnd: Long,
    utcDate: Long,
    now: Long,
): AgendaEntry? {
    val time: Long?
    if (event.allDay) {
        if (!(event.start <= utcDate && utcDate < maxOf(event.end, event.start + DAY_SECONDS))) return null
        time = null
    } else {
        // A moment (no length) is on the day it happens, until it has.
        val end = if (event.end <= event.start) event.start + 1 else event.end
        if (event.start >= dayEnd || end <= dayStart || end <= now) return null
        // A day a longer event covers whole is all-day there.
        time = if (event.start <= dayStart && end >= dayEnd) null else maxOf(event.start, dayStart)
    }
    return AgendaEntry(
        key = "event:${event.key.ifBlank { event.id }}:$dayStart",
        kind = AgendaKind.EVENT,
        title = event.title,
        detail = event.location,
        time = time,
    )
}

/** The key the app's calendar filter hides an event by (see the ui module's
 *  `calendarKey`): its synced calendar, or "local" for one on this device. */
internal fun agendaVisibleEvents(
    events: List<CalendarItem>,
    hiddenCalendars: Set<String>,
): List<CalendarItem> = if (hiddenCalendars.isEmpty()) events else events.filter { it.calendar.ifBlank { "local" } !in hiddenCalendars }

/** Open tasks with no due date, in their lists' order. */
internal fun agendaUndatedTasks(
    tasks: List<TaskSummary>,
    taskListTitles: Map<String, String>,
): List<AgendaEntry> =
    tasks
        .filter { !it.done && it.dueAt <= 0 }
        .map {
            AgendaEntry(
                key = "task:${it.id}",
                kind = AgendaKind.TASK,
                title = it.title,
                detail = taskListTitles[it.listId].orEmpty(),
                time = null,
            )
        }
