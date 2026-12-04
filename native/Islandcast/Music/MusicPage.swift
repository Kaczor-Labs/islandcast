import AppKit
import Observation
import SwiftUI

@MainActor
@Observable
final class MusicPage {
    enum Source: String, CaseIterable, Sendable {
        case music, spotify

        var bundle: String { self == .music ? "com.apple.Music" : "com.spotify.client" }
        var notice: Notification.Name {
            .init(bundle + (self == .music ? ".playerInfo" : ".PlaybackStateChanged"))
        }
        var name: String { self == .music ? "Music" : "Spotify" }
        var durationKey: String { self == .music ? "Total Time" : "Duration" }
    }

    struct Reply: Decodable {
        let badge: String?
        let script: String?
        let target: String?
        let title: String?
        let artist: String?
        let album: String?
        let source: String?
        let playing: Bool
        let elapsed: String?
        let duration: String?
        let progress: Double?
    }

    typealias Runner = (String, Source) async -> Result<String, PageProcess.Failure>

    private let core: NativeCore
    private let run: Runner
    private let redraw = OneShot()
    private var observers: [any NSObjectProtocol] = []
    private var snapshots: Task<Void, Never>?
    private var controlTask: Task<Void, Never>?
    private var visible = false
    private var announcements: [Source: UInt64] = [:]
    private(set) var enabled = false
    private(set) var reply: Reply?
    private(set) var errors: [Source: PageProcess.Failure] = [:]
    var onBadge: (String?) -> Void = { _ in }
    var hasRedraw: Bool { redraw.pending }

    init(core: NativeCore, run: @escaping Runner = { script, _ in
        await PageProcess.run("/usr/bin/osascript", ["-e", script], timeout: 2, limit: 32_768)
    }) {
        self.core = core
        self.run = run
    }

    func setEnabled(_ enabled: Bool, observe: Bool = true) {
        guard self.enabled != enabled else { return }
        self.enabled = enabled
        if enabled {
            update("enable")
            if observe { startObserving() }
        } else {
            close()
            controlTask?.cancel()
            controlTask = nil
            let center = DistributedNotificationCenter.default()
            for observer in observers { center.removeObserver(observer) }
            observers.removeAll()
            announcements.removeAll()
            errors.removeAll()
            update("disable")
        }
    }

    @discardableResult
    func open() -> Task<Void, Never> {
        visible = true
        errors.removeAll()
        update("tick")
        let task = Task { [weak self] in
            guard let self, self.enabled, !Task.isCancelled else { return }
            async let music: Void = self.read(.music)
            async let spotify: Void = self.read(.spotify)
            _ = await (music, spotify)
        }
        snapshots?.cancel()
        snapshots = task
        return task
    }

    func close() {
        visible = false
        snapshots?.cancel()
        snapshots = nil
        redraw.cancel()
    }

    func control(_ control: String) {
        guard enabled, controlTask == nil else { return }
        let running = Source.allCases.filter { !NSRunningApplication.runningApplications(withBundleIdentifier: $0.bundle).isEmpty }
        let result = update("control", ["control": control, "running": running.map(\.rawValue)])
        guard let script = result?.script, let target = result?.target, let source = Source(rawValue: target) else { return }
        controlTask = Task { [weak self, run] in
            let result = await run(script, source)
            guard !Task.isCancelled else { return }
            self?.controlTask = nil
            self?.setError(result, for: source)
        }
    }

    private func read(_ source: Source) async {
        guard !Task.isCancelled, visible, let script = update("script", ["source": source.rawValue])?.script else { return }
        let revision = announcements[source]
        let result = await run(script, source)
        guard !Task.isCancelled, visible else { return }
        setError(result, for: source)
        if case .success(let output) = result, announcements[source] == revision {
            update("snapshot", ["source": source.rawValue, "output": output])
        }
    }

    private func setError(_ result: Result<String, PageProcess.Failure>, for source: Source) {
        if case .failure(let error) = result { errors[source] = error }
        else { errors[source] = nil }
    }

