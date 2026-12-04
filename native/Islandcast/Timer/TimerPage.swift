import AppKit
import Observation
import SwiftUI

@MainActor
@Observable
final class TimerPage {
    struct Reply: Decodable {
        let state: String
        let badge: String?
        let label: String?
        let ring: Bool
        let delay_ms: UInt64?
        let error: String?
    }

    private let core: NativeCore
    private let clock: () -> UInt64
    private let ring: () -> Void
    private let wake = OneShot()
    private var shown = false
    private(set) var enabled = true
    private(set) var reply: Reply?
    var onBadge: (String?, Bool) -> Void = { _, _ in }
    var hasWake: Bool { wake.pending }

    init(core: NativeCore, clock: @escaping () -> UInt64 = { NativeCore.monotonicMilliseconds },
         ring: @escaping () -> Void = { playIslandSound() }) {
        self.core = core
        self.clock = clock
        self.ring = ring
    }

    func setShown(_ shown: Bool) {
        guard self.shown != shown else { return }
        self.shown = shown
        update("tick")
    }

    func setEnabled(_ enabled: Bool) {
        guard enabled != self.enabled else { return }
        if !enabled {
            update("stop")
            wake.cancel()
        }
        self.enabled = enabled
    }

    func stop() { wake.cancel() }

    func update(_ event: String, text: String = "") {
        guard enabled else { return }
        let result: Reply? = core.update(["kind": "timer", "event": event, "now_ms": clock(),
                                          "shown": shown, "text": text])
        guard let result else { return }
        let changed = reply?.badge != result.badge || reply?.state != result.state
        reply = result
        wake.schedule(after: result.delay_ms.map { Double($0) / 1000 }) { [weak self] in self?.update("tick") }
        if result.ring { ring() }
        if changed { onBadge(result.badge, result.state == "paused") }
    }
}

@MainActor
func playIslandSound() {
    let sound = NSSound(named: "Glass")
    sound?.stop()
    sound?.play()
}

struct TimerPageView: View {
    let page: TimerPage
    @State private var duration = ""

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spacing) {
            if let badge = page.reply?.badge {
                ModuleCard {
                    Text(badge).font(.largeTitle.monospacedDigit().weight(.semibold))
                        .foregroundStyle(page.reply?.state == "paused" ? .secondary : .primary)
                    if let label = page.reply?.label, page.reply?.state != "finished" {
                        Text(label).foregroundStyle(.secondary)
                    }
                    HStack(spacing: InterfaceDesign.spacing) {
                        if page.reply?.state == "running" || page.reply?.state == "paused" {
                            Button(page.reply?.state == "paused" ? "Resume" : "Pause") { page.update("toggle") }
                                .buttonStyle(.islandProminent)
                        }
                        Button("+1m") { page.update("add_minute") }
                        Button("Reset") { page.update("reset") }
                        Button("Stop") { page.update("stop") }
                    }
                }
            } else {
                HStack(spacing: InterfaceDesign.spacing) {
                    InputField("Duration and label", text: $duration).onSubmit(start)
                    Button("Start", action: start)
                        .buttonStyle(.islandProminent)
                        .controlSize(.large)
                        .disabled(duration.trimmingCharacters(in: .whitespaces).isEmpty)
                }
                HStack(spacing: InterfaceDesign.spacing) {
                    ForEach(["5m", "10m", "15m", "25m"], id: \.self) { preset in
                        Button(preset) { page.update("start", text: preset) }
                    }
                }
            }
            if let error = page.reply?.error { StatusNote(text: error) }
        }
    }

    private func start() { page.update("start", text: duration) }
}
