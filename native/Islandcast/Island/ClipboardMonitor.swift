import AppKit
import Combine

@MainActor
final class ClipboardMonitor: NSObject {
    private struct Reply: Decodable {
        let action: String?
        let interval_ms: TimeInterval
        let tolerance_ms: TimeInterval
    }

    let changes = PassthroughSubject<Int, Never>()
    private let core: NativeCore
    private let changeCount: () -> Int
    private(set) var timer: Timer?
    private var local: Any?
    private var global: Any?
    private var version: Int?
    private var readPreference: Task<Void, Never>?

    init(core: NativeCore, changeCount: @escaping () -> Int = { NSPasteboard.general.changeCount }) {
        self.core = core
        self.changeCount = changeCount
    }

    func start() {
        let center = NSWorkspace.shared.notificationCenter
        center.addObserver(self, selector: #selector(sessionWake), name: NSWorkspace.sessionDidBecomeActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(sessionResigned), name: NSWorkspace.sessionDidResignActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(screenWake), name: NSWorkspace.didWakeNotification, object: nil)
        center.addObserver(self, selector: #selector(screenWake), name: NSWorkspace.screensDidWakeNotification, object: nil)
        center.addObserver(self, selector: #selector(activity), name: NSWorkspace.didActivateApplicationNotification, object: nil)
        let session = CGSessionCopyCurrentDictionary() as? [String: Any]
        if session?[kCGSessionOnConsoleKey as String] as? Bool == true { sessionWake() }
        readPreference = Task { [weak self] in
            let enabled = await Task.detached { NativeCore.readClipboardPreference() }.value
            guard !Task.isCancelled else { return }
            self?.setEnabled(enabled)
        }
    }

    func setEnabled(_ enabled: Bool) {
        send(enabled ? "enable" : "disable")
    }

    func stop() {
        readPreference?.cancel()
        readPreference = nil
        setEnabled(false)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
    }

    func launcherOpened() { send("launcher_opened") }

    @objc func sessionWake() { send("session_wake") }
    @objc func sessionResigned() { send("session_resigned") }
    @objc private func screenWake() { send("screen_wake") }
    @objc private func activity() { send("activity") }
    @objc private func tick() {
        let idle = CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: CGEventType(rawValue: UInt32.max)!)
        let bounded = idle.isFinite ? max(0, min(idle, 86_400)) : 86_400
        send("tick", idle: UInt64(bounded * 1_000))
    }

    private func send(_ event: String, idle: UInt64 = 0) {
        let reply: Reply? = core.update([
            "kind": "clipboard", "event": event, "now_ms": NativeCore.monotonicMilliseconds, "idle_ms": idle
        ])
        guard let reply else { return }
        switch reply.action {
        case "baseline":
            version = changeCount()
            startTimer(reply)
        case "wake":
            removeMonitors()
            check()
            startTimer(reply)
        case "check":
            check()
        case "rest":
            check()
            if installMonitors() {
                stopTimer()
            } else {
                send("input_monitors_unavailable")
            }
        case "stop":
            stopTimer()
            removeMonitors()
            version = nil
        case "suspend":
            stopTimer()
            removeMonitors()
        default:
            break
        }
    }

    private func check() {
        let current = changeCount()
        guard current != version else { return }
        version = current
        changes.send(current)
    }

    private func startTimer(_ reply: Reply) {
        guard timer == nil else { return }
        let wake = Timer(timeInterval: reply.interval_ms / 1_000, target: self,
                         selector: #selector(tick), userInfo: nil, repeats: true)
        wake.tolerance = reply.tolerance_ms / 1_000
        RunLoop.main.add(wake, forMode: .common)
        timer = wake
    }

    private func stopTimer() {
        timer?.invalidate()
        timer = nil
    }

    private func installMonitors() -> Bool {
        let pointer: NSEvent.EventTypeMask = [.mouseMoved, .leftMouseDown, .rightMouseDown,
            .otherMouseDown, .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .scrollWheel]
        let keyboard: NSEvent.EventTypeMask = [.keyDown, .flagsChanged]
        local = NSEvent.addLocalMonitorForEvents(matching: pointer.union(keyboard)) { [weak self] event in
            self?.activity()
            return event
        }
        let mask = AXIsProcessTrusted() ? pointer.union(keyboard) : pointer
        global = NSEvent.addGlobalMonitorForEvents(matching: mask) { [weak self] _ in
            DispatchQueue.main.async { self?.activity() }
        }
        return local != nil || global != nil
    }

    private func removeMonitors() {
        if let local { NSEvent.removeMonitor(local) }
        if let global { NSEvent.removeMonitor(global) }
        local = nil
        global = nil
    }
}
