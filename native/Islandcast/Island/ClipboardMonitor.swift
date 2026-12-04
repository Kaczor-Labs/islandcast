import AppKit
import Combine

@MainActor
final class ClipboardMonitor: NSObject {
    let changes = PassthroughSubject<Int, Never>()
    var baseline: (Int) -> Void = { _ in }
    private let changeCount: () -> Int
    private let installKeyboard: @MainActor (@escaping @MainActor () -> Void) -> (() -> Void)?
    private var removeKeyboard: (() -> Void)?
    private(set) var fallbackTimer: Timer?
    private var local: Any?
    private var global: Any?
    private var version: Int?
    private var enabled = false
    private var allowsFallback = true
    private var active = false
    private var pendingCheck: Task<Void, Never>?

    init(changeCount: @escaping () -> Int = { NSPasteboard.general.changeCount },
         installKeyboard: @escaping @MainActor (@escaping @MainActor () -> Void) -> (() -> Void)? = ClipboardMonitor.keyboardMonitor) {
        self.changeCount = changeCount
        self.installKeyboard = installKeyboard
    }

    private static func keyboardMonitor(_ activity: @escaping @MainActor () -> Void) -> (() -> Void)? {
        guard AXIsProcessTrusted(),
              let monitor = NSEvent.addGlobalMonitorForEvents(matching: .keyUp, handler: { _ in
                  DispatchQueue.main.async { activity() }
              }) else { return nil }
        return { NSEvent.removeMonitor(monitor) }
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
    }

    func setEnabled(_ enabled: Bool, fallback: Bool = true) {
        guard enabled != self.enabled || fallback != allowsFallback else { return }
        self.enabled = enabled
        allowsFallback = fallback
        if enabled && active {
            install()
            updateFallback()
        } else {
            suspend()
        }
    }

    func stop() {
        setEnabled(false)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
    }

    func launcherOpened() { check() }

    @objc func sessionWake() {
        let wasActive = active
        active = true
        if enabled {
            install()
            updateFallback()
        }
        if wasActive { activity() }
    }

    @objc func screenWake() { activity() }

    @objc func sessionResigned() {
        active = false
        suspend()
    }

    @objc func activity() {
        guard enabled, active else { return }
        updateFallback()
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
        guard version == nil else { return }
        let current = changeCount()
        version = current
        baseline(current)
        let pointer: NSEvent.EventTypeMask = [.leftMouseUp, .rightMouseUp, .otherMouseUp]
        let mask: NSEvent.EventTypeMask = pointer.union(.keyUp)
        local = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            self?.activity()
            return event
        }
        global = NSEvent.addGlobalMonitorForEvents(matching: pointer) { [weak self] _ in
            DispatchQueue.main.async { self?.activity() }
        }
    }

    private func updateFallback() {
        if removeKeyboard == nil {
            removeKeyboard = installKeyboard { [weak self] in self?.activity() }
        }
        if !allowsFallback || removeKeyboard != nil {
            fallbackTimer?.invalidate()
            fallbackTimer = nil
        } else if fallbackTimer == nil {
            let timer = Timer(timeInterval: 0.5, target: self, selector: #selector(pollFallback),
                              userInfo: nil, repeats: true)
            timer.tolerance = 0.1
            RunLoop.main.add(timer, forMode: .common)
            fallbackTimer = timer
        }
    }

    @objc private func pollFallback() {
        guard enabled, active else { return }
        check()
        updateFallback()
    }

    private func suspend() {
        pendingCheck?.cancel()
        pendingCheck = nil
        fallbackTimer?.invalidate()
        fallbackTimer = nil
        removeKeyboard?()
        removeKeyboard = nil
        if let local { NSEvent.removeMonitor(local) }
        if let global { NSEvent.removeMonitor(global) }
        local = nil
        global = nil
        version = nil
    }
}
