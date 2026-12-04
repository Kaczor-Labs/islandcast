import AppKit
import EventKit
import Observation
import SwiftUI

@MainActor
@Observable
final class DayPage {
    struct Event: Sendable {
        let id: String
        let title: String
        let start: Int64
        let end: Int64
        let allDay: Bool

        var fields: [String: Any] {
            ["id": id, "title": title, "start_unix": start, "end_unix": end, "is_all_day": allDay]
        }
    }

    struct CalendarReading: Sendable {
        let authorized: Bool
        let events: [Event]
    }

    struct Line: Decodable {
        let title: String
        let detail: String
        let symbol: String?
        let condition: String?
    }

    struct Place: Codable, Equatable {
        let name: String
        let latitude: Double
        let longitude: Double

        var fields: [String: Any] { ["name": name, "latitude": latitude, "longitude": longitude] }
    }

    struct Job<Name: Decodable>: Decodable {
        let url: String
        let name: Name
    }

    struct Reply: Decodable {
        let enabled: Bool
        let city: String?
        let symbols: String
        let search: String?
        let error: String?
        let bounds: [Int64]
        let calendar: String
        let events: [Line]
        let more: Int
        let weather: [Line]?
        let quotes: [Line]
        let weather_stale: Bool
        let quotes_stale: Bool
        let weather_failed: Bool
        let loading: Bool
        let weather_job: Job<Place>?
        let quote_jobs: [Job<String>]
    }

    private typealias Fetch = @Sendable (String) async -> String?
    private let core: NativeCore
    private let now: () -> Date
    private let calendar: @Sendable (Int64, Int64) async -> CalendarReading
    private let fetch: Fetch
    private let minute = OneShot()
    private var calendarTask: Task<Void, Never>?
    private var weatherTask: Task<Void, Never>?
    private var quoteTask: Task<Void, Never>?
    private var searchTask: Task<Void, Never>?
    private var visible = false
    private(set) var reply: Reply?
    private(set) var cityError: String?
    var onConfiguration: () -> Void = {}
    var hasMinuteWake: Bool { minute.pending }
    var enabled: Bool { reply?.enabled == true }

    init(core: NativeCore, now: @escaping () -> Date = Date.init,
         calendar: @escaping @Sendable (Int64, Int64) async -> CalendarReading = DayPage.readCalendar,
         fetch: @escaping @Sendable (String) async -> String? = DayPage.fetchFeed) {
        self.core = core
        self.now = now
        self.calendar = calendar
        self.fetch = fetch
    }

    func load() { update("status") }

    @discardableResult
    func open() -> Task<Void, Never>? {
        guard update("open")?.enabled == true else { return nil }
        visible = true
        return read()
    }

    func close() {
        guard visible else { return }
        visible = false
        minute.cancel()
        calendarTask?.cancel()
        weatherTask?.cancel()
        quoteTask?.cancel()
        update("close")
    }

    @discardableResult
    func read(force: Bool = false) -> Task<Void, Never>? {
        guard visible, let bounds = update("status")?.bounds, bounds.count == 2 else { return nil }
        let previous = calendarTask
        previous?.cancel()
        let task = Task { [weak self, calendar] in
            await previous?.value
            guard !Task.isCancelled, self?.visible == true else { return }
            let result = await calendar(bounds[0], bounds[1])
            guard !Task.isCancelled, let self, self.visible else { return }
            self.update("calendar", ["authorized": result.authorized, "events": result.events.map(\.fields), "force": force])
        }
        calendarTask = task
        let current = now().timeIntervalSince1970
        minute.schedule(after: 60 - current.truncatingRemainder(dividingBy: 60)) { [weak self] in
            self?.read()
        }
        return task
    }

    func setEnabled(_ enabled: Bool) {
        if !enabled { close() }
        update("enable", ["enabled": enabled])
        onConfiguration()
    }

    func saveSymbols(_ symbols: String) {
        update("symbols", ["text": symbols])
    }

    func searchCity(_ city: String) {
        searchTask?.cancel()
        cityError = nil
        guard let url = update("search_city", ["city": city])?.search else {
            cityError = "Enter a city name."
            return
        }
        searchTask = Task { [weak self, fetch] in
            let body = await fetch(url)
            guard !Task.isCancelled, let self else { return }
            if let body { self.cityError = self.update("save_city", ["body": body])?.error }
            else { self.cityError = "Could not look up the city." }
        }
    }

