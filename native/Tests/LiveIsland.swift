import AppKit
import XCTest

// Mounts the real island panel, launcher and Settings window on temporary storage. Every action
// that would leave the app is recorded in `actions` instead, so a test never opens an app, a URL,
// a file or a process and never touches the pasteboard or the user's settings.
@MainActor
final class LiveIsland {
    let core = NativeCore()
    let preferences: Preferences
    let launcher: Launcher
    let pages: IslandPages
    let controller: PanelController
    let pushes: PushBoard
    let hotKey: LauncherHotKey
    let settings: SettingsController
    let scripts = ScriptCommands(root: [])
    var mountsSettings = false
    private(set) var actions: [String] = []
    private(set) var panel: IslandPanel?
    private(set) var resting = CGRect.zero
    private let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    private let frameKey = "NSWindow Frame Islandcast Settings"
    private let savedFrame: Any?

    init(_ values: [String: Any] = [:]) {
        _ = NSApplication.shared
        savedFrame = UserDefaults.standard.object(forKey: frameKey)
        XCTAssertTrue(core.open(dataRoot: []))
        preferences = Preferences(file: folder.appendingPathComponent("settings.json"))
        // Low disk and battery notices read the runner's Mac; their badge would widen the pill and take clicks.
        let defaults: [String: Any] = ["islandAppearance": ["displays": "primaryDisplay"], "launcherSearchScopes": [],
                                       "animationsEnabled": false,
                                       "systemNotices": ["batteryEnabled": false, "diskEnabled": false]]
        preferences.save(defaults.merging(values) { $1 }, notify: false)
        // An empty data root gives the script scan no folder, so it never reads the user's script commands.
        launcher = Launcher(core: core, preferences: preferences, scripts: scripts)
        pages = IslandPages(core: core, preferences: preferences, launcher: launcher)
        pushes = PushBoard(core: core)
        controller = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes,
                                     clipboard: ClipboardMonitor(changeCount: { 0 }), pages: pages)
        hotKey = LauncherHotKey(core: core, preferences: preferences) {}
        let text = TextHost()
        settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey,
                                      pages: pages, text: text, backup: BackupPageState(host: text))
        launcher.showSettings = { [unowned self] about in
            actions.append(about ? "about" : "settings")
            guard mountsSettings else { return }
            controller.close()
            settings.show(about: about)
        }
        launcher.runWindowAction = { [unowned self] in actions.append($0) }
        launcher.runNoiseControl = { [unowned self] in actions.append($0); return nil }
        launcher.runVolume = { [unowned self] id, _ in actions.append(id); return true }
        launcher.runSystemAction = { [unowned self] id, _, _ in actions.append(id) }
        launcher.load()
        pages.notices.configure(preferences.values["systemNotices"] as? [String: Any] ?? [:])
        controller.connectPages()
        launcher.runPageCommand = { [unowned self] id, _ in actions.append(id) }
    }

    @discardableResult
    func place() -> IslandPanel {
        let panel = controller.makePanel()
        controller.place()
        self.panel = panel
        resting = panel.frame
        return panel
    }

    func stop() {
        settingsWindow?.close()
        controller.close(animated: false)
        panel?.orderOut(nil)
        core.close()
        var closed = false
        Task { await scripts.stop(); closed = true }
        settle("The script storage did not close") { closed }
        try? FileManager.default.removeItem(at: folder)
        UserDefaults.standard.set(savedFrame, forKey: frameKey)
    }

    var editor: SearchEditor? { find(SearchEditor.self, in: panel?.contentView) }
    var settingsWindow: SettingsWindow? { NSApp.windows.lazy.compactMap { $0 as? SettingsWindow }.first { $0.isVisible } }
    var searchFrame: CGRect {
        let width = min(PanelLayout.width, panel?.screen?.visibleFrame.width ?? PanelLayout.width)
        return CGRect(x: resting.midX - width / 2, y: resting.maxY - PanelLayout.searchHeight,
                      width: width, height: PanelLayout.searchHeight)
    }

    var fullHeight: CGFloat { min(PanelLayout.height, resting.maxY - (panel?.screen?.visibleFrame.minY ?? 0)) }
    var selected: String? { launcher.screen.rows.first { $0.row == launcher.screen.selection }?.item }

    func select(_ item: String, in window: NSWindow, file: StaticString = #filePath, line: UInt = #line) {
        for _ in launcher.screen.rows where selected != item { key(.down, in: window) }
        XCTAssertEqual(selected, item, "\(item) is not among \(launcher.screen.rows.map(\.item))", file: file, line: line)
    }
}

