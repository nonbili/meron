package jp.nonbili.meron

import android.app.AlarmManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Typeface
import android.text.SpannableString
import android.text.Spanned
import android.text.format.DateUtils
import android.text.style.StyleSpan
import android.view.View
import android.widget.RemoteViews
import androidx.core.widget.RemoteViewsCompat
import jp.nonbili.meron.shared.AccountSummary
import jp.nonbili.meron.shared.CalendarItem
import jp.nonbili.meron.shared.MessageBody
import jp.nonbili.meron.shared.TaskSummary
import jp.nonbili.meron.shared.accountSummaryIsRss
import jp.nonbili.meron.shared.coreErrorMessage
import jp.nonbili.meron.shared.parseAccountListResponse
import jp.nonbili.meron.shared.parseCalendarEventsResponse
import jp.nonbili.meron.shared.parseFolderListResponse
import jp.nonbili.meron.shared.parseTaskListsResponse
import jp.nonbili.meron.shared.parseTasksResponse
import jp.nonbili.meron.shared.parseThreadReadPage
import org.json.JSONObject
import java.util.Calendar
import java.util.TimeZone

/** Home-screen widget listing what is coming up: events, tasks, and the
 *  latest feed articles. */
class AndroidAgendaWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        AndroidUnreadWidget.refreshAsync(context, goAsync())
    }

    override fun onDeleted(
        context: Context,
        appWidgetIds: IntArray,
    ) {
        AndroidAgendaWidget.forget(context, appWidgetIds)
    }
}

/** A feed scope the configure screen offers, with the name it shows. */
internal data class AgendaFeedChoice(
    val scope: String,
    val label: String,
)

/** The agenda widget's settings, reads and drawing. Refreshed from
 *  [AndroidUnreadWidget.refreshAsync], so every trigger that recounts unread
 *  mail redraws it too, on the same thread. */
object AndroidAgendaWidget {
    private const val PREFS = "meron_agenda_widget"

    private const val VIEW_TYPES = 2

    /** Entries listed per day, and of undated tasks: the whole collection
     *  travels in one binder transaction, so a long backlog must not grow it
     *  without end. The rest show as a "+N" row. */
    private const val GROUP_LIMIT = 20

    /** The app's settings store and its hidden-calendar set (the ui module's
     *  HIDDEN_CALENDARS_PREF), which the widget follows as the calendar does. */
    private const val APP_PREFS = "meron_app"
    private const val HIDDEN_CALENDARS_PREF = "hidden_calendars_v1"

    internal fun settings(
        context: Context,
        appWidgetId: Int,
    ): AgendaSettings = prefs(context).getString(key(appWidgetId), null)?.let(::agendaSettingsFromJson) ?: AgendaSettings()

    internal fun save(
        context: Context,
        appWidgetId: Int,
        settings: AgendaSettings,
    ) {
        prefs(context).edit().putString(key(appWidgetId), settings.toJson()).apply()
    }

    fun forget(
        context: Context,
        appWidgetIds: IntArray,
    ) {
        prefs(context).edit().apply { appWidgetIds.forEach { remove(key(it)) } }.apply()
    }

    /** Feed scopes for the configure screen: every feed, then each RSS
     *  account (when there is more than one) and each of its feed folders. */
    internal fun feedChoices(
        context: Context,
        allFeedsLabel: String,
    ): List<AgendaFeedChoice> {
        val accounts = AndroidUnreadWidget.listAccounts(context).filter(::accountSummaryIsRss)
        if (accounts.isEmpty()) return emptyList()
        return buildList {
            add(AgendaFeedChoice(AGENDA_ALL_FEEDS, allFeedsLabel))
            accounts.forEach { account ->
                val name = accountName(account)
                if (accounts.size > 1) add(AgendaFeedChoice(agendaFeedScope(account.id), name))
                feedFolders(account.id).orEmpty().forEach { folder ->
                    add(AgendaFeedChoice(agendaFeedScope(account.id, folder), if (accounts.size > 1) "$name / $folder" else folder))
                }
            }
        }
    }