    func grantCalendarAccess() {
        let status = EKEventStore.authorizationStatus(for: .event)
        if status == .denied || status == .restricted || status == .writeOnly {
            if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars") {
                NSWorkspace.shared.open(url)
            }
        } else if status == .notDetermined {
            Task { [weak self] in
                let store = EKEventStore()
                _ = try? await store.requestFullAccessToEvents()
                self?.read()
            }
        }
    }

    @discardableResult
    private func update(_ event: String, _ fields: [String: Any] = [:]) -> Reply? {
        let format = DateFormatter.dateFormat(fromTemplate: "j", options: 0, locale: .autoupdatingCurrent) ?? ""
        let result: Reply? = core.update(fields.merging([
            "kind": "day", "event": event, "now": Int64(now().timeIntervalSince1970),
            "time_zone": TimeZone.autoupdatingCurrent.identifier, "twelve_hour": format.contains("a"),
            "fahrenheit": UserDefaults.standard.string(forKey: "AppleTemperatureUnit")
                .map { $0 == "Fahrenheit" } ?? (Locale.autoupdatingCurrent.measurementSystem == .us)
        ]) { _, new in new })
        guard let result else { return nil }
        reply = result
        if let job = result.weather_job { fetchWeather(job) }
        if !result.quote_jobs.isEmpty { fetchQuotes(result.quote_jobs) }
        return result
    }

    private func fetchWeather(_ job: Job<Place>) {
        let previous = weatherTask
        previous?.cancel()
        weatherTask = Task { [weak self, fetch] in
            await previous?.value
            guard !Task.isCancelled, self?.visible == true else { return }
            let body = await fetch(job.url)
            guard !Task.isCancelled, let self, self.visible else { return }
            self.update("weather", ["place": job.name.fields, "body": body as Any? ?? NSNull()])
        }
    }

    private func fetchQuotes(_ jobs: [Job<String>]) {
        let previous = quoteTask
        previous?.cancel()
        quoteTask = Task { [weak self, fetch] in
            await previous?.value
            var bodies: [Any] = []
            for job in jobs {
                guard !Task.isCancelled, self?.visible == true else { return }
                let body = await fetch(job.url)
                bodies.append(body as Any? ?? NSNull())
            }
            guard !Task.isCancelled, let self, self.visible else { return }
            self.update("quotes", ["symbols": jobs.map(\.name), "bodies": bodies])
        }
    }

    nonisolated private static func readCalendar(_ start: Int64, _ end: Int64) async -> CalendarReading {
        let work = Task.detached(priority: .userInitiated) {
            guard !Task.isCancelled else { return CalendarReading(authorized: false, events: []) }
            return queryCalendar(start, end)
        }
        return await withTaskCancellationHandler {
            await work.value
        } onCancel: {
            work.cancel()
        }
    }

    nonisolated private static func queryCalendar(_ start: Int64, _ end: Int64) -> CalendarReading {
        guard EKEventStore.authorizationStatus(for: .event) == .fullAccess else {
            return .init(authorized: false, events: [])
        }
        let store = EKEventStore()
        let range = store.predicateForEvents(withStart: Date(timeIntervalSince1970: Double(start)),
            end: Date(timeIntervalSince1970: Double(end)), calendars: nil)
        let events = store.events(matching: range).map {
            let start = Int64($0.startDate.timeIntervalSince1970)
            return Event(id: "\($0.eventIdentifier ?? $0.calendarItemIdentifier)@\(start)", title: $0.title ?? "",
                         start: start, end: Int64($0.endDate.timeIntervalSince1970), allDay: $0.isAllDay)
        }
        return .init(authorized: true, events: events)
    }

    nonisolated private static func fetchFeed(_ address: String) async -> String? {
        let hosts = ["geocoding-api.open-meteo.com", "api.open-meteo.com", "query1.finance.yahoo.com"]
        guard let url = URLComponents(string: address), url.scheme == "https",
              url.user == nil, url.password == nil, url.port == nil || url.port == 443,
              let host = url.host, hosts.contains(host) else { return nil }
        let limit = 512 * 1024
        let result = await PageProcess.run("/usr/bin/curl", [
            "--disable", "--globoff", "--silent", "--show-error", "--fail", "--noproxy", "*",
            "--proto", "=https", "--max-time", "20", "--max-filesize", String(limit), "--", address
        ], timeout: 21, limit: limit)
        guard let body = try? result.get(),
              (try? JSONSerialization.jsonObject(with: Data(body.utf8))) != nil else { return nil }
        return body
    }
}

struct DayPageView: View {
    let page: DayPage

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceMD) {
            HStack(spacing: InterfaceDesign.spaceSM) {
                Button("Refresh") { page.read(force: true) }
                    .keyboardShortcut("r", modifiers: .command)
                KeycapBadge(title: "⌘ R")
                Spacer()
            }
            if let reply = page.reply {
                ModuleCard(reply.city ?? "Weather") {
                    if let weather = reply.weather {
                        if reply.weather_stale {
                            StatusChip(text: "Not current", symbol: "clock", tone: .warning)
                        }
                        HStack(spacing: InterfaceDesign.spaceLG) {
                            ForEach(Array(weather.enumerated()), id: \.offset) { _, hour in
                                VStack(spacing: InterfaceDesign.spaceXS) {
                                    Text(hour.title)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                    Image(systemName: hour.symbol ?? "cloud")
                                        .font(.body)
                                        .accessibilityLabel(hour.condition ?? "")
                                    Text(hour.detail)
                                        .font(.callout.monospacedDigit())
                                }
                            }
                        }
                    } else {
                        Text(reply.weather_failed ? "Weather unavailable" :
                             reply.city == nil ? "Choose a city in Settings." : "Loading weather…")
                            .foregroundStyle(.secondary)
                    }
                }
                ModuleCard(reply.calendar) {
                    if reply.events.isEmpty && reply.calendar == "Calendar" {
                        Text("No more events today").foregroundStyle(.secondary)
                    }
                    lines(reply.events)
                    if reply.more > 0 {
                        Text("+\(reply.more) more")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
                if !reply.symbols.isEmpty {
                    ModuleCard("Markets") {
                        if reply.quotes_stale {
                            StatusChip(text: "Not current", symbol: "clock", tone: .warning)
                        }
                        lines(reply.quotes)
                        if reply.quotes.isEmpty && !reply.loading {
                            Text("Quotes unavailable").foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }

    private func lines(_ rows: [DayPage.Line]) -> some View {
        ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
            if index > 0 { HairlineDivider() }
            HStack(spacing: InterfaceDesign.spaceSM) {
                Text(row.title).lineLimit(1)
                Spacer()
                Text(row.detail)
                    .font(.callout.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
    }
}
