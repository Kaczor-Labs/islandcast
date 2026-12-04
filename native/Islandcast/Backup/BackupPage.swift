import AppKit
import Observation
import SwiftUI
import UniformTypeIdentifiers

@MainActor
@Observable
final class BackupPageState {
    struct Prepared {
        let name: String
        let token: String
        let count: Int
    }

    private let host: TextHost
    private(set) var prepared: Prepared?
    private(set) var busy = false
    private(set) var queued = false
    var notice: String?
    var confirm = false

    init(host: TextHost) {
        self.host = host
    }

    func startup(_ reply: [String: Any]) {
        if reply["restored"] as? Bool == true { notice = "Backup restored." }
        if let message = reply["error"] as? String { notice = "Could not restore the backup. \(message)" }
    }

    func export() {
        busy = true
        Task {
            let name = await host.request(["kind": "backup", "event": "name"])
            let panel = NSSavePanel()
            panel.nameFieldStringValue = name["name"] as? String ?? "Islandcast.islandcast"
            panel.allowedContentTypes = [UTType(filenameExtension: "islandcast") ?? .archive]
            guard await panel.begin() == .OK, let url = panel.url else { busy = false; return }
            let reply = await host.request(["kind": "backup", "event": "export", "path": url.path], worker: true)
            if let count = reply["skipped"] as? Int {
                notice = count == 0 ? "Backup exported." : "Backup exported. \(count) missing clipboard images were skipped."
            } else {
                notice = (reply["error"] as? String) ?? "Could not export the backup."
            }
            busy = false
        }
    }

    func choose() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [UTType(filenameExtension: "islandcast") ?? .archive]
        busy = true
        Task {
            guard await panel.begin() == .OK, let url = panel.url else { busy = false; return }
            let reply = await host.request(["kind": "backup", "event": "validate", "path": url.path], worker: true)
            if let token = reply["token"] as? String, let count = reply["count"] as? Int {
                if let prepared { _ = await host.request(["kind": "backup", "event": "cancel", "token": prepared.token]) }
                prepared = Prepared(name: url.lastPathComponent, token: token, count: count)
                notice = nil
            } else {
                notice = (reply["error"] as? String) ?? "Could not validate the backup."
            }
            busy = false
        }
    }

    func cancel() {
        guard let prepared else { return }
        self.prepared = nil
        Task { _ = await host.request(["kind": "backup", "event": "cancel", "token": prepared.token]) }
    }

    func restore() {
        guard let prepared else { return }
        busy = true
        Task {
            let reply = await host.request(["kind": "backup", "event": "confirm", "token": prepared.token])
            if reply["queued"] as? Bool == true {
                queued = true
                self.prepared = nil
                notice = "Backup ready. Quit and reopen Islandcast to restore it."
            } else {
                notice = (reply["error"] as? String) ?? "Could not prepare the restore."
            }
            busy = false
        }
    }
}

struct BackupPage: View {
    @Bindable var backup: BackupPageState
    let state: SettingsState

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            SettingsSection("Export") {
                HStack {
                    Text("Export Backup")
                    Spacer()
                    Button("Export…", action: backup.export).disabled(backup.busy)
                }
                .jump("Export Backup", state: state)
            }
            SettingsSection("Restore") {
                HStack {
                    Text("Backup File")
                    Spacer()
                    Button("Choose…", action: backup.choose).disabled(backup.busy || backup.queued)
                }
                .jump("Backup File", state: state)
                if let prepared = backup.prepared {
                    HStack {
                        Text(prepared.name)
                        Spacer()
                        Text("\(prepared.count) files").foregroundStyle(.secondary).monospacedDigit()
                    }
                    HStack {
                        Button("Cancel", action: backup.cancel)
                        Spacer()
                        Button("Restore Backup") { backup.confirm = true }
                            .foregroundStyle(InterfaceDesign.destructive)
                            .jump("Restore Backup", state: state)
                    }
                    .disabled(backup.busy)
                }
                if backup.queued {
                    HStack {
                        Text("Restart required")
                        Spacer()
                        Button("Quit Islandcast") { NSApp.terminate(nil) }
                    }
                }
                if backup.busy { ProgressView().controlSize(.small) }
                if let notice = backup.notice { Text(notice).foregroundStyle(.secondary) }
            }
        }
        .confirmationDialog("Restore this backup?", isPresented: $backup.confirm, titleVisibility: .visible) {
            Button("Restore Backup", role: .destructive, action: backup.restore)
        } message: {
            Text("Restoring replaces Islandcast’s settings and local feature data. The previous data is kept for recovery.")
        }
    }
}
