import AppKit
import Combine

@MainActor
final class ClipboardMonitor: NSObject {
    let changes = PassthroughSubject<Int, Never>()
    var baseline: (Int) -> Void = { _ in }
    private let changeCount: () -> Int
    private var local: Any?
    private var global: Any?
    private var version: Int?
    private var enabled = false
    private var active = false
    private var pendingCheck: Task<Void, Never>?

    init(changeCount: @escaping () -> Int = { NSPasteboard.general.changeCount }) {
        self.changeCount = changeCount
    }

    func start() {
        let center = NSWorkspace.shared.notificationCenter
        center.addObserver(self, selector: #selector(sessionWake), name: NSWorkspace.sessionDidBecomeActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(sessionResigned), name: NSWorkspace.sessionDidResignActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(sessionWake), name: NSWorkspace.didWakeNotification, object: nil)
        center.addObserver(self, selector: #selector(sessionWake), name: NSWorkspace.screensDidWakeNotification, object: nil)
        center.addObserver(self, selector: #selector(activity), name: NSWorkspace.didActivateApplicationNotification, object: nil)
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        if session?[kCGSessionOnConsoleKey as String] as? Bool == true { sessionWake() }
    }

    func setEnabled(_ enabled: Bool) {
        guard enabled != self.enabled else { return }
        self.enabled = enabled
        if enabled && active { install() } else { suspend() }
    }

    func stop() {
        setEnabled(false)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
    }

    func launcherOpened() { check() }

    @objc func sessionWake() {
        let wasActive = active
        active = true
        if enabled { install() }
        if wasActive { activity() }
    }

    @objc func sessionResigned() {
        active = false
        suspend()
    }

    @objc func activity() {
        guard enabled, active else { return }
        pendingCheck?.cancel()
        pendingCheck = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(50))
            guard !Task.isCancelled else { return }
            self?.check()
        }
    }

    private func check() {
        guard enabled, active else { return }
        let current = changeCount()
        guard current != version else { return }
        version = current
        changes.send(current)
    }

    private func install() {
        guard local == nil, global == nil else { return }
        let current = changeCount()
        version = current
        baseline(current)
        let pointer: NSEvent.EventTypeMask = [.leftMouseUp, .rightMouseUp, .otherMouseUp]
        let mask: NSEvent.EventTypeMask = pointer.union(.keyUp)
        local = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            self?.activity()
            return event
        }
        global = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] _ in
            DispatchQueue.main.async { self?.activity() }
        }
    }

    private func suspend() {
        pendingCheck?.cancel()
        pendingCheck = nil
        if let local { NSEvent.removeMonitor(local) }
        if let global { NSEvent.removeMonitor(global) }
        local = nil
        global = nil
        version = nil
    }
}
