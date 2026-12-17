import AppIntents
import SwiftUI
import WidgetKit

/// A feed source the agenda widget can follow, as the configuration offers it.
struct AgendaFeedSource: AppEntity {
    static var typeDisplayRepresentation: TypeDisplayRepresentation = "mobile.ios.widgetAgendaFeedSource"
    static var defaultQuery = AgendaFeedSourceQuery()
    let id: String
    let title: String
    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(title)")
    }

    static func available() -> [AgendaFeedSource] {
        AgendaWidgetFeeds.choices(AgendaWidgetStore.read()?.feeds ?? []).map { AgendaFeedSource(id: $0.scope, title: $0.label) }
    }
}

struct AgendaFeedSourceQuery: EntityQuery {
    func entities(for identifiers: [String]) async throws -> [AgendaFeedSource] {
        // Picks whose source is gone drop out; with none left the widget lists every feed.
        AgendaFeedSource.available().filter { identifiers.contains($0.id) }
    }

    func suggestedEntities() async throws -> [AgendaFeedSource] {
        AgendaFeedSource.available()
    }
}

enum AgendaRange: Int, AppEnum {
    case today = 1
    case threeDays = 3
    case week = 7

    static var typeDisplayRepresentation: TypeDisplayRepresentation = "mobile.ios.widgetAgendaRange"
    static var caseDisplayRepresentations: [AgendaRange: DisplayRepresentation] = [
        .today: "calendar.today",
        .threeDays: "mobile.ios.widgetAgendaRangeThreeDays",
        .week: "mobile.ios.widgetAgendaRangeWeek",
    ]
}

struct AgendaWidgetConfiguration: WidgetConfigurationIntent {
    static var title: LocalizedStringResource = "mobile.ios.widgetAgendaName"

    @Parameter(title: "mobile.ios.widgetAgendaEvents", default: true) var events: Bool
    @Parameter(title: "mobile.ios.widgetAgendaTasks", default: true) var tasks: Bool
    @Parameter(title: "mobile.ios.widgetAgendaUndatedTasks", default: false) var undatedTasks: Bool
    @Parameter(title: "mobile.ios.widgetAgendaRange", default: .today) var range: AgendaRange
    @Parameter(title: "mobile.ios.widgetAgendaFeeds", default: true) var feeds: Bool
    /// None picked lists every feed.
    @Parameter(title: "mobile.ios.widgetAgendaFeedSource") var feedSources: [AgendaFeedSource]?
    @Parameter(title: "mobile.ios.widgetAgendaFeedCount", default: 10, inclusiveRange: (1, 20)) var feedCount: Int
    @Parameter(title: "mobile.ios.widgetAgendaHeader", default: true) var header: Bool
    @Parameter(title: "mobile.ios.widgetAgendaTwoLines", default: false) var twoLines: Bool

    static var parameterSummary: some ParameterSummary {
        When(\.$feeds, .equalTo, true) {
            Summary {
                \.$events
                \.$tasks
                \.$undatedTasks
                \.$range
                \.$feeds
                \.$feedSources
                \.$feedCount
                \.$header
                \.$twoLines
            }
        } otherwise: {
            Summary {
                \.$events
                \.$tasks
                \.$undatedTasks
                \.$range
                \.$feeds
                \.$header
                \.$twoLines
            }
        }
    }
}

/// What one agenda widget shows, as of [date].
struct AgendaTimelineEntry: TimelineEntry {
    let date: Date
    let snapshot: AgendaWidgetSnapshot?
    let settings: AgendaWidgetSettings
}

/// The configuration as plain values, so a placeholder needs no intent.
struct AgendaWidgetSettings {
    var events = true
    var tasks = true
    var undatedTasks = false
    var days = 1
    var feeds = true
    var feedScopes: [String] = []
    var feedCount = AgendaWidgetFeeds.defaultCount
    var header = true
    var twoLines = false

    init() {}

    init(_ configuration: AgendaWidgetConfiguration) {
        events = configuration.events
        tasks = configuration.tasks
        undatedTasks = configuration.undatedTasks
        days = configuration.range.rawValue
        feeds = configuration.feeds
        feedScopes = configuration.feedSources?.map(\.id) ?? []
        feedCount = configuration.feedCount
        header = configuration.header
        twoLines = configuration.twoLines
    }
}

struct AgendaTimelineProvider: AppIntentTimelineProvider {
    func placeholder(in _: Context) -> AgendaTimelineEntry {
        let now = Date().timeIntervalSince1970
        let snapshot = AgendaWidgetSnapshot(
            updatedAt: Date(),
            events: [AgendaWidgetEvent(key: "preview", title: String(localized: "mobile.ios.widgetAgendaName"), location: "", start: now + 3600, end: now + 7200, allDay: false)],
            tasks: [],
            feeds: []
        )
        return AgendaTimelineEntry(date: Date(), snapshot: snapshot, settings: AgendaWidgetSettings())
    }