    private func startObserving() {
        let center = DistributedNotificationCenter.default()
        observers = Source.allCases.map { source in
            center.addObserver(forName: source.notice, object: nil, queue: .main) { [weak self] notification in
                guard let info = notification.userInfo else { return }
                let state = info["Player State"] as? String
                let title = info["Name"] as? String
                let artist = info["Artist"] as? String
                let album = info["Album"] as? String
                let duration = (info[source.durationKey] as? NSNumber)?.doubleValue
                let position = (info["Playback Position"] as? NSNumber)?.doubleValue
                MainActor.assumeIsolated {
                    guard let self, self.enabled else { return }
                    self.announcements[source, default: 0] &+= 1
                    var fields: [String: Any] = ["source": source.rawValue]
                    fields["state"] = state
                    fields["title"] = title
                    fields["artist"] = artist
                    fields["album"] = album
                    fields["duration"] = duration.flatMap { $0.isFinite ? $0 : nil }
                    fields["position"] = position.flatMap { $0.isFinite ? $0 : nil }
                    self.update("announcement", fields)
                }
            }
        }
    }

    @discardableResult
    private func update(_ event: String, _ fields: [String: Any] = [:]) -> Reply? {
        let result: Reply? = core.update(fields.merging([
            "kind": "music", "event": event, "now_ms": NativeCore.monotonicMilliseconds
        ]) { _, new in new })
        guard let result else { return nil }
        let changed = reply?.badge != result.badge
        reply = result
        if changed { onBadge(result.badge) }
        if visible && result.playing {
            if !redraw.pending { redraw.schedule(after: 1) { [weak self] in self?.update("tick") } }
        } else {
            redraw.cancel()
        }
        return result
    }
}

struct MusicPageView: View {
    let page: MusicPage

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceMD) {
            ModuleCard {
                if let reply = page.reply, let title = reply.title, !title.isEmpty {
                    HStack(alignment: .firstTextBaseline, spacing: InterfaceDesign.spaceSM) {
                        Text(title)
                            .font(.title2.weight(.semibold))
                            .lineLimit(2)
                        Spacer()
                        if let source = reply.source, !source.isEmpty {
                            StatusChip(text: source, symbol: reply.playing ? "waveform" : "pause")
                        }
                    }
                    let subtitle = [reply.artist, reply.album].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
                    if !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                    if let progress = reply.progress {
                        ProgressMeter(value: progress, label: "Playback position")
                            .padding(.top, InterfaceDesign.spaceXS)
                    }
                    if let elapsed = reply.elapsed {
                        HStack {
                            Text(elapsed)
                            Spacer()
                            if let duration = reply.duration { Text(duration) }
                        }
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                    }
                } else {
                    Text("Nothing playing")
                        .font(.body)
                        .foregroundStyle(.secondary)
                }
                HairlineDivider()
                HStack(spacing: InterfaceDesign.spaceSM) {
                    Button("Previous", systemImage: "backward.fill") { page.control("previous") }
                    Button(page.reply?.playing == true ? "Pause" : "Play",
                           systemImage: page.reply?.playing == true ? "pause.fill" : "play.fill") { page.control("play_pause") }
                    Button("Next", systemImage: "forward.fill") { page.control("next") }
                }
            }
            ForEach(MusicPage.Source.allCases, id: \.self) { source in
                if let error = page.errors[source] {
                    HStack(spacing: InterfaceDesign.spaceXS) {
                        Image(systemName: "exclamationmark.triangle")
                            .font(.caption)
                            .foregroundStyle(InterfaceDesign.statusWarning)
                            .accessibilityHidden(true)
                        Text(message(error, source: source))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private func message(_ error: PageProcess.Failure, source: MusicPage.Source) -> String {
        switch error {
        case .denied: "\(source.name) Automation access was denied."
        case .timedOut: "\(source.name) did not respond within two seconds."
        case .cancelled: "\(source.name) request was cancelled."
        case .unavailable: "\(source.name) is unavailable."
        }
    }
}
