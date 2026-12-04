import Foundation
import Observation
import SwiftUI

@MainActor
@Observable
final class UsagePage {
    struct Window: Decodable {
        let label: String
        let remaining_percent: Double
        let reset: String?
        let pace: String?
    }

    struct Card: Decodable, Identifiable {
        let id: String
        let label: String
        let provider: String
        let plan: String?
        let windows: [Window]
        let error: String?
    }

    struct Check {
        var report: [String: Any]? = nil
        var error: String? = nil
    }

    private struct Account: Codable {
        let id: String
        let provider: String
        let label: String
        let binary: String?
        let profile: String?
        let pinned: Bool
    }

    private struct Request: Encodable {
        let op = "ai_usage"
        let account: Account
        let now: Int64
    }

    private struct Reply: Decodable {
        let cards: [Card]
        let due: [Account]
        let load_error: Bool
    }

    private let core: NativeCore
    private let now: () -> Int64
    private let fetch: (Account, Int64) async -> Check?
    private var task: Task<Void, Never>?
    private var visible = false
    private(set) var cards: [Card] = []
    private(set) var loadError = false
    private(set) var workerUnavailable = false

    init(core: NativeCore, now: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970) },
         executable: URL? = Bundle.main.executableURL, fetch: ((String) async -> Check?)? = nil) {
        self.core = core
        self.now = now
        self.fetch = { account, now in
            if let fetch { return await fetch(account.id) }
            do {
                let data = try await ToolsWorker.run(Request(account: account, now: now), executable: executable)
                guard let report = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
                    throw POSIXError(.EPROTO)
                }
                return Check(report: report)
            } catch is CancellationError {
                return nil
            } catch {
                return Check(error: error.localizedDescription)
            }
        }
    }

    @discardableResult
    func open() -> Task<Void, Never>? {
        visible = true
        workerUnavailable = false
        return start(update("open"))
    }

    func close() {
        visible = false
        task?.cancel()
        task = nil
        _ = update("close")
    }

    @discardableResult
    func refresh() -> Task<Void, Never>? {
        guard visible else { return nil }
        let previous = task
        previous?.cancel()
        task = nil
        return start(update("refresh"), after: previous)
    }

    @discardableResult
    private func start(_ due: [Account], after previous: Task<Void, Never>? = nil) -> Task<Void, Never>? {
        guard !due.isEmpty, task == nil else { return nil }
        let task = Task { [weak self, fetch, now] in
            await previous?.value
            for account in due {
                guard !Task.isCancelled else { return }
                let check = await fetch(account, now())
                guard !Task.isCancelled else { return }
                if let check {
                    var fields: [String: Any] = ["id": account.id]
                    fields["report"] = check.report
                    fields["error"] = check.error
                    _ = self?.update("complete", fields)
                } else {
                    self?.workerUnavailable = true
                }
            }
            self?.task = nil
        }
        self.task = task
        return task
    }

    private func update(_ event: String, _ fields: [String: Any] = [:]) -> [Account] {
        let reply: Reply? = core.update(fields.merging(["kind": "usage", "event": event, "now": now()]) { _, new in new })
        guard let reply else { return [] }
        cards = reply.cards
        loadError = reply.load_error
        return reply.due
    }
}

struct UsagePageView: View {
    let page: UsagePage

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceMD) {
            if !page.cards.isEmpty {
                HStack {
                    Text("\(page.cards.count) \(page.cards.count == 1 ? "account" : "accounts")")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Button("Refresh") { page.refresh() }
                }
            }
            if page.workerUnavailable {
                ModuleCard {
                    HStack(spacing: InterfaceDesign.spaceSM) {
                        Image(systemName: "exclamationmark.triangle")
                            .foregroundStyle(InterfaceDesign.statusWarning)
                            .accessibilityHidden(true)
                        Text("Live usage checks are unavailable.").foregroundStyle(.secondary)
                    }
                }
            }
            if page.loadError {
                ModuleCard {
                    HStack(spacing: InterfaceDesign.spaceSM) {
                        Image(systemName: "exclamationmark.triangle")
                            .foregroundStyle(InterfaceDesign.statusDanger)
                            .accessibilityHidden(true)
                        Text("Islandcast set aside an unreadable AI Usage account list.")
                    }
                }
            }
            if page.cards.isEmpty && !page.loadError {
                ContentUnavailableView("No accounts", systemImage: "chart.bar")
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, InterfaceDesign.spaceXL)
            }
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), alignment: .top), count: min(2, max(1, page.cards.count))),
                      alignment: .leading, spacing: InterfaceDesign.spaceSM) {
                ForEach(page.cards) { card in
                    ModuleCard {
                        HStack(alignment: .firstTextBaseline, spacing: InterfaceDesign.spaceSM) {
                            Text(card.label.isEmpty ? card.provider : card.label)
                                .font(.headline)
                                .lineLimit(1)
                            Spacer()
                            let meta = [card.provider, card.plan].compactMap { $0 }.joined(separator: " · ")
                            if !meta.isEmpty {
                                StatusChip(text: meta)
                            }
                        }
                        if !card.windows.isEmpty {
                            HairlineDivider()
                        }
                        ForEach(Array(card.windows.enumerated()), id: \.offset) { _, window in
                            let tone: StatusTone = window.remaining_percent <= 10 ? .danger : (window.remaining_percent <= 25 ? .warning : .neutral)
                            VStack(alignment: .leading, spacing: InterfaceDesign.spaceXS) {
                                HStack {
                                    Text(window.label).font(.callout)
                                    Spacer()
                                    Text("\(window.remaining_percent.formatted())% left")
                                        .font(.callout.monospacedDigit())
                                        .foregroundStyle(tone == .neutral ? AnyShapeStyle(.primary) : AnyShapeStyle(tone.color))
                                }
                                ProgressMeter(value: window.remaining_percent / 100.0, tone: tone, label: window.label)
                                if window.reset != nil || window.pace != nil {
                                    HStack {
                                        if let reset = window.reset { Text("Resets in \(reset)") }
                                        Spacer()
                                        if let pace = window.pace { Text(pace) }
                                    }
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                }
                            }
                        }
                        if let error = card.error {
                            HairlineDivider()
                            HStack(alignment: .top, spacing: InterfaceDesign.spaceXS) {
                                Image(systemName: "exclamationmark.triangle")
                                    .font(.caption)
                                    .foregroundStyle(InterfaceDesign.statusWarning)
                                    .accessibilityHidden(true)
                                Text(error)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
        }
    }
}
