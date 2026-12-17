import Foundation

/// An event in the agenda snapshot: occurrences as the core expands them.
struct AgendaWidgetEvent: Codable, Equatable {
    let key: String
    let title: String
    let location: String
    /// Epoch seconds. All-day events name their dates by UTC midnights.
    let start: TimeInterval
    let end: TimeInterval
    let allDay: Bool
}

/// An open task in the agenda snapshot.
struct AgendaWidgetTask: Codable, Equatable {
    let id: String
    let title: String
    /// The title of the task's list.
    let list: String
    /// Epoch seconds, or 0 for a task with no due date.
    let dueAt: TimeInterval
    let dueHasTime: Bool
}

struct AgendaWidgetArticle: Codable, Equatable {
    let id: String
    let title: String
    /// The feed it came from.
    let feed: String
    let date: TimeInterval
    let unread: Bool
}

/// One feed source the widget can follow: every feed ([AgendaWidgetFeeds.all]),
/// an RSS account, or one of its feed folders.
struct AgendaWidgetFeedSource: Codable, Equatable {
    let scope: String
    let accountId: String
    let accountName: String
    /// Empty for every feed of the account.
    let folder: String
    /// Newest first, up to [AgendaWidgetFeeds.maxCount].
    let articles: [AgendaWidgetArticle]
}

/// What the app last read for the agenda widgets. Covers more days than any
/// widget shows, so it stays right for a while when the app does not run.
struct AgendaWidgetSnapshot: Codable, Equatable {
    let updatedAt: Date
    let events: [AgendaWidgetEvent]
    let tasks: [AgendaWidgetTask]
    let feeds: [AgendaWidgetFeedSource]

    func sameContent(as other: AgendaWidgetSnapshot?) -> Bool {
        guard let other else { return false }
        return events == other.events && tasks == other.tasks && feeds == other.feeds
    }
}

enum AgendaWidgetFeeds {
    /// Every feed of every RSS account.
    static let all = ""
    static let defaultCount = 10
    /// The most articles per source a widget can ask for.
    static let maxCount = 20

    /// A scope naming one feed folder of an account, or the whole account when
    /// [folder] is empty. Folder names may hold "/", so a newline splits.
    static func scope(accountId: String, folder: String = "") -> String {
        folder.isEmpty ? accountId : "\(accountId)\n\(folder)"
    }

    /// The "All" timeline of an RSS account's feeds, or of one feed folder's,
    /// as the core names it.
    static func allFeedsThreadId(accountId: String, folder: String) -> String {
        guard !folder.isEmpty else { return "\(accountId)#rss#all" }
        let encoded = Data(folder.utf8).base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        return "\(accountId)#rss#all.\(encoded)"
    }

    /// The sources a widget's configuration offers, with the name each shows:
    /// each RSS account (when there is more than one) and each of its feed
    /// folders. Every feed is what an empty pick means, so it is not listed.
    static func choices(_ sources: [AgendaWidgetFeedSource]) -> [(scope: String, label: String)] {
        let accounts = Set(sources.map(\.accountId).filter { !$0.isEmpty })
        return sources.compactMap { source in
            if source.scope == all { return nil }
            if source.folder.isEmpty { return accounts.count > 1 ? (source.scope, source.accountName) : nil }
            return (source.scope, accounts.count > 1 ? "\(source.accountName) / \(source.folder)" : source.folder)
        }
    }

    /// The sections a widget following [scopes] lists, in the order picked:
    /// sources that are gone are left out, and with none left it falls back to
    /// every feed. A section's title is empty for every feed.
    static func sections(
        _ sources: [AgendaWidgetFeedSource],
        scopes: [String],
        count: Int
    ) -> [(scope: String, title: String, articles: [AgendaWidgetArticle])] {
        let limit = min(max(count, 1), maxCount)
        let picked = scopes.compactMap { scope in sources.first { $0.scope == scope && scope != all } }
        guard !picked.isEmpty else {
            guard let every = sources.first(where: { $0.scope == all }) else { return [] }
            return [(all, "", Array(every.articles.prefix(limit)))]
        }
        // Two accounts may have folders of the same name.
        let named = Set(picked.map(\.accountId)).count > 1
        return picked.map { source in
            let title = source.folder.isEmpty ? source.accountName : named ? "\(source.accountName) / \(source.folder)" : source.folder
            return (source.scope, title, Array(source.articles.prefix(limit)))
        }
    }
}

