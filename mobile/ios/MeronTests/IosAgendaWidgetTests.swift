@testable import Meron
import XCTest

final class IosAgendaWidgetTests: XCTestCase {
    private let hour: TimeInterval = 3600
    /// 2026-12-15 10:00 in Tokyo (01:00 UTC).
    private let now: TimeInterval = 1_797_296_400

    private func calendar(_ zone: String) -> Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: zone)!
        return calendar
    }

    private var tokyo: Calendar {
        calendar("Asia/Tokyo")
    }

    private var dayStarts: [TimeInterval] {
        AgendaWidgetLayout.dayStarts(now: Date(timeIntervalSince1970: now), days: 3, calendar: tokyo)
    }

    private var utcDates: [TimeInterval] {
        AgendaWidgetLayout.utcDates(dayStarts, calendar: tokyo)
    }

    private func event(_ id: String, _ start: TimeInterval, _ end: TimeInterval, allDay: Bool = false) -> AgendaWidgetEvent {
        AgendaWidgetEvent(key: id, title: id, location: "", start: start, end: end, allDay: allDay)
    }

    private func task(_ id: String, _ dueAt: TimeInterval, time: Bool = false) -> AgendaWidgetTask {
        AgendaWidgetTask(id: id, title: id, list: "Inbox", dueAt: dueAt, dueHasTime: time)
    }

    private func article(_ id: String, _ date: TimeInterval) -> AgendaWidgetArticle {
        AgendaWidgetArticle(id: id, title: id, feed: "Feed", date: date, unread: false)
    }

    func testDaysStartAtLocalMidnightAndAllDayDatesAtUtcMidnight() {
        // 2026-12-15 00:00 JST and 2026-12-15 00:00 UTC.
        XCTAssertEqual(dayStarts.count, 4)
        XCTAssertEqual(dayStarts[0], 1_797_260_400)
        XCTAssertEqual(utcDates[0], 1_797_292_800)
    }

    func testAllDayDatesStayGregorianOnOtherCalendars() throws {
        var japanese = Calendar(identifier: .japanese)
        japanese.timeZone = try XCTUnwrap(TimeZone(identifier: "Asia/Tokyo"))
        let starts = AgendaWidgetLayout.dayStarts(now: Date(timeIntervalSince1970: now), days: 1, calendar: japanese)
        XCTAssertEqual(starts[0], 1_797_260_400)
        XCTAssertEqual(AgendaWidgetLayout.utcDates(starts, calendar: japanese)[0], 1_797_292_800)
    }

    func testDaysStartAtMidnightAfterAClockChangeSkipsOne() {
        // Santiago springs forward at midnight on 2026-09-06: that day starts
        // at 01:00, the days after it at midnight again.
        let starts = AgendaWidgetLayout.dayStarts(now: Date(timeIntervalSince1970: 1_788_580_800), days: 2, calendar: calendar("America/Santiago"))
        XCTAssertEqual(starts, [1_788_580_800, 1_788_667_200, 1_788_750_000])
    }

    func testLaysEventsAndTasksOutByDayDroppingEndedEvents() {
        let today = dayStarts[0]
        let days = AgendaWidgetLayout.days(
            events: [
                event("ended", today + 8 * hour, today + 9 * hour),
                event("lunch", today + 12 * hour, today + 13 * hour),
                event("holiday", utcDates[0], utcDates[0] + 86400, allDay: true),
                event("dentist", dayStarts[2] + 15 * hour, dayStarts[2] + 16 * hour),
            ],
            tasks: [task("late", today - 2 * 86400, time: true), task("call", today + 17 * hour, time: true), task("someday", 0)],
            now: now,
            dayStarts: dayStarts,
            utcDates: utcDates
        )
        XCTAssertEqual(days.map(\.offset), [0, 2])
        XCTAssertEqual(days[0].entries.map(\.title), ["late", "holiday", "lunch", "call"])
        XCTAssertEqual(days[0].entries[0].overdueSince, today - 2 * 86400)
        XCTAssertNil(days[0].entries[0].time)
        XCTAssertEqual(days[0].entries[0].detail, "Inbox")
        XCTAssertEqual(days[1].entries.map(\.title), ["dentist"])
    }

    func testATimedTaskIsOverdueOnceItsTimePassesAndKeepsItsTime() {
        let today = dayStarts[0]
        let days = AgendaWidgetLayout.days(
            events: [],
            tasks: [task("later", today + 17 * hour, time: true), task("missed", today + 9 * hour, time: true), task("dayOnly", today)],
            now: now,
            dayStarts: dayStarts,
            utcDates: utcDates
        )
        XCTAssertEqual(days.count, 1)
        let entries = days[0].entries
        XCTAssertEqual(entries.map(\.title), ["missed", "dayOnly", "later"])
        XCTAssertEqual(entries[0].overdueSince, today + 9 * hour)
        XCTAssertEqual(entries[0].time, today + 9 * hour)
        XCTAssertNil(entries[1].overdueSince)
        XCTAssertNil(entries[2].overdueSince)
    }

    func testALongEventIsAllDayOnTheDaysItCoversWhole() {
        let trip = event("trip", dayStarts[0] + 18 * hour, dayStarts[2] + 9 * hour)
        let days = AgendaWidgetLayout.days(events: [trip], tasks: [], now: now, dayStarts: dayStarts, utcDates: utcDates)
        XCTAssertEqual(days.map(\.offset), [0, 1, 2])
        XCTAssertEqual(days.map { $0.entries[0].time }, [dayStarts[0] + 18 * hour, nil, dayStarts[2]])
    }

    func testTimelineChangesWhenEventsEndAndTasksFallDue() {
        let changes = AgendaWidgetLayout.changes(
            events: [event("lunch", now + hour, now + 2 * hour), event("holiday", 0, 86400, allDay: true), event("past", now - 2 * hour, now - hour)],
            tasks: [task("call", now + 3 * hour, time: true), task("day", now + hour), task("far", now + 100 * hour, time: true)],
            after: now,
            until: now + 48 * hour
        )
        XCTAssertEqual(changes, [now + 2 * hour, now + 3 * hour + 1])
    }

    func testAllFeedsTimelinesNameTheirFolderInBase64Url() {
        XCTAssertEqual(AgendaWidgetFeeds.allFeedsThreadId(accountId: "rss-a", folder: ""), "rss-a#rss#all")
        XCTAssertEqual(AgendaWidgetFeeds.allFeedsThreadId(accountId: "rss-a", folder: "Tech"), "rss-a#rss#all.VGVjaA")
        XCTAssertEqual(AgendaWidgetFeeds.allFeedsThreadId(accountId: "rss-a", folder: "Tech/News"), "rss-a#rss#all.VGVjaC9OZXdz")
        XCTAssertEqual(AgendaWidgetFeeds.allFeedsThreadId(accountId: "rss-a", folder: "news?>"), "rss-a#rss#all.bmV3cz8-")
    }

    func testFeedSectionsFollowPicksAndFallBackToEveryFeed() {
        let sources = [
            AgendaWidgetFeedSource(scope: "", accountId: "", accountName: "", folder: "", articles: (0 ..< 20).map { article("all\($0)", now - Double($0)) }),
            AgendaWidgetFeedSource(scope: "rss-a", accountId: "rss-a", accountName: "Reader", folder: "", articles: [article("a1", now)]),
            AgendaWidgetFeedSource(scope: "rss-a\nTech", accountId: "rss-a", accountName: "Reader", folder: "Tech", articles: [article("t1", now), article("t2", now - 1)]),
            AgendaWidgetFeedSource(scope: "rss-b\nTech", accountId: "rss-b", accountName: "Work", folder: "Tech", articles: [article("w1", now)]),
        ]
        let every = AgendaWidgetFeeds.sections(sources, scopes: [], count: 5)
        XCTAssertEqual(every.map(\.title), [""])
        XCTAssertEqual(every[0].articles.count, 5)
        XCTAssertEqual(AgendaWidgetFeeds.sections(sources, scopes: ["gone"], count: 10).map(\.scope), [""])
        // Picked order; one account names its folders bare, two name them in full.
        XCTAssertEqual(AgendaWidgetFeeds.sections(sources, scopes: ["rss-a\nTech", "rss-a"], count: 1).map(\.title), ["Tech", "Reader"])
        XCTAssertEqual(AgendaWidgetFeeds.sections(sources, scopes: ["rss-a\nTech", "rss-b\nTech", "gone"], count: 10).map(\.title), ["Reader / Tech", "Work / Tech"])
        XCTAssertEqual(AgendaWidgetFeeds.choices(sources).map(\.label), ["Reader", "Reader / Tech", "Work / Tech"])
        XCTAssertEqual(AgendaWidgetFeeds.choices(Array(sources.prefix(3))).map(\.label), ["Tech"])
    }

    func testBuilderReadsEventsTasksAndFeedsAndSkipsHiddenCalendars() throws {
        var threads: [String] = []
        let snapshot = try XCTUnwrap(AgendaWidgetSnapshotBuilder.build(now: Date(timeIntervalSince1970: now), calendar: tokyo, hiddenCalendars: ["cal-work"]) { method, params in
            switch method {
            case "calendar.events":
                XCTAssertEqual(params["include_tasks"] as? Bool, false)
                return ["events": [
                    ["id": "e1", "key": "k1", "title": "Lunch", "start": now, "end": now + 3600, "all_day": false],
                    ["id": "e2", "title": "Standup", "start": now, "end": now + 600, "calendar": "cal-work"],
                ]]
            case "tasks.lists": return ["lists": [["id": "l1", "title": "Inbox"]]]
            case "tasks.items":
                XCTAssertEqual(params["include_completed"] as? Bool, false)
                return ["tasks": [["id": "t1", "title": "Call", "due_at": now, "due_has_time": true]]]
            case "account.list": return ["accounts": [["id": "a"], ["id": "rss-a", "engine": "rss", "display_name": "Reader"]]]
            case "mail.folderList": return ["folders": [["name": "Inbox", "role": "inbox"], ["name": "Tech", "role": "folder"]]]
            case "rss.thread":
                threads.append(params["thread_id"] as? String ?? "")
                return ["messages": [["id": "m1", "subject": "Hello", "from_name": "Blog", "date": now, "unread": true]]]
            default: return nil
            }
        })
        XCTAssertEqual(snapshot.events.map(\.key), ["k1"])
        XCTAssertEqual(snapshot.tasks.map(\.list), ["Inbox"])
        XCTAssertEqual(threads, ["rss-a#rss#all", "rss-a#rss#all.VGVjaA"])
        XCTAssertEqual(snapshot.feeds.map(\.scope), ["", "rss-a", "rss-a\nTech"])
        XCTAssertEqual(snapshot.feeds[0].articles.first?.feed, "Blog")
        XCTAssertNil(AgendaWidgetSnapshotBuilder.build { method, _ in method == "calendar.events" ? ["events": []] : nil })
    }

    func testCalendarAndTaskChangesRefreshWidgets() {
        XCTAssertTrue(IosUnreadWidgets.commandChangesSnapshot("calendar.create"))
        XCTAssertTrue(IosUnreadWidgets.commandChangesSnapshot("tasks.setDone"))
        XCTAssertTrue(IosUnreadWidgets.commandChangesSnapshot("caldav.sync"))
        XCTAssertFalse(IosUnreadWidgets.commandChangesSnapshot("calendar.events"))
        XCTAssertFalse(IosUnreadWidgets.commandChangesSnapshot("tasks.items"))
    }
}