    /** Redraws every placed agenda widget. Runs on the unread widgets'
     *  thread, so it never races them for the core. */
    internal fun refresh(context: Context) {
        val manager = AppWidgetManager.getInstance(context)
        val ids = manager.getAppWidgetIds(ComponentName(context, AndroidAgendaWidgetProvider::class.java))
        if (ids.isEmpty()) return
        scheduleMidnight(context)
        // A failed read leaves the widget as it was rather than blank.
        if (!AndroidUnreadWidget.ensureCore(context)) return
        val local = localizedAppContext(context)
        val hidden =
            context
                .getSharedPreferences(APP_PREFS, Context.MODE_PRIVATE)
                .getStringSet(HIDDEN_CALENDARS_PREF, emptySet())
                .orEmpty()
                .filter { it.isNotBlank() }
                .toSet()
        val reads = Reads(hidden)
        ids.forEach { id ->
            val settings = settings(context, id)
            val agenda = reads.agenda(settings) ?: return@forEach
            val style = WidgetStyle.of(local, settings.colors, settings.textScale)
            val views = widgetViews(local, settings, style, agenda)
            RemoteViewsCompat.setRemoteAdapter(
                local,
                views,
                id,
                R.id.widget_list,
                RemoteViewsCompat.RemoteCollectionItems
                    .Builder()
                    .setHasStableIds(true)
                    .setViewTypeCount(VIEW_TYPES)
                    .apply { rows(local, settings, style, agenda).forEach { (rowId, row) -> addItem(rowId, row) } }
                    .build(),
            )
            manager.updateAppWidget(id, views)
        }
    }

    /** Everything one agenda widget shows. */
    private class Agenda(
        val days: List<AgendaDay>,
        val undated: List<AgendaEntry>,
        val feeds: List<FeedSection>,
        val dayStarts: List<Long>,
    )

    /** One feed source's newest articles; [title] is empty for every feed. */
    private class FeedSection(
        val scope: String,
        val title: String,
        val articles: List<MessageBody>,
    )

