import AppKit
import SwiftUI

@MainActor
final class SettingsWindow: NSWindow {
    var capture: ((NSEvent) -> Bool)?
    var search: () -> Void = {}

    override func makeFirstResponder(_ responder: NSResponder?) -> Bool {
        let made = super.makeFirstResponder(responder)
        whitenFieldEditor()
        return made
    }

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
    private var window: SettingsWindow?
    private var state: SettingsState?

    init(core: NativeCore, preferences: Preferences, launcher: Launcher, hotKey: LauncherHotKey, pages: IslandPages, text: TextHost, backup: BackupPageState) {
        self.core = core
        self.preferences = preferences
        self.launcher = launcher
        self.hotKey = hotKey
        self.pages = pages
        self.text = text
        self.backup = backup
    }

    func show(about: Bool) {
        if let window, let state {
            if about { state.open(.about) }
            NSApp.activate()
            window.makeKeyAndOrderFront(nil)
            return
        }
        let state = SettingsState(core: core, launcher: launcher, hotKey: hotKey, page: about ? .about : .general)
        let size = NSSize(width: 900, height: 700)
        let window = SettingsWindow(contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.title = "Islandcast Settings"
        // One dark surface from edge to edge; the page's own header names it.
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.contentMinSize = size
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .darkAqua)
        window.sharingType = preferences.showsInCaptures ? .readOnly : .none
        window.delegate = self
        window.contentView = NSHostingView(rootView: SettingsView(state: state, preferences: preferences, pages: pages, text: text, backup: backup))
        window.center()
        window.setFrameAutosaveName("Islandcast Settings")
        window.search = { [weak state] in state?.focusSearch() }
        window.capture = { [weak hotKey] event in
            guard let hotKey, hotKey.recording else { return false }
            if event.type == .keyDown { hotKey.capture(event); return true }
            if [.leftMouseDown, .rightMouseDown, .otherMouseDown].contains(event.type) { hotKey.cancel() }
            return false
        }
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
    }

    func windowWillClose(_ notification: Notification) {
        hotKey.cancel()
        state?.cancelHighlight()
        window?.delegate = nil
        window = nil
        state = nil
    }
}