    func snapshot(for configuration: AgendaWidgetConfiguration, in context: Context) async -> AgendaTimelineEntry {
        context.isPreview ? placeholder(in: context) : AgendaTimelineEntry(date: Date(), snapshot: AgendaWidgetStore.read(), settings: AgendaWidgetSettings(configuration))
    }

    /// An entry now and at each moment the list changes on its own (an event
    /// ends, a task falls due, a day starts) over the next two days; the app
    /// reloads the timeline when what it read changes.
    func timeline(for configuration: AgendaWidgetConfiguration, in _: Context) async -> Timeline<AgendaTimelineEntry> {
        let snapshot = AgendaWidgetStore.read()
        let settings = AgendaWidgetSettings(configuration)
        let now = Date()
        let midnights = AgendaWidgetLayout.dayStarts(now: now, days: 2).dropFirst()
        let end = midnights.last ?? now.addingTimeInterval(86400).timeIntervalSince1970
        let changes = snapshot.map {
            AgendaWidgetLayout.changes(events: settings.events ? $0.events : [], tasks: settings.tasks ? $0.tasks : [], after: now.timeIntervalSince1970, until: end)
        } ?? []
        // Timelines are kept short; a busy calendar refreshes again at the last one.
        let dates = [now] + Array(Set(changes + midnights)).sorted().prefix(48).map { Date(timeIntervalSince1970: $0) }
        let entries = dates.map { AgendaTimelineEntry(date: $0, snapshot: snapshot, settings: settings) }
        return Timeline(entries: entries, policy: .atEnd)
    }
}

/// A line of the agenda list.
private enum AgendaRow: Identifiable {
    case section(id: String, label: String)
    case item(id: String, icon: String, time: String, overdue: Bool, title: String, detail: String, bold: Bool)
    case message(id: String, text: String)

    var id: String {
        switch self {
        case let .section(id, _), let .item(id, _, _, _, _, _, _), let .message(id, _): id
        }
    }
}

struct AgendaWidgetView: View {
    let entry: AgendaTimelineEntry
    @Environment(\.widgetFamily) private var family

    private var settings: AgendaWidgetSettings {
        entry.settings
    }

    private var dayStarts: [TimeInterval] {
        AgendaWidgetLayout.dayStarts(now: entry.date, days: settings.days)
    }

    private var days: [AgendaWidgetDay] {
        guard let snapshot = entry.snapshot, settings.events || settings.tasks else { return [] }
        return AgendaWidgetLayout.days(
            events: settings.events ? snapshot.events : [],
            tasks: settings.tasks ? snapshot.tasks : [],
            now: entry.date.timeIntervalSince1970,
            dayStarts: dayStarts,
            utcDates: AgendaWidgetLayout.utcDates(dayStarts)
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if settings.header {
                HStack {
                    Image(systemName: "calendar")
                    Text(entry.date, format: .dateTime.weekday(.wide).month().day()).lineLimit(1)
                    Spacer(minLength: 0)
                    if settings.events || settings.tasks {
                        Text(String(days.first { $0.offset == 0 }?.entries.count ?? 0)).bold().privacySensitive()
                    }
                }
                .font(.caption)
            }
            if entry.snapshot == nil {
                Spacer(minLength: 0)
                Text("mobile.ios.widgetOpenApp").font(.subheadline)
                Spacer(minLength: 0)
            } else {
                let shown = fitted(rows())
                if shown.isEmpty {
                    Spacer(minLength: 0)
                    Text("calendar.nothingScheduled").font(.subheadline).foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                } else {
                    ForEach(shown) { row($0) }
                    Spacer(minLength: 0)
                }
            }
        }
        .widgetURL(URL(string: "meron://open")!)
        .containerBackground(.background, for: .widget)
    }