    /** The store as one refresh reads it: widgets sharing a source read it once. */
    private class Reads(
        private val hiddenCalendars: Set<String>,
    ) {
        private var events: Pair<Int, List<CalendarItem>>? = null
        private var tasks: Pair<List<TaskSummary>, Map<String, String>>? = null
        private val feeds = HashMap<Pair<String, Int>, List<MessageBody>>()
        private val folders = HashMap<String, List<String>>()
        private val accounts: List<AccountSummary>? by lazy {
            val response = MeronCoreNative.invokeJson(AndroidUnreadWidget.requestJson(1, "account.list"))
            if (coreErrorMessage(response) != null) null else parseAccountListResponse(response)
        }

        fun agenda(settings: AgendaSettings): Agenda? {
            val now = System.currentTimeMillis() / 1000
            val dayStarts = localDayStarts(now, settings.days)
            val utcDates = utcDatesOf(dayStarts)
            val events = if (settings.events) eventsFor(dayStarts) ?: return null else emptyList()
            val (tasks, listTitles) =
                if (settings.tasks || settings.undatedTasks) taskRead() ?: return null else emptyList<TaskSummary>() to emptyMap()
            val dated = if (settings.tasks) tasks else emptyList()
            val feeds = if (settings.feeds) feedSections(settings) ?: return null else emptyList()
            return Agenda(
                days = if (settings.events || settings.tasks) agendaDays(events, dated, listTitles, now, dayStarts, utcDates) else emptyList(),
                undated = if (settings.undatedTasks) agendaUndatedTasks(tasks, listTitles) else emptyList(),
                feeds = feeds,
                dayStarts = dayStarts,
            )
        }

        /** Events from today to the widest range any widget asks for, a day
         *  either side for all-day events in zones off UTC. */
        private fun eventsFor(dayStarts: List<Long>): List<CalendarItem>? {
            val days = dayStarts.size - 1
            events?.let { (readDays, read) -> if (readDays >= days) return read }
            val params =
                JSONObject()
                    .put("from", dayStarts.first() - DateUtils.DAY_IN_MILLIS / 1000)
                    .put("to", dayStarts.last() + DateUtils.DAY_IN_MILLIS / 1000)
                    .put("include_tasks", false)
            val response = MeronCoreNative.invokeJson(AndroidUnreadWidget.requestJson(2, "calendar.events", params))
            if (coreErrorMessage(response) != null) return null
            return agendaVisibleEvents(parseCalendarEventsResponse(response), hiddenCalendars).also { events = days to it }
        }

        private fun taskRead(): Pair<List<TaskSummary>, Map<String, String>>? {
            tasks?.let { return it }
            val response = MeronCoreNative.invokeJson(AndroidUnreadWidget.requestJson(3, "tasks.lists"))
            if (coreErrorMessage(response) != null) return null
            val lists = parseTaskListsResponse(response).lists
            val items =
                lists.flatMap { list ->
                    val params = JSONObject().put("list_id", list.id).put("include_completed", false)
                    val itemsResponse = MeronCoreNative.invokeJson(AndroidUnreadWidget.requestJson(4, "tasks.items", params))
                    if (coreErrorMessage(itemsResponse) != null) return null
                    parseTasksResponse(itemsResponse)
                }
            return (items to lists.associate { it.id to it.title }).also { tasks = it }
        }

        /** A section per feed source the widget follows, or null when a read
         *  failed. Sources whose account or folder is gone are left out; with
         *  none left it falls back to every feed, as the configure screen
         *  shows it. */
        private fun feedSections(settings: AgendaSettings): List<FeedSection>? {
            val rss = (accounts ?: return null).filter(::accountSummaryIsRss)
            val targets =
                settings.feedScopes.mapNotNull { scope ->
                    val (accountId, folder) = parseAgendaFeedScope(scope) ?: return@mapNotNull null
                    val account = rss.firstOrNull { it.id == accountId } ?: return@mapNotNull null
                    if (folder.isNotEmpty() && folder !in (foldersOf(accountId) ?: return null)) return@mapNotNull null
                    Triple(scope, account, folder)
                }
            val limit = agendaFeedLimit(settings.feedCount, targets.size)
            if (targets.isEmpty()) {
                val articles = articlesFor(AGENDA_ALL_FEEDS, rss.map { it.id to "" }, limit) ?: return null
                return listOf(FeedSection(AGENDA_ALL_FEEDS, "", articles))
            }
            // Two accounts may have folders of the same name.
            val named = targets.distinctBy { (_, account) -> account.id }.size > 1
            return targets.map { (scope, account, folder) ->
                val title =
                    when {
                        folder.isEmpty() -> accountName(account)
                        named -> "${accountName(account)} / $folder"
                        else -> folder
                    }
                FeedSection(scope, title, articlesFor(scope, listOf(account.id to folder), limit) ?: return null)
            }
        }

        private fun foldersOf(accountId: String): List<String>? = folders[accountId] ?: feedFolders(accountId)?.also { folders[accountId] = it }

        /** The [limit] newest articles over [sources], which [scope] names. */
        private fun articlesFor(
            scope: String,
            sources: List<Pair<String, String>>,
            limit: Int,
        ): List<MessageBody>? {
            feeds[scope to limit]?.let { return it }
            return sources
                .flatMap { (accountId, folder) -> latestArticles(accountId, folder, limit) ?: return null }
                .sortedByDescending { it.dateEpochSeconds }
                .take(limit)
                .also { feeds[scope to limit] = it }
        }

        /** The newest articles of an account's feeds, or of one feed folder's,
         *  read from its "All" timeline: the core serves that for any number
         *  of feeds, so no feed list is read to find it. */
        private fun latestArticles(
            accountId: String,
            folder: String,
            limit: Int,
        ): List<MessageBody>? {
            val params = JSONObject().put("thread_id", agendaAllFeedsThreadId(accountId, folder)).put("limit", limit)
            val page = MeronCoreNative.invokeJson(AndroidUnreadWidget.requestJson(5, "rss.thread", params))
            if (coreErrorMessage(page) != null) return null
            return parseThreadReadPage(page).messages
        }
    }

