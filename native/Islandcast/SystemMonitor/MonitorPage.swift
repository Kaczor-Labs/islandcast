import AppKit
import Observation
import SwiftUI

@MainActor
@Observable
final class MonitorPage {
    struct Line: Decodable, Identifiable {
        let id: String
        let title: String
        let detail: String?
    }

    struct Reading: Decodable {
        let line: String
        var badge: String? = nil
        var symbol: String? = nil
        var disk: String? = nil
        var network: String? = nil
        var volumes: [Line]? = nil
        var processes: [Line]? = nil
    }

    private let read: () async -> Reading?
    private let stop: () -> Void
    private let core: NativeCore?
    private let ejectVolume: @Sendable (String) -> (ejected: Bool, holder: String?)
    private let wake = OneShot()
    private var task: Task<Void, Never>?
    private var ejections: [String: Task<Void, Never>] = [:]
    private var visible = false
    private(set) var reading: Reading?
    private(set) var results: [String: String] = [:]
    var onBadge: (String?, String?) -> Void = { _, _ in }
    var hasScheduledRead: Bool { wake.pending }

    init(read: @escaping () async -> Reading?) {
        self.read = read
        self.stop = {}
        self.core = nil
        ejectVolume = SystemReadings.eject
    }

    init(core: NativeCore, sample: @escaping @Sendable () -> SystemReadings.Sample = SystemReadings.sample,
         eject: @escaping @Sendable (String) -> (ejected: Bool, holder: String?) = SystemReadings.eject) {
        self.core = core
        ejectVolume = eject
        self.stop = { _ = core.response(["kind": "system_monitor", "event": "stop"]) }
        self.read = {
            let sample = await Task.detached(priority: .userInitiated) { sample() }.value
            guard !Task.isCancelled,
                  let data = try? JSONEncoder().encode(sample),
                  var fields = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
            fields["kind"] = "system_monitor"
            fields["event"] = "sample"
            return core.update(fields)
        }
    }

    @discardableResult
    func open() -> Task<Void, Never> {
        visible = true
        reading = nil
        return sample(nextDelay: 0.5)
    }

    func close() {
        visible = false
        task?.cancel()
        task = nil
        wake.cancel()
        for task in ejections.values { task.cancel() }
        results.removeAll()
        stop()
    }

    private func sample(nextDelay: TimeInterval) -> Task<Void, Never> {
        let task = Task { [weak self, read] in
            guard !Task.isCancelled else { return }
            let value = await read()
            guard !Task.isCancelled, let self, self.visible else { return }
            self.reading = value ?? self.reading
            if let value { self.onBadge(value.badge, value.symbol) }
            self.wake.schedule(after: nextDelay) { [weak self] in _ = self?.sample(nextDelay: 2) }
        }
        self.task = task
        return task
    }

    func eject(_ path: String) {
        guard visible, ejections[path] == nil, let core,
              core.update(["kind": "system_monitor", "event": "begin_eject", "path": path], as: Bool.self) == true else { return }
        results[path] = "Ejecting…"
        ejections[path] = Task { [weak self, ejectVolume] in
            defer { self?.ejections[path] = nil }
            guard !Task.isCancelled else { return }
            let result = await Task.detached(priority: .userInitiated) { ejectVolume(path) }.value
            guard !Task.isCancelled, let self, self.visible else { return }
            let detail: String? = core.update(["kind": "system_monitor", "event": "finish_eject",
                "path": path, "ejected": result.ejected, "holder": result.holder as Any? ?? NSNull()])
            self.results[path] = detail
        }
    }
}

struct MonitorPageView: View {
    let page: MonitorPage

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceMD) {
            if let reading = page.reading {
                ModuleCard("Overview") {
                    Text(reading.line)
                        .font(.title3.weight(.semibold).monospacedDigit())
                    if reading.disk != nil || reading.network != nil {
                        HairlineDivider()
                        HStack(spacing: InterfaceDesign.spaceLG) {
                            if let disk = reading.disk {
                                Label(disk, systemImage: "internaldrive")
                                    .font(.callout.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                            if let network = reading.network {
                                Label(network, systemImage: "network")
                                    .font(.callout.monospacedDigit())
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                if let processes = reading.processes, !processes.isEmpty {
                    ModuleCard("Top processes") {
                        ForEach(Array(processes.enumerated()), id: \.element.id) { index, process in
                            if index > 0 { HairlineDivider() }
                            HStack(spacing: InterfaceDesign.spaceSM) {
                                Text(process.title).lineLimit(1)
                                Spacer()
                                if let detail = process.detail {
                                    Text(detail)
                                        .font(.callout.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                }
                if let volumes = reading.volumes, !volumes.isEmpty {
                    ModuleCard("Disks") {
                        ForEach(Array(volumes.enumerated()), id: \.element.id) { index, volume in
                            if index > 0 { HairlineDivider() }
                            HStack(spacing: InterfaceDesign.spaceSM) {
                                Label(volume.title, systemImage: "externaldrive")
                                    .lineLimit(1)
                                Spacer()
                                if let detail = page.results[volume.id] ?? volume.detail {
                                    Text(detail)
                                        .font(.callout)
                                        .foregroundStyle(.secondary)
                                }
                                Button("Eject") { page.eject(volume.id) }
                                    .disabled(page.results[volume.id] == "Ejecting…")
                            }
                        }
                    }
                }
            } else {
                ProgressView()
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, InterfaceDesign.spaceXL)
            }
        }
    }
}
