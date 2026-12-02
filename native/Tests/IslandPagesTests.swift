import Foundation
import XCTest

final class IslandPagesTests: XCTestCase {
    @MainActor
    func testUsageShowsCacheAndRefreshesOnlyWhenVisibleAndStale() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        let id = "13fbf6fc-5e98-4129-aa66-5135a7841ffa"
        try Data("""
        {"accounts":[{"id":"\(id)","provider":"codex","label":"Test account","pinned":false}]}
        """.utf8).write(to: folder.appending(path: "ai-usage-accounts.json"))
        try Data("""
        {"entries":{"\(id)":{"report":{"binary_path":"","observed_at":100,"windows":[{"period_type":"weekly","label":"Weekly","used_percent":20,"remaining_percent":80}]},"checked_at":100}}}
        """.utf8).write(to: folder.appending(path: "ai-usage-cache.json"))
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: Array(folder.path.utf8)))
        defer { core.close() }
        var now: Int64 = 159
        var fetched: [String] = []
        let page = UsagePage(core: core, now: { now }) { id in
            fetched.append(id)
            return .init(error: "Fixture failure")
        }
        page.open()
        XCTAssertEqual(page.cards.first?.windows.first?.remaining_percent, 80)
        XCTAssertTrue(fetched.isEmpty)
        page.close()
        now = 160
        page.refresh()
        XCTAssertTrue(fetched.isEmpty)
        await page.open()?.value
        XCTAssertEqual(fetched, [id])
        XCTAssertEqual(page.cards.first?.windows.first?.remaining_percent, 80)
        XCTAssertEqual(page.cards.first?.error, "Fixture failure")

        var complete: CheckedContinuation<UsagePage.Check?, Never>?
        var checks = 0
        let delayedPage = UsagePage(core: core, now: { now }) { _ in
            checks += 1
            if checks == 1 { return await withCheckedContinuation { complete = $0 } }
            return .init(error: "Current failure")
        }
        page.close()
        now = 220
        let pending = try XCTUnwrap(delayedPage.open())
        try await waitFor { complete != nil }
        delayedPage.close()
        await delayedPage.open()?.value
        complete?.resume(returning: .init(error: "Late failure"))
        await pending.value
        XCTAssertEqual(delayedPage.cards.first?.error, "Current failure")
        delayedPage.close()
    }

    @MainActor
    func testMonitorDropsAnInFlightReadWhenClosed() async {
        var complete: CheckedContinuation<MonitorPage.Reading?, Never>?
        var reads = 0
        let page = MonitorPage {
            reads += 1
            return await withCheckedContinuation { complete = $0 }
        }
        XCTAssertEqual(reads, 0)
        let task = page.open()
        while complete == nil { await Task.yield() }
        page.close()
        complete?.resume(returning: .init(line: "Late"))
        await task.value
        XCTAssertNil(page.reading)
        XCTAssertEqual(reads, 1)
        XCTAssertFalse(page.hasScheduledRead)
    }

    @MainActor
    func testDayShowsCalendarDenialAndCancelsMinuteWake() async {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        let page = DayPage(core: core, now: { Date(timeIntervalSince1970: 1000) }, calendar: { _, _ in .init(authorized: false, events: []) })
        page.setEnabled(true)
        XCTAssertFalse(page.hasMinuteWake)
        await page.open()?.value
        XCTAssertEqual(page.reply?.calendar, "Calendar access is off")
        XCTAssertTrue(page.hasMinuteWake)
        page.close()
        XCTAssertFalse(page.hasMinuteWake)
    }

    @MainActor
    func testDayDisablingCancelsPendingCalendarReadAndHiddenWake() async throws {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        let requests = DayRequests()
        let page = DayPage(core: core, now: { Date(timeIntervalSince1970: 1000) }, calendar: { _, _ in
            await requests.read("calendar")
            return .init(authorized: true, events: [])
        })
        page.setEnabled(true)
        let task = try XCTUnwrap(page.open())
        try await waitFor { await requests.started == ["calendar"] }
        page.setEnabled(false)
        XCTAssertFalse(page.hasMinuteWake)
        XCTAssertNil(page.read(force: true))
        await task.value
        let cancelled = await requests.cancelled
        XCTAssertEqual(cancelled, ["calendar"])
        XCTAssertEqual(page.reply?.calendar, "Calendar access is off")
    }

    @MainActor
    func testDayClosingCancelsWeatherAndQuotesWithoutRecordingAFailure() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: folder) }
        try Data(#"{"enabled":true,"place":{"name":"Fixture","latitude":10,"longitude":20},"symbols":"MSFT"}"#.utf8)
            .write(to: folder.appending(path: "day.json"))
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: Array(folder.path.utf8)))
        defer { core.close() }
        let requests = DayRequests()
        let page = DayPage(core: core, now: { Date(timeIntervalSince1970: 1000) }, calendar: { _, _ in .init(authorized: false, events: []) }, fetch: { address in
            await requests.read(address.contains("open-meteo") ? "weather" : "quotes")
            return nil
        })
        await page.open()?.value
        try await waitFor { await requests.started == ["weather", "quotes"] }
        page.close()
        try await waitFor { await requests.cancelled == ["weather", "quotes"] }
        XCTAssertEqual(page.reply?.loading, false)
        XCTAssertEqual(page.reply?.weather_failed, false)
        XCTAssertFalse(page.hasMinuteWake)
    }

    @MainActor
    private func waitFor(_ condition: () async -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(2))
        while !(await condition()) {
            guard ContinuousClock.now < deadline else {
                XCTFail("The test operation did not reach its expected state")
                throw CancellationError()
            }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    @MainActor
    func testMusicReadsPlayersIndependentlyAndOnlyOnOpen() async {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        var reads: [MusicPage.Source] = []
        var musicResult: Result<String, PageProcess.Failure> = .failure(.denied)
        var spotifyResult: Result<String, PageProcess.Failure> =
            .success("playing\u{1f}Track\u{1f}Artist\u{1f}Album\u{1f}180000\u{1f}0")
        let page = MusicPage(core: core, run: { _, source in
            reads.append(source)
            return source == .music ? musicResult : spotifyResult
        })
        page.setEnabled(true, observe: false)
        XCTAssertTrue(reads.isEmpty)
        await page.open().value
        XCTAssertEqual(Set(reads), Set(MusicPage.Source.allCases))
        XCTAssertEqual(page.reply?.title, "Track")
        XCTAssertEqual(page.errors[.music], .denied)
        XCTAssertTrue(page.hasRedraw)
        page.close()
        XCTAssertFalse(page.hasRedraw)
        XCTAssertEqual(reads.count, 2)

        musicResult = .success("playing\u{1f}Other Track\u{1f}Artist\u{1f}Album\u{1f}180\u{1f}0")
        spotifyResult = .failure(.timedOut)
        await page.open().value
        XCTAssertEqual(page.reply?.title, "Other Track")
        XCTAssertEqual(page.errors[.spotify], .timedOut)
        page.setEnabled(false, observe: false)
        XCTAssertEqual(reads.count, 4)
        XCTAssertFalse(page.hasRedraw)
    }

    @MainActor
    func testMusicDiscardsLateSnapshotAfterClose() async throws {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        var pending: CheckedContinuation<Result<String, PageProcess.Failure>, Never>?
        var reads = 0
        let page = MusicPage(core: core, run: { _, source in
            guard source == .spotify else { return .success("") }
            reads += 1
            if reads == 2 { return .success("playing\u{1f}Current") }
            return await withCheckedContinuation { pending = $0 }
        })
        page.setEnabled(true, observe: false)
        let task = page.open()
        try await waitFor { pending != nil }
        page.close()
        XCTAssertFalse(page.hasRedraw)
        await page.open().value
        pending?.resume(returning: .success("playing\u{1f}Late"))
        await task.value
        XCTAssertEqual(page.reply?.title, "Current")
        page.close()
    }

    func testCancelStopsAChildThatHasStarted() async throws {
        let marker = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: marker) }
        let task = Task {
            await PageProcess.run("/bin/sh", ["-c", #"echo $$ > "$1"; exec /bin/sleep 5"#, "test", marker.path],
                                  timeout: 6, limit: 64)
        }
        let deadline = ContinuousClock.now.advanced(by: .seconds(2))
        while !FileManager.default.fileExists(atPath: marker.path), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTAssertTrue(FileManager.default.fileExists(atPath: marker.path))
        let start = ContinuousClock.now
        task.cancel()
        let result = await task.value
        XCTAssertEqual(result, .failure(.cancelled))
        XCTAssertLessThan(start.duration(to: .now), .seconds(1))
    }

    func testProcessDeadlineStopsAnUnresponsiveChild() async {
        let start = ContinuousClock.now
        let result = await PageProcess.run("/bin/sleep", ["10"], timeout: 0.05, limit: 64)
        XCTAssertEqual(result, .failure(.timedOut))
        XCTAssertLessThan(start.duration(to: .now), .seconds(2))
    }

    @MainActor
    func testTimerAndAlarmReplaceAndCancelTheirWake() {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        var uptime: UInt64 = 10_000
        var rings = 0
        let timer = TimerPage(core: core, clock: { uptime }, ring: { rings += 1 })
        timer.update("start", text: "90s")
        XCTAssertTrue(timer.hasWake)
        XCTAssertEqual(timer.reply?.delay_ms, 90_000)
        timer.setShown(true)
        XCTAssertEqual(timer.reply?.delay_ms, 1_000)
        uptime += 400
        timer.update("toggle")
        XCTAssertFalse(timer.hasWake)
        timer.setShown(false)
        timer.update("toggle")
        XCTAssertEqual(timer.reply?.delay_ms, 89_600)
        uptime += 90_000
        timer.update("tick")
        XCTAssertFalse(timer.hasWake)
        XCTAssertEqual(timer.reply?.badge, "Timer Done")
        timer.update("tick")
        XCTAssertEqual(rings, 1)

        var wall: TimeInterval = 1_710_052_200
        let alarms = AlarmPage(core: core, now: { Date(timeIntervalSince1970: wall) },
                               zone: { "America/New_York" }, ring: { rings += 1 })
        alarms.update("add", ["text": "02:30"])
        XCTAssertTrue(alarms.hasWake)
        XCTAssertEqual(alarms.reply?.deadline, 1_710_055_800)
        wall = 1_710_055_860
        alarms.update("tick")
        XCTAssertFalse(alarms.hasWake)
        XCTAssertEqual(alarms.reply?.badge, "Alarm 02:30")
        XCTAssertEqual(rings, 2)
        alarms.update("snooze")
        XCTAssertEqual(alarms.reply?.deadline, 1_710_056_160)
        XCTAssertTrue(alarms.hasWake)
        alarms.update("disable", ["id": alarms.reply?.rows.first?.id ?? 0])
        XCTAssertFalse(alarms.hasWake)
    }

    @MainActor
    func testSystemNoticesReevaluateOnEventsOnly() {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        var now: UInt64 = 100
        var reading = SystemNotices.Reading(power: .battery, percent: 10, bytes: 12_000_000_000)
        let notices = SystemNotices(core: core, read: { reading }, now: { now })
        notices.sample()
        XCTAssertEqual(notices.reply?.badge, "Low battery: 10%")
        notices.dismiss()
        XCTAssertEqual(notices.reply?.badge, "Low disk space: 12 GB free")
        now += 4 * 3_600
        XCTAssertEqual(notices.reply?.badge, "Low disk space: 12 GB free")
        notices.sample()
        XCTAssertEqual(notices.reply?.badge, "Low battery: 10%")
        reading.power = .external
        notices.sample()
        XCTAssertEqual(notices.reply?.badge, "Low disk space: 12 GB free")
        reading.power = .none
        reading.bytes = 23_000_000_000
        notices.sample()
        XCTAssertNil(notices.reply?.badge)
    }
}


private actor DayRequests {
    private(set) var started: Set<String> = []
    private(set) var cancelled: Set<String> = []

    func read(_ name: String) async {
        started.insert(name)
        do {
            try await Task.sleep(for: .seconds(5))
        } catch {
            cancelled.insert(name)
        }
    }
}