    private fun widgetViews(
        context: Context,
        settings: AgendaSettings,
        style: WidgetStyle,
        agenda: Agenda,
    ): RemoteViews =
        RemoteViews(context.packageName, R.layout.agenda_widget).apply {
            setInt(R.id.widget_background, "setImageAlpha", settings.opacity * 255 / 100)
            style.background(this)
            style.icon(this, R.id.widget_icon) { foreground }
            style.text(this, R.id.widget_title, 15f) { foreground }
            style.text(this, R.id.widget_count, 15f) { foreground }
            style.text(this, R.id.widget_list_empty, 14f) { secondary }
            setViewVisibility(R.id.widget_header, if (settings.header) View.VISIBLE else View.GONE)
            val today = agenda.dayStarts.first() * 1000
            setTextViewText(
                R.id.widget_title,
                DateUtils.formatDateTime(context, today, DateUtils.FORMAT_SHOW_WEEKDAY or DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_NO_YEAR),
            )
            val todayCount =
                agenda.days
                    .firstOrNull { it.offset == 0 }
                    ?.entries
                    ?.size ?: 0
            setTextViewText(R.id.widget_count, todayCount.toString())
            setViewVisibility(R.id.widget_count, if (settings.events || settings.tasks) View.VISIBLE else View.GONE)
            setTextViewText(R.id.widget_list_empty, context.getString(R.string.calendar_nothing_scheduled))
            setEmptyView(R.id.widget_list, R.id.widget_list_empty)
            setOnClickPendingIntent(R.id.widget_header, AndroidNotificationService.openAppIntent(context))
            setPendingIntentTemplate(R.id.widget_list, AndroidNotificationService.openAppIntent(context))
        }

    /** The list's rows, each with an id stable across refreshes. */
    private fun rows(
        context: Context,
        settings: AgendaSettings,
        style: WidgetStyle,
        agenda: Agenda,
    ): List<Pair<Long, RemoteViews>> =
        buildList {
            fun section(
                key: String,
                label: String,
            ) = add("section:$key".hashCode().toLong() to sectionRow(context, style, label))
            if ((settings.events || settings.tasks) && agenda.days.isEmpty()) {
                section("day:0", dayLabel(context, agenda.dayStarts, 0))
                add("nothing".hashCode().toLong() to messageRow(context, style, context.getString(R.string.calendar_nothing_scheduled)))
            }

            fun capped(
                key: String,
                entries: List<AgendaEntry>,
            ) {
                entries.take(GROUP_LIMIT).forEach { add("$key:${it.key}".hashCode().toLong() to entryRow(context, settings, style, it)) }
                val more = entries.size - GROUP_LIMIT
                if (more > 0) add("more:$key".hashCode().toLong() to messageRow(context, style, "+$more"))
            }
            agenda.days.forEach { day ->
                section("day:${day.offset}", dayLabel(context, agenda.dayStarts, day.offset))
                capped("day:${day.offset}", day.entries)
            }
            if (agenda.undated.isNotEmpty()) {
                section("undated", context.getString(R.string.tasks_no_due_date))
                capped("undated", agenda.undated)
            }
            agenda.feeds.filter { it.articles.isNotEmpty() }.forEach { feed ->
                section("feeds:${feed.scope}", feed.title.ifEmpty { context.getString(R.string.feeds_all_feeds) })
                // An article may be in two sections: an account's and its folder's.
                feed.articles.forEach {
                    add("article:${feed.scope}:${it.id}".hashCode().toLong() to articleRow(context, settings, style, it, agenda.dayStarts.first()))
                }
            }
        }