    @ViewBuilder
    private func row(_ row: AgendaRow) -> some View {
        switch row {
        case let .section(_, label):
            Text(label).font(.caption2).bold().foregroundStyle(.secondary).lineLimit(1).padding(.top, 2)
        case let .message(_, text):
            Text(text).font(.caption).foregroundStyle(.secondary).lineLimit(1)
        case let .item(_, icon, time, overdue, title, detail, bold):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Image(systemName: icon).font(.caption2).foregroundStyle(.secondary).frame(width: 14)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(.caption).fontWeight(bold ? .semibold : .regular).lineLimit(1)
                    if settings.twoLines, !detail.isEmpty {
                        Text(detail).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    }
                }
                Spacer(minLength: 4)
                if !time.isEmpty {
                    Text(time).font(.caption2).foregroundStyle(overdue ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary))
                        .lineLimit(1).fixedSize(horizontal: true, vertical: false)
                }
            }
            .privacySensitive()
        }
    }

    /// Every row the agenda would list; the widget shows as many as fit.
    private func rows() -> [AgendaRow] {
        var rows: [AgendaRow] = []
        let todayStart = dayStarts.first ?? entry.date.timeIntervalSince1970
        if settings.events || settings.tasks {
            if days.isEmpty {
                rows.append(.section(id: "day:0", label: dayLabel(0)))
                rows.append(.message(id: "nothing", text: String(localized: "calendar.nothingScheduled")))
            }
            for day in days {
                rows.append(.section(id: "day:\(day.offset)", label: dayLabel(day.offset)))
                rows += day.entries.map { entryRow($0, group: "day:\(day.offset)") }
            }
        }
        if settings.undatedTasks, let snapshot = entry.snapshot {
            let undated = AgendaWidgetLayout.undatedTasks(snapshot.tasks)
            if !undated.isEmpty {
                rows.append(.section(id: "undated", label: String(localized: "tasks.noDueDate")))
                rows += undated.map { entryRow($0, group: "undated") }
            }
        }
        if settings.feeds, let snapshot = entry.snapshot {
            for feed in AgendaWidgetFeeds.sections(snapshot.feeds, scopes: settings.feedScopes, count: settings.feedCount) where !feed.articles.isEmpty {
                rows.append(.section(id: "feeds:\(feed.scope)", label: feed.title.isEmpty ? String(localized: "feeds.allFeeds") : feed.title))
                // An article may be in two sections: an account's and its folder's.
                rows += feed.articles.map { article in
                    .item(
                        id: "article:\(feed.scope):\(article.id)",
                        icon: "dot.radiowaves.up.forward",
                        time: article.date <= 0 ? "" : article.date >= todayStart ? timeLabel(article.date) : shortDate(article.date),
                        overdue: false,
                        title: article.title,
                        detail: article.feed,
                        bold: article.unread
                    )
                }
            }
        }
        return rows
    }

    /// The rows that fit the widget's height: it cannot scroll. A section
    /// left with nothing under it is dropped, and when rows are cut the last
    /// line says how many more there are.
    private func fitted(_ rows: [AgendaRow]) -> [AgendaRow] {
        let lines: Double = switch family {
        case .systemLarge, .systemExtraLarge: 16
        default: 6
        }
        let available = lines - (settings.header ? 1 : 0)
        func height(_ row: AgendaRow) -> Double {
            if case .item = row, settings.twoLines { 1.6 } else { 1 }
        }
        func items(_ rows: [AgendaRow]) -> Int {
            rows.filter { if case .section = $0 { false } else { true } }.count
        }
        func trimmed(_ rows: inout [AgendaRow]) {
            while case .some(.section) = rows.last {
                rows.removeLast()
            }
        }
        var used = 0.0
        var shown: [AgendaRow] = []
        for row in rows {
            if used + height(row) > available { break }
            used += height(row)
            shown.append(row)
        }
        trimmed(&shown)
        guard items(shown) < items(rows) else { return shown }
        // Room for the "+N" line.
        used = shown.reduce(0) { $0 + height($1) }
        while used + 1 > available, let last = shown.popLast() {
            used -= height(last)
        }
        trimmed(&shown)
        shown.append(.message(id: "more", text: "+\(items(rows) - items(shown))"))
        return shown
    }

    private func entryRow(_ entry: AgendaWidgetEntry, group: String) -> AgendaRow {
        let time: String = if let start = entry.time {
            timeLabel(start)
        } else if let since = entry.overdueSince {
            shortDate(since)
        } else if entry.kind == .event {
            String(localized: "invite.allDay")
        } else {
            ""
        }
        return .item(
            id: "\(group):\(entry.key)",
            icon: entry.kind == .event ? "calendar" : "checkmark.circle",
            time: time,
            overdue: entry.overdueSince != nil,
            title: entry.title,
            detail: entry.detail,
            bold: false
        )
    }

    private func dayLabel(_ offset: Int) -> String {
        switch offset {
        case 0: String(localized: "calendar.today")
        case 1: String(localized: "scheduled.tomorrow")
        default: Date(timeIntervalSince1970: dayStarts[offset]).formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day())
        }
    }

    private func timeLabel(_ epoch: TimeInterval) -> String {
        Date(timeIntervalSince1970: epoch).formatted(date: .omitted, time: .shortened)
    }

    private func shortDate(_ epoch: TimeInterval) -> String {
        Date(timeIntervalSince1970: epoch).formatted(.dateTime.month(.abbreviated).day())
    }
}

struct AgendaWidget: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: AgendaWidgetStore.kind, intent: AgendaWidgetConfiguration.self, provider: AgendaTimelineProvider()) {
            AgendaWidgetView(entry: $0)
        }
        .configurationDisplayName("mobile.ios.widgetAgendaName")
        .description("mobile.ios.widgetAgendaDescription")
        .supportedFamilies([.systemMedium, .systemLarge, .systemExtraLarge])
    }
}