enum Key {
    case escape, `return`, up, down, delete
    var code: UInt16 { switch self { case .escape: 53; case .return: 36; case .up: 126; case .down: 125; case .delete: 51 } }
    var characters: String {
        switch self {
        case .escape: "\u{1B}"
        case .return: "\r"
        case .up: "\u{F700}"
        case .down: "\u{F701}"
        case .delete: "\u{7F}"
        }
    }
}

// Waits on state, not on time: the run loop turns until the condition holds; the cap only stops a hang.
@MainActor
func settle(_ message: @autoclosure () -> String = "", file: StaticString = #filePath, line: UInt = #line,
            until done: () -> Bool) {
    let cap = Date().addingTimeInterval(2)
    while !done(), Date() < cap { RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005)) }
    XCTAssertTrue(done(), message(), file: file, line: line)
}

@MainActor
func type(_ text: String, in window: NSWindow) {
    for character in text { key(0, String(character), in: window) }
}

@MainActor
func key(_ named: Key, _ flags: NSEvent.ModifierFlags = [], in window: NSWindow) {
    key(named.code, named.characters, flags, in: window)
}

@MainActor
func key(_ code: UInt16, _ characters: String, _ flags: NSEvent.ModifierFlags = [], in window: NSWindow) {
    for type in [NSEvent.EventType.keyDown, .keyUp] {
        guard let event = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: characters,
            charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code) else { continue }
        NSApp.sendEvent(event)
    }
    RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005))
}

// A list tracks the mouse in its own loop that dequeues mouse-up, so mouse-up waits in the queue before
// mouse-down is sent, and is sent here when nothing took it.
@MainActor
func click(_ point: NSPoint, in window: NSWindow) {
    let events = [NSEvent.EventType.leftMouseDown, .leftMouseUp].compactMap { type in
        NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)
    }
    guard events.count == 2 else { return XCTFail("Could not make a click") }
    NSApp.postEvent(events[1], atStart: false)
    NSApp.sendEvent(events[0])
    if let up = NSApp.nextEvent(matching: .leftMouseUp, until: .distantPast, inMode: .default, dequeue: true) {
        NSApp.sendEvent(up)
    }
    RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005))
}

@MainActor
func find<T: NSView>(_ type: T.Type, in view: NSView?) -> T? {
    all(type, in: view).first
}

// SwiftUI draws text and buttons itself and exposes no accessibility tree without a client, so tests
// read what AppKit backs: text fields, lists, windows, focus and frames.
@MainActor
func all<T: NSView>(_ type: T.Type, in view: NSView?) -> [T] {
    guard let view else { return [] }
    return ((view as? T).map { [$0] } ?? []) + view.subviews.flatMap { all(type, in: $0) }
}

// Command-F, as a person focuses the Settings search; returns the field once it holds the keyboard.
@MainActor
func focusSearch(in window: NSWindow, file: StaticString = #filePath, line: UInt = #line) -> NSTextField? {
    settle("Settings has no search field", file: file, line: line) { field("Search Settings", in: window) != nil }
    key(3, "f", .command, in: window)
    let search = field("Search Settings", in: window)
    settle("Command-F did not focus the search", file: file, line: line) {
        (window.firstResponder as? NSText)?.delegate === search
    }
    return search
}

@MainActor
func field(_ placeholder: String, in window: NSWindow?) -> NSTextField? {
    all(NSTextField.self, in: window?.contentView).first { $0.isEditable && $0.placeholderString == placeholder }
}