    private fun dayLabel(
        context: Context,
        dayStarts: List<Long>,
        offset: Int,
    ): String =
        when (offset) {
            0 -> context.getString(R.string.calendar_today)
            1 -> context.getString(R.string.scheduled_tomorrow)
            else -> DateUtils.formatDateTime(context, dayStarts[offset] * 1000, DateUtils.FORMAT_SHOW_WEEKDAY or DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_NO_YEAR or DateUtils.FORMAT_ABBREV_ALL)
        }

    private fun sectionRow(
        context: Context,
        style: WidgetStyle,
        label: String,
    ): RemoteViews =
        RemoteViews(context.packageName, R.layout.agenda_widget_section).apply {
            setTextViewText(R.id.widget_section_label, label)
            style.text(this, R.id.widget_section_label, 12f) { secondary }
        }

    private fun messageRow(
        context: Context,
        style: WidgetStyle,
        text: String,
    ): RemoteViews =
        itemRow(context, style, twoLines = false).apply {
            setViewVisibility(R.id.widget_item_icon, View.INVISIBLE)
            setTextViewText(R.id.widget_item_time, "")
            setTextViewText(R.id.widget_item_title, text)
            style.color(this, R.id.widget_item_title, "setTextColor") { secondary }
            setTextViewText(R.id.widget_item_detail, "")
            setViewVisibility(R.id.widget_item_detail, View.GONE)
        }

    private fun entryRow(
        context: Context,
        settings: AgendaSettings,
        style: WidgetStyle,
        entry: AgendaEntry,
    ): RemoteViews =
        itemRow(context, style, settings.twoLines).apply {
            setImageViewResource(R.id.widget_item_icon, if (entry.kind == AgendaKind.EVENT) R.drawable.ic_widget_event else R.drawable.ic_widget_task)
            val time =
                when {
                    entry.time != null -> DateUtils.formatDateTime(context, entry.time * 1000, DateUtils.FORMAT_SHOW_TIME)
                    entry.overdueSince != null -> shortDate(context, entry.overdueSince)
                    entry.kind == AgendaKind.EVENT -> context.getString(R.string.invite_all_day)
                    else -> ""
                }
            setTextViewText(R.id.widget_item_time, time)
            if (entry.overdueSince != null) style.color(this, R.id.widget_item_time, "setTextColor") { overdue }
            setTextViewText(R.id.widget_item_title, entry.title)
            setTextViewText(R.id.widget_item_detail, entry.detail)
            if (entry.detail.isEmpty()) setViewVisibility(R.id.widget_item_detail, View.GONE)
            setOnClickFillInIntent(R.id.widget_item_root, Intent())
        }

    private fun articleRow(
        context: Context,
        settings: AgendaSettings,
        style: WidgetStyle,
        article: MessageBody,
        todayStart: Long,
    ): RemoteViews =
        itemRow(context, style, settings.twoLines).apply {
            setImageViewResource(R.id.widget_item_icon, R.drawable.ic_widget_feed)
            val date = article.dateEpochSeconds
            val time =
                when {
                    date <= 0 -> ""
                    date >= todayStart -> DateUtils.formatDateTime(context, date * 1000, DateUtils.FORMAT_SHOW_TIME)
                    else -> shortDate(context, date)
                }
            setTextViewText(R.id.widget_item_time, time)
            // Unread articles stand out, as in the app's lists.
            val title =
                if (article.unread) {
                    SpannableString(article.subject).apply { setSpan(StyleSpan(Typeface.BOLD), 0, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) }
                } else {
                    article.subject
                }
            setTextViewText(R.id.widget_item_title, title)
            setTextViewText(R.id.widget_item_detail, article.from)
            if (article.from.isEmpty()) setViewVisibility(R.id.widget_item_detail, View.GONE)
            setOnClickFillInIntent(R.id.widget_item_root, Intent())
        }

