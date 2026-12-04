import Foundation
import Observation
import SwiftUI

@MainActor
@Observable
final class AlarmPage {
    struct Row: Decodable, Identifiable {
        let id: UInt64
        let time: String
        let label: String?
        let repeat_days: String
        let enabled: Bool
    }

    struct Reply: Decodable {
        let rows: [Row]
        let enabled: Bool
        let sound: Bool
        let full: Bool
        let badge: String?
        let ringing_label: String?
        let deadline: Int64?
        let ring: Bool
        let error: String?
    }

    private let core: NativeCore
    private let now: () -> Date
    private let zone: () -> String
    private let ring: () -> Void
    private let wake = OneShot()
    private(set) var reply: Reply?
    var onListChange: () -> Void = {}
    var onBadge: (String?) -> Void = { _ in }
    var hasWake: Bool { wake.pending }
    var enabled: Bool { reply?.enabled ?? true }

    init(core: NativeCore, now: @escaping () -> Date = Date.init,
         zone: @escaping () -> String = { TimeZone.autoupdatingCurrent.identifier },
         ring: @escaping () -> Void = { playIslandSound() }) {
        self.core = core
        self.now = now
        self.zone = zone
        self.ring = ring
    }

    func stop() { wake.cancel() }

    func update(_ event: String, _ fields: [String: Any] = [:]) {
        let instant = now().timeIntervalSince1970
        let result: Reply? = core.update(fields.merging([
            "kind": "alarm", "event": event, "now": Int64(instant), "time_zone": zone()
        ]) { _, new in new })
        guard let result else { return }
        let changed = reply?.badge != result.badge
        let commandsChanged = reply?.full != result.full || reply?.enabled != result.enabled
        reply = result
        wake.schedule(after: result.deadline.map { Double($0) - instant }) { [weak self] in self?.update("tick") }
        if result.ring { ring() }
        if changed { onBadge(result.badge) }
        if commandsChanged { onListChange() }
    }
}

struct AlarmPageView: View {
    let page: AlarmPage
    @State private var time = ""

    var body: some View {
        VStack(alignment: .leading, spacing: RoleTokens.rowVerticalPadding) {
            if let badge = page.reply?.badge {
                IslandCard {
                    VStack(alignment: .leading, spacing: RoleTokens.rowVerticalPadding) {
                        Text(page.reply?.ringing_label.map { "\(badge) · \($0)" } ?? badge).font(.headline.monospacedDigit())
                        HStack {
                            Button("Snooze 5 min") { page.update("snooze") }
                            Button("Dismiss") { page.update("dismiss") }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            IslandCard {
                VStack(alignment: .leading, spacing: RoleTokens.rowVerticalPadding) {
                    HStack {
                        TextField("Time, repeat and label", text: $time).onSubmit(add)
                        Button("Add Alarm", action: add).disabled(time.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                    if let error = page.reply?.error { Text(error).foregroundStyle(.secondary) }
                    ForEach(page.reply?.rows ?? []) { alarm in
                        HStack {
                            Toggle(isOn: Binding(get: { alarm.enabled }, set: {
                                page.update($0 ? "enable" : "disable", ["id": alarm.id])
                            })) {
                                Text([alarm.time, alarm.label, alarm.repeat_days.isEmpty ? nil : alarm.repeat_days]
                                    .compactMap { $0 }.joined(separator: " · ")).monospacedDigit()
                            }
                            .tint(InterfaceDesign.outline)
                            Spacer()
                            Button("Delete", role: .destructive) { page.update("delete", ["id": alarm.id]) }
                                .tint(InterfaceDesign.destructive)
                        }
                    }
                }
            }
        }
    }

    private func add() {
        page.update("add", ["text": time])
        if page.reply?.error == nil { time = "" }
    }
}
