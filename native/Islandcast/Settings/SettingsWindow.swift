import AppKit
import SwiftUI

@MainActor
final class SettingsWindow: NSWindow {
    var capture: ((NSEvent) -> Bool)?
    var search: () -> Void = {}

    override func sendEvent(_ event: NSEvent) {
        if capture?(event) == true { return }
        super.sendEvent(event)
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if capture?(event) == true { return true }
        if event.modifierFlags.intersection([.command, .option, .control, .shift]) == .command {
            switch event.charactersIgnoringModifiers {
            case "f": search(); return true
            case "w": performClose(nil); return true
            default: break
            }
        }
        return super.performKeyEquivalent(with: event)
    }
}

@MainActor
final class SettingsController: NSObject, NSWindowDelegate {
    private let core: NativeCore
    private let preferences: Preferences
    private let launcher: Launcher
    private let hotKey: LauncherHotKey
    private let pages: IslandPages
    private let text: TextHost
    private let backup: BackupPageState
    private let capture: CaptureSettings?
    private var window: SettingsWindow?
    private var state: SettingsState?

    init(core: NativeCore, preferences: Preferences, launcher: Launcher, hotKey: LauncherHotKey, pages: IslandPages, text: TextHost, backup: BackupPageState, capture: CaptureSettings? = nil) {
        self.core = core
        self.preferences = preferences
        self.launcher = launcher
        self.hotKey = hotKey
        self.pages = pages
        self.text = text
        self.backup = backup
        self.capture = capture
    }

    func show(about: Bool, page: SettingsPage? = nil) {
        if let window, let state {
            if let page { state.open(page) } else if about { state.open(.about) }
            NSApp.activate()
            window.makeKeyAndOrderFront(nil)
            return
        }
        let state = SettingsState(core: core, launcher: launcher, hotKey: hotKey, page: page ?? (about ? .about : .general))
        let size = NSSize(width: 900, height: 700)
        let window = SettingsWindow(contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled, .closable, .resizable, .miniaturizable], backing: .buffered, defer: false)
        window.title = "Islandcast Settings"
        window.contentMinSize = size
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .darkAqua)
        window.sharingType = preferences.showsInCaptures ? .readOnly : .none
        window.delegate = self
        window.contentView = NSHostingView(rootView: SettingsView(state: state, preferences: preferences, pages: pages, text: text, backup: backup, capture: capture))
        window.center()
        window.setFrameAutosaveName("Islandcast Settings")
        window.search = { [weak state] in state?.focusSearch() }
        window.capture = { [weak hotKey, weak capture] event in
            let click = [.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(event.type)
            if let capture, capture.recording != nil {
                if event.type == .keyDown { capture.capture(event); return true }
                if click { capture.record(nil) }
                return false
            }
            guard let hotKey, hotKey.recording else { return false }
            if event.type == .keyDown { hotKey.capture(event); return true }
            if click { hotKey.cancel() }
            return false
        }
        capture?.apply()
        self.state = state
        self.window = window
        launcher.refreshApplications()
        NSApp.activate()
        window.makeKeyAndOrderFront(nil)
    }

    func update() {
        window?.sharingType = preferences.showsInCaptures ? .readOnly : .none
    }

    func windowDidResignKey(_ notification: Notification) {
        hotKey.cancel()
        capture?.record(nil)
    }

    func windowWillClose(_ notification: Notification) {
        hotKey.cancel()
        capture?.record(nil)
        state?.cancelHighlight()
        window?.delegate = nil
        window = nil
        state = nil
    }
}