enum AgendaWidgetKind: Equatable {
    case event, task
}

/// One event or task on one day of the agenda.
struct AgendaWidgetEntry: Equatable {
    let key: String
    let kind: AgendaWidgetKind
    let title: String
    /// A location, or a task's list.
    let detail: String
    /// When the entry starts that day, or nil for one without a time there:
    /// an all-day event, a day-long stretch of a longer one, or a task due on
    /// the day.
    let time: TimeInterval?
    /// A task past due: when it was due. Such a task shows on today.
    var overdueSince: TimeInterval? = nil
}

struct AgendaWidgetDay: Equatable {
    /// 0 for today.
    let offset: Int
    let entries: [AgendaWidgetEntry]
}

enum AgendaWidgetLayout {
    private static let daySeconds: TimeInterval = 86400

    /// Local midnights from today's through the one after [days] days. Each is
    /// worked out from its own date, so a clock change moves only its day.
    static func dayStarts(now: Date, days: Int, calendar: Calendar = .current) -> [TimeInterval] {
        let today = calendar.dateComponents([.year, .month, .day], from: now)
        return (0 ... days).compactMap { offset in
            var components = today
            components.day = (today.day ?? 1) + offset
            return calendar.date(from: components)?.timeIntervalSince1970
        }
    }

    /// The UTC midnight of each local date in [dayStarts]: how all-day events
    /// name their dates.
    static func utcDates(_ dayStarts: [TimeInterval], calendar: Calendar = .current) -> [TimeInterval] {
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(identifier: "UTC")!
        // The local date as Gregorian numbers, whatever calendar the device uses.
        var local = Calendar(identifier: .gregorian)
        local.timeZone = calendar.timeZone
        return dayStarts.compactMap { start in
            let date = local.dateComponents([.year, .month, .day], from: Date(timeIntervalSince1970: start))
            return utc.date(from: date)?.timeIntervalSince1970
        }
    }

    /// Lays [events] and open [tasks] out by day, as the Android widget does.
    /// Events already over by [now] are left out, tasks due before today land
    /// on today, overdue, and days with nothing on them are left out.
    static func days(
        events: [AgendaWidgetEvent],
        tasks: [AgendaWidgetTask],
        now: TimeInterval,
        dayStarts: [TimeInterval],
        utcDates: [TimeInterval]
    ) -> [AgendaWidgetDay] {
        guard dayStarts.count > 1, utcDates.count == dayStarts.count else { return [] }
        let today = dayStarts[0]
        return (0 ..< dayStarts.count - 1).compactMap { offset in
            let dayStart = dayStarts[offset]
            let dayEnd = dayStarts[offset + 1]
            let onDay = events.compactMap { eventEntry($0, dayStart: dayStart, dayEnd: dayEnd, utcDate: utcDates[offset], now: now) }
                + tasks.compactMap { task -> AgendaWidgetEntry? in
                    guard task.dueAt > 0 else { return nil }
                    // As the app counts it: a timed task once its time has
                    // passed, a day-only one once its day has.
                    let overdue = task.dueAt < (task.dueHasTime ? now : today)
                    let due = task.dueAt < today ? offset == 0 : (dayStart ..< dayEnd).contains(task.dueAt)
                    guard due else { return nil }
                    return AgendaWidgetEntry(
                        key: "task:\(task.id)",
                        kind: .task,
                        title: task.title,
                        detail: task.list,
                        // A task due on an earlier day shows that day, not a time.
                        time: task.dueHasTime && task.dueAt >= today ? task.dueAt : nil,
                        overdueSince: overdue ? task.dueAt : nil
                    )
                }
            // Overdue tasks first, then untimed entries, then by time.
            let sorted = onDay.enumerated().sorted { a, b in
                let l = a.element, r = b.element
                if (l.overdueSince == nil) != (r.overdueSince == nil) { return l.overdueSince != nil }
                if (l.time == nil) != (r.time == nil) { return l.time == nil }
                let lt = l.time ?? l.overdueSince ?? 0, rt = r.time ?? r.overdueSince ?? 0
                return lt != rt ? lt < rt : a.offset < b.offset
            }.map(\.element)
            return sorted.isEmpty ? nil : AgendaWidgetDay(offset: offset, entries: sorted)
        }
    }