    /** One row layout either way, so the list keeps one view type for items:
     *  one line hides the detail. The host reuses row views across items, so
     *  everything a row may change is set back here first. */
    private fun itemRow(
        context: Context,
        style: WidgetStyle,
        twoLines: Boolean,
    ): RemoteViews =
        RemoteViews(context.packageName, R.layout.agenda_widget_item).apply {
            setViewVisibility(R.id.widget_item_detail, if (twoLines) View.VISIBLE else View.GONE)
            setViewVisibility(R.id.widget_item_icon, View.VISIBLE)
            style.icon(this, R.id.widget_item_icon) { secondary }
            style.text(this, R.id.widget_item_time, 13f) { secondary }
            style.text(this, R.id.widget_item_title, 14f) { foreground }
            style.text(this, R.id.widget_item_detail, 12f) { secondary }
        }

    private fun shortDate(
        context: Context,
        epochSeconds: Long,
    ): String = DateUtils.formatDateTime(context, epochSeconds * 1000, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_MONTH or DateUtils.FORMAT_NO_YEAR)

    /** Redraws the agendas just after midnight, when "today" moves on. The
     *  half-hourly update (agenda_widget_info.xml) drops events as they end. */
    private fun scheduleMidnight(context: Context) {
        val alarms = context.getSystemService(AlarmManager::class.java) ?: return
        val nextDay = localDayStarts(System.currentTimeMillis() / 1000, 1).last()
        val intent =
            Intent(context, AndroidAgendaWidgetProvider::class.java)
                .setAction(AppWidgetManager.ACTION_APPWIDGET_UPDATE)
                .putExtra(
                    AppWidgetManager.EXTRA_APPWIDGET_IDS,
                    AppWidgetManager.getInstance(context).getAppWidgetIds(ComponentName(context, AndroidAgendaWidgetProvider::class.java)),
                )
        val pending =
            PendingIntent.getBroadcast(
                context,
                "agenda-widget-midnight".hashCode(),
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        // Inexact: needs no exact-alarm permission, and a few minutes late is fine.
        alarms.set(AlarmManager.RTC, (nextDay + MIDNIGHT_SLACK_SECONDS) * 1000, pending)
    }

    private const val MIDNIGHT_SLACK_SECONDS = 60L

    /** An RSS account's feed folders, or null when the read failed. */
    private fun feedFolders(accountId: String): List<String>? {
        val response =
            MeronCoreNative.invokeJson(
                AndroidUnreadWidget.requestJson(2, "mail.folderList", JSONObject().put("account_id", accountId)),
            )
        if (coreErrorMessage(response) != null) return null
        return parseFolderListResponse(response).filter { it.role != "inbox" }.map { it.name }
    }

    private fun accountName(account: AccountSummary): String = account.displayName.ifBlank { account.email }

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private fun key(appWidgetId: Int) = "settings_$appWidgetId"
}

/** Local midnights from today's through the one after [days] days. Each is
 *  worked out from its own date: where a clock change skips midnight, only
 *  that day starts late, not every day after it. */
internal fun localDayStarts(
    now: Long,
    days: Int,
    zone: TimeZone = TimeZone.getDefault(),
): List<Long> {
    val today = Calendar.getInstance(zone).apply { timeInMillis = now * 1000 }
    val year = today.get(Calendar.YEAR)
    val month = today.get(Calendar.MONTH)
    val day = today.get(Calendar.DAY_OF_MONTH)
    val calendar = Calendar.getInstance(zone)
    return (0..days).map { offset ->
        calendar.clear()
        calendar.set(year, month, day + offset)
        calendar.timeInMillis / 1000
    }
}

/** The UTC midnight of each local date in [dayStarts]: how all-day events
 *  name their dates. */
internal fun utcDatesOf(
    dayStarts: List<Long>,
    zone: TimeZone = TimeZone.getDefault(),
): List<Long> {
    val local = Calendar.getInstance(zone)
    val utc = Calendar.getInstance(TimeZone.getTimeZone("UTC"))
    return dayStarts.map { start ->
        local.timeInMillis = start * 1000
        utc.clear()
        utc.set(local.get(Calendar.YEAR), local.get(Calendar.MONTH), local.get(Calendar.DAY_OF_MONTH))
        utc.timeInMillis / 1000
    }
}
