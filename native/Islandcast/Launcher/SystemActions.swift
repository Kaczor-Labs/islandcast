import AppKit

@MainActor
final class SystemActions: NSObject {
    private var restarting: [pid_t: String] = [:]
    private var observing = false

    func open(_ path: String) {
        NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: path), configuration: .init())
    }

    private func running(_ path: String) -> NSRunningApplication? {
        NSWorkspace.shared.runningApplications.first {
            $0.bundleURL?.resolvingSymlinksInPath().path == path
        }
    }

    func quit(_ path: String, force: Bool) {
        guard let app = running(path) else { return }
        if force { app.forceTerminate() } else { app.terminate() }
    }

    func restart(_ path: String) {
        guard let app = running(path) else {
            open(path)
            return
        }
        let pid = app.processIdentifier
        if !observing {
            NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(terminated(_:)),
                name: NSWorkspace.didTerminateApplicationNotification, object: nil)
            observing = true
        }
        restarting[pid] = path
        if !app.terminate() { restarting.removeValue(forKey: pid) }
    }

    @objc private func terminated(_ notification: Notification) {
        guard let app = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
              let path = restarting.removeValue(forKey: app.processIdentifier) else { return }
        open(path)
    }

    func run(_ id: String, targets: [NSRunningApplication], finish: @escaping @MainActor @Sendable (String?) -> Void) {
        switch id {
        case "quit-all-apps":
            for app in targets { app.terminate() }
            finish(nil)
        case "hide-other-apps":
            NSWorkspace.shared.hideOtherApplications()
            finish(nil)
        case "unhide-all-apps":
            for app in NSWorkspace.shared.runningApplications where app.isHidden { app.unhide() }
            finish(nil)
        case "open-trash":
            let trash = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".Trash")
            finish(NSWorkspace.shared.open(trash) ? nil : "Could not open the Trash.")
        case "restart":
            script("tell application \"System Events\" to restart", finish)
        case "shut-down":
            script("tell application \"System Events\" to shut down", finish)
        case "log-out":
            script("tell application \"System Events\" to log out", finish)
        case "empty-trash":
            script("tell application \"Finder\" to empty trash", finish)
        case "toggle-appearance":
            script("""
            tell application "System Events" to tell appearance preferences
                set dark mode to not dark mode
            end tell
            """, finish)
        case "toggle-mute":
            script("set volume output muted not (output muted of (get volume settings))", finish)
        case "volume-0", "volume-25", "volume-50", "volume-75", "volume-100":
            script("set volume output volume \(id.dropFirst("volume-".count))", finish)
        case "sleep":
            process("/usr/bin/pmset", ["sleepnow"], finish)
        case "sleep-displays":
            process("/usr/bin/pmset", ["displaysleepnow"], finish)
        case "show-screen-saver":
            process("/usr/bin/open", ["-a", "ScreenSaverEngine"], finish)
        case "show-desktop":
            process("/usr/bin/open", ["-a", "Mission Control", "--args", "1"], finish)
        default:
            finish("This system action is unavailable.")
        }
    }

    private func script(_ source: String, _ finish: @escaping @MainActor @Sendable (String?) -> Void) {
        process("/usr/bin/osascript", ["-e", source], finish)
    }

    private func process(_ executable: String, _ arguments: [String], _ finish: @escaping @MainActor @Sendable (String?) -> Void) {
        let task = Process()
        task.executableURL = URL(fileURLWithPath: executable)
        task.arguments = arguments
        let errors = Pipe()
        task.standardError = errors
        task.terminationHandler = { process in
            let diagnostic: String?
            if process.terminationStatus == 0 {
                diagnostic = nil
            } else {
                let bytes = errors.fileHandleForReading.readDataToEndOfFile()
                let message = String(decoding: bytes, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
                diagnostic = message.isEmpty ? "The system action failed." : message
            }
            DispatchQueue.main.async { finish(diagnostic) }
        }
        do {
            try task.run()
        } catch {
            finish(error.localizedDescription)
        }
    }
}