    private static func eventEntry(
        _ event: AgendaWidgetEvent,
        dayStart: TimeInterval,
        dayEnd: TimeInterval,
        utcDate: TimeInterval,
        now: TimeInterval
    ) -> AgendaWidgetEntry? {
        let time: TimeInterval?
        if event.allDay {
            guard event.start <= utcDate, utcDate < max(event.end, event.start + daySeconds) else { return nil }
            time = nil
        } else {
            // A moment (no length) is on the day it happens, until it has.
            let end = event.end <= event.start ? event.start + 1 : event.end
            guard event.start < dayEnd, end > dayStart, end > now else { return nil }
            // A day a longer event covers whole is all-day there.
            time = event.start <= dayStart && end >= dayEnd ? nil : max(event.start, dayStart)
        }
        return AgendaWidgetEntry(key: "event:\(event.key):\(Int64(dayStart))", kind: .event, title: event.title, detail: event.location, time: time)
    }

    /// Open tasks with no due date, in their lists' order.
    static func undatedTasks(_ tasks: [AgendaWidgetTask]) -> [AgendaWidgetEntry] {
        tasks.filter { $0.dueAt <= 0 }.map {
            AgendaWidgetEntry(key: "task:\($0.id)", kind: .task, title: $0.title, detail: $0.list, time: nil)
        }
    }

    /// When what the agenda shows next changes on its own, after [now]: an
    /// event ends, a timed task falls due, or a new day starts.
    static func changes(
        events: [AgendaWidgetEvent],
        tasks: [AgendaWidgetTask],
        after now: TimeInterval,
        until end: TimeInterval
    ) -> [TimeInterval] {
        let ends = events.filter { !$0.allDay }.map { $0.end <= $0.start ? $0.start + 1 : $0.end }
        // A task is overdue once its time has passed: just after it.
        let dues = tasks.filter { $0.dueHasTime && $0.dueAt > 0 }.map { $0.dueAt + 1 }
        return Set(ends + dues).filter { $0 > now && $0 < end }.sorted()
    }
}

enum AgendaWidgetStore {
    static let kind = "MeronAgenda"

    static var fileURL: URL? {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: UnreadWidgetStore.group)?
            .appendingPathComponent("agenda-widget.json")
    }

    static func read() -> AgendaWidgetSnapshot? {
        guard let url = fileURL, let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(AgendaWidgetSnapshot.self, from: data)
    }

    static func write(_ snapshot: AgendaWidgetSnapshot) throws {
        guard let url = fileURL else { return }
        try JSONEncoder().encode(snapshot).write(to: url, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
}

/// All reads are local. A failed read publishes nothing, leaving the last
/// good snapshot in place.
enum AgendaWidgetSnapshotBuilder {
    /// Days of events read past today: more than the widest range (7 days),
    /// so the widget stays right for a week without the app.
    static let eventDays = 14

    static func build(
        now: Date = Date(),
        calendar: Calendar = .current,
        hiddenCalendars: Set<String> = [],
        invoke: (String, [String: Any]) -> [String: Any]?
    ) -> AgendaWidgetSnapshot? {
        guard let events = readEvents(now: now, calendar: calendar, hidden: hiddenCalendars, invoke: invoke),
              let tasks = readTasks(invoke: invoke),
              let feeds = readFeeds(invoke: invoke) else { return nil }
        return AgendaWidgetSnapshot(updatedAt: now, events: events, tasks: tasks, feeds: feeds)
    }

    private static func readEvents(
        now: Date,
        calendar: Calendar,
        hidden: Set<String>,
        invoke: (String, [String: Any]) -> [String: Any]?
    ) -> [AgendaWidgetEvent]? {
        let starts = AgendaWidgetLayout.dayStarts(now: now, days: eventDays, calendar: calendar)
        guard let first = starts.first, let last = starts.last else { return nil }
        // A day either side for all-day events in zones off UTC.
        let params: [String: Any] = ["from": Int64(first) - 86400, "to": Int64(last) + 86400, "include_tasks": false]
        guard let result = invoke("calendar.events", params), let rows = result["events"] as? [[String: Any]] else { return nil }
        return rows.compactMap { row in
            guard let id = row["id"] as? String, !id.isEmpty else { return nil }
            // As the app's calendar filter hides them: by synced calendar, or
            // "local" for one on this device.
            let source = (row["calendar"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "local"
            guard !hidden.contains(source) else { return nil }
            let key = (row["key"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? id
            return AgendaWidgetEvent(
                key: key,
                title: row["title"] as? String ?? "",
                location: row["location"] as? String ?? "",
                start: number(row["start"]),
                end: number(row["end"]),
                allDay: row["all_day"] as? Bool ?? false
            )
        }
    }

    private static func readTasks(invoke: (String, [String: Any]) -> [String: Any]?) -> [AgendaWidgetTask]? {
        guard let result = invoke("tasks.lists", [:]), let lists = result["lists"] as? [[String: Any]] else { return nil }
        var tasks: [AgendaWidgetTask] = []
        for list in lists {
            guard let listId = list["id"] as? String, !listId.isEmpty else { continue }
            guard let items = invoke("tasks.items", ["list_id": listId, "include_completed": false]),
                  let rows = items["tasks"] as? [[String: Any]] else { return nil }
            let title = list["title"] as? String ?? ""
            tasks += rows.compactMap { row in
                guard let id = row["id"] as? String, !id.isEmpty, row["done"] as? Bool != true else { return nil }
                return AgendaWidgetTask(
                    id: id,
                    title: row["title"] as? String ?? "",
                    list: title,
                    dueAt: number(row["due_at"]),
                    dueHasTime: row["due_has_time"] as? Bool ?? false
                )
            }
        }
        return tasks
    }

    private static func readFeeds(invoke: (String, [String: Any]) -> [String: Any]?) -> [AgendaWidgetFeedSource]? {
        guard let result = invoke("account.list", [:]), let accounts = result["accounts"] as? [[String: Any]] else { return nil }
        let rss = accounts.filter { account in
            ["engine", "provider", "auth_type"].contains { account[$0] as? String == "rss" }
        }
        guard !rss.isEmpty else { return [] }
        var sources: [AgendaWidgetFeedSource] = []
        for account in rss {
            guard let id = account["id"] as? String, !id.isEmpty else { continue }
            let displayName = account["display_name"] as? String ?? ""
            let name = displayName.isEmpty ? (account["email"] as? String ?? id) : displayName
            guard let articles = readArticles(accountId: id, folder: "", invoke: invoke) else { return nil }
            sources.append(AgendaWidgetFeedSource(scope: AgendaWidgetFeeds.scope(accountId: id), accountId: id, accountName: name, folder: "", articles: articles))
            guard let list = invoke("mail.folderList", ["account_id": id]), let folders = list["folders"] as? [[String: Any]] else { return nil }
            for folder in folders where folder["role"] as? String != "inbox" {
                let folderName = (folder["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? (folder["id"] as? String ?? "")
                guard !folderName.isEmpty else { continue }
                guard let articles = readArticles(accountId: id, folder: folderName, invoke: invoke) else { return nil }
                sources.append(AgendaWidgetFeedSource(scope: AgendaWidgetFeeds.scope(accountId: id, folder: folderName), accountId: id, accountName: name, folder: folderName, articles: articles))
            }
        }
        // Every feed: the newest over each account's own.
        let every = sources.filter { $0.folder.isEmpty }.flatMap(\.articles).sorted { $0.date > $1.date }.prefix(AgendaWidgetFeeds.maxCount)
        sources.insert(AgendaWidgetFeedSource(scope: AgendaWidgetFeeds.all, accountId: "", accountName: "", folder: "", articles: Array(every)), at: 0)
        return sources
    }

    private static func readArticles(
        accountId: String,
        folder: String,
        invoke: (String, [String: Any]) -> [String: Any]?
    ) -> [AgendaWidgetArticle]? {
        let params: [String: Any] = ["thread_id": AgendaWidgetFeeds.allFeedsThreadId(accountId: accountId, folder: folder), "limit": AgendaWidgetFeeds.maxCount]
        guard let result = invoke("rss.thread", params), let rows = result["messages"] as? [[String: Any]] else { return nil }
        var seen = Set<String>()
        return rows.compactMap { row in
            guard let id = row["id"] as? String, !id.isEmpty, seen.insert(id).inserted else { return nil }
            let feed = ["from_name", "from_addr"].compactMap { row[$0] as? String }.first { !$0.isEmpty } ?? ""
            return AgendaWidgetArticle(id: id, title: row["subject"] as? String ?? "", feed: feed, date: number(row["date"]), unread: row["unread"] as? Bool ?? false)
        }.sorted { $0.date > $1.date }.prefix(AgendaWidgetFeeds.maxCount).map { $0 }
    }

    private static func number(_ value: Any?) -> TimeInterval {
        (value as? NSNumber)?.doubleValue ?? 0
    }
}
