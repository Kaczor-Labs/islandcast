import AppKit
import Combine
import XCTest

// Mounts the real island panel, launcher and Settings window on temporary storage. Every action
// that would leave the app is recorded in `actions` instead, so a test never opens an app, a URL,
// a file or a process and never touches the pasteboard or the user's settings. The island pages read
// fixed sources, and the clipboard monitor reads a private pasteboard the test writes.
@MainActor
final class LiveIsland {
    nonisolated static let account = "13fbf6fc-5e98-4129-aa66-5135a7841ffa"
    nonisolated static let volume = "/fixture-disk"
    let core = NativeCore()
    let preferences: Preferences
    let launcher: Launcher
    let pages: IslandPages
    let controller: PanelController
    let pushes: PushBoard
    let hotKey: LauncherHotKey
    let settings: SettingsController
    let scripts = ScriptCommands(root: [])
    let text: TextHost
    let board = NSPasteboard.withUniqueName()
    let clipboard: ClipboardMonitor
    var mountsSettings = false
    var actions: [String] { recorder.items }
    private let recorder = Recorder()
    private var clipboardChanges: AnyCancellable?
    private(set) var panel: IslandPanel?
    private(set) var resting = CGRect.zero
    private let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    private let frameKey = "NSWindow Frame Islandcast Settings"
    private let savedFrame: Any?

    // `files` are written to the data folder first and open the core on it; without them the core keeps no files.
    init(_ values: [String: Any] = [:], files: [String: String] = [:]) {
        _ = NSApplication.shared
        savedFrame = UserDefaults.standard.object(forKey: frameKey)
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        for (name, contents) in files { try? Data(contents.utf8).write(to: folder.appendingPathComponent(name)) }
        XCTAssertTrue(core.open(dataRoot: files.isEmpty ? [] : Array(folder.path.utf8)))
        preferences = Preferences(file: folder.appendingPathComponent("settings.json"))
        // Low disk and battery notices read the runner's Mac; their badge would widen the pill and take clicks.
        let defaults: [String: Any] = ["islandAppearance": ["displays": "primaryDisplay"], "launcherSearchScopes": [],
                                       "animationsEnabled": false,
                                       "systemNotices": ["batteryEnabled": false, "diskEnabled": false]]
        preferences.save(defaults.merging(values) { $1 }, notify: false)
        // An empty data root gives the script scan no folder, so it never reads the user's script commands.
        launcher = Launcher(core: core, preferences: preferences, scripts: scripts)
        text = TextHost(storage: TextStorage(root: Array(folder.path.utf8)), board: board)
        launcher.features = text
        let recorder = recorder
        let instant = Date(timeIntervalSince1970: 1000)
        pages = IslandPages(core: core, preferences: preferences, launcher: launcher,
            usage: UsagePage(core: core, now: { 159 }) { id in
                recorder.add("usage:\(id)")
                return .init(error: "Fixture failure")
            },
            monitor: MonitorPage(core: core, sample: {
                .init(cpu: nil, used: 1 << 30, total: 1 << 33, pressure: 1, disk: nil, network: nil, processes: [],
                      volumes: [.init(path: LiveIsland.volume, name: "Fixture", ejectable: true, internal: false, local: true)])
            }, eject: { path in
                recorder.add("eject:\(path)")
                return (true, nil)
            }),
            music: MusicPage(core: core) { script, source in
                recorder.add(script)
                // A player that is not running prints nothing.
                return .success(source == .music ? "paused\u{1f}Fixture Song\u{1f}Fixture Artist\u{1f}Album\u{1f}200\u{1f}3" : "")
            },
            day: DayPage(core: core, now: { instant }, calendar: { _, _ in
                recorder.add("calendar")
                return .init(authorized: true, events: [])
            }, fetch: { url in
                recorder.add(url)
                return nil
            }),
            timer: TimerPage(core: core, clock: { 0 }) { recorder.add("ring") },
            alarms: AlarmPage(core: core, now: { instant }, zone: { "UTC" }) { recorder.add("ring") })
        pushes = PushBoard(core: core)
        clipboard = ClipboardMonitor(changeCount: { [board] in board.changeCount }, installKeyboard: { _ in nil })
        controller = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes,
                                     clipboard: clipboard, pages: pages)
        hotKey = LauncherHotKey(core: core, preferences: preferences) {}
        settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey,
                                      pages: pages, text: text, backup: BackupPageState(host: text))
        launcher.showSettings = { [unowned self] about in
            recorder.add(about ? "about" : "settings")
            guard mountsSettings else { return }
            controller.close()
            settings.show(about: about)
        }
        launcher.runWindowAction = { recorder.add($0) }
        launcher.runNoiseControl = { recorder.add($0); return nil }
        launcher.runVolume = { id, _ in recorder.add(id); return true }
        launcher.runSystemAction = { id, _, _ in recorder.add(id) }
        text.updateLauncher = { [unowned self] in launcher.update($0, $1) }
        clipboard.baseline = { [unowned self] in text.clipboard.baseline($0) }
        clipboardChanges = clipboard.changes.sink { [unowned self] in _ = text.clipboard.capture($0) }
        launcher.load()
        pages.day.load()
        pages.configure()
        controller.connectPages()
        launcher.runPageCommand = { [unowned self] id, query in
            recorder.add(id)
            pages.run(id, query: query)
        }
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
        pages.stop()
        clipboard.stop()
        clipboardChanges = nil
        text.stop()
        core.close()
        board.releaseGlobally()
        NSApp.accessibilitySetValue(false, forAttribute: enhancedInterface)
        var closed = false
        Task { await text.storage.stop(); await scripts.stop(); closed = true }
        settle("The storage did not close") { closed }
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

    // Opens the launcher, types `query` and runs `item` with Return, as a person opens a page or a sub-view.
    func run(_ item: String, typing query: String, file: StaticString = #filePath, line: UInt = #line) {
        guard let panel else { return XCTFail("The pill is not placed", file: file, line: line) }
        controller.toggle()
        settle("The launcher did not open", file: file, line: line) { panel.isKeyWindow }
        type(query, in: panel)
        select(item, in: panel, file: file, line: line)
        key(.return, in: panel)
    }

    // Escape leaves the page or sub-view for the root launcher, whose search takes typing again.
    func escapeToSearch(file: StaticString = #filePath, line: UInt = #line) {
        guard let panel else { return XCTFail("The pill is not placed", file: file, line: line) }
        key(.escape, in: panel)
        settle("Escape did not return to search", file: file, line: line) {
            panel.firstResponder === editor && text.page == nil
        }
        type("zq", in: panel)
        XCTAssertTrue(editor?.string.hasSuffix("zq") ?? false, file: file, line: line)
        XCTAssertTrue(launcher.screen.query.hasSuffix("zq"), "The root launcher did not take typing", file: file, line: line)
    }

    // SwiftUI buttons have no AppKit view of their own; each keeps a focus ring view over its frame, in
    // layout order. A click at its centre is a real click on the button.
    func press(_ index: Int, file: StaticString = #filePath, line: UInt = #line) {
        guard let panel else { return XCTFail("The pill is not placed", file: file, line: line) }
        let rings = all(NSView.self, in: panel.contentView).filter { String(describing: type(of: $0)) == "_FocusRingView" }
        guard rings.indices.contains(index) else { return XCTFail("No button \(index) among \(rings.count)", file: file, line: line) }
        let ring = rings[index]
        click(ring.convert(NSPoint(x: ring.bounds.midX, y: ring.bounds.midY), to: nil), in: panel)
    }
}

final class Recorder: @unchecked Sendable {
    private let lock = NSLock()
    private var list: [String] = []
    var items: [String] { lock.withLock { list } }
    func add(_ item: String) { lock.withLock { list.append(item) } }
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
// mouse-down is sent, and is sent here when nothing took it. Like the system's, each event has its own number
// and mouse-up has no pressure. AppKit ignores every gesture recognizer for a mouse-down that comes while one
// is still in Began (#295), so the click ends once no recognizer in the window is tracking it.
@MainActor
private var mouseEventNumber = 0

@MainActor
func click(_ point: NSPoint, in window: NSWindow) {
    let events = [(NSEvent.EventType.leftMouseDown, Float(1)), (.leftMouseUp, 0)].compactMap { type, pressure in
        mouseEventNumber += 1
        return NSEvent.mouseEvent(with: type, location: point, modifierFlags: [],
            timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
            eventNumber: mouseEventNumber, clickCount: 1, pressure: pressure)
    }
    guard events.count == 2 else { return XCTFail("Could not make a click") }
    NSApp.postEvent(events[1], atStart: false)
    NSApp.sendEvent(events[0])
    if let up = NSApp.nextEvent(matching: .leftMouseUp, until: .distantPast, inMode: .default, dequeue: true) {
        NSApp.sendEvent(up)
    }
    RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005))
    settle("A gesture recognizer is still tracking the click") {
        all(NSView.self, in: window.contentView).allSatisfy { view in
            view.gestureRecognizers.allSatisfy { $0.state != .began && $0.state != .changed }
        }
    }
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

private let enhancedInterface = NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")

// Reads the window's accessibility tree, as VoiceOver and UI automation do, for the element with `identifier`.
// SwiftUI builds that tree only for an assistive client, which announces itself with the attribute set here;
// `LiveIsland.stop` clears it. SwiftUI's elements answer the NSAccessibility methods without adopting the
// protocol, so each is read by its method name; list row proxies answer only the attribute API.
@MainActor
func element(_ identifier: String, in window: NSWindow?) -> NSObject? {
    NSApp.accessibilitySetValue(true, forAttribute: enhancedInterface)
    func read(_ node: NSObject, _ method: String, _ attribute: String) -> Any? {
        if node.responds(to: NSSelectorFromString(method)) { return node.value(forKey: method) }
        let legacy = NSSelectorFromString("accessibilityAttributeValue:")
        return node.responds(to: legacy) ? node.perform(legacy, with: attribute)?.takeUnretainedValue() : nil
    }
    func search(_ node: Any) -> NSObject? {
        guard let node = node as? NSObject else { return nil }
        if read(node, "accessibilityIdentifier", "AXIdentifier") as? String == identifier { return node }
        return (read(node, "accessibilityChildren", "AXChildren") as? [Any] ?? []).lazy.compactMap(search).first
    }
    return window.flatMap { search($0) }
}

// Finds the element by its identifier and clicks the centre of its accessibility frame.
@MainActor
@discardableResult
func click(_ identifier: String, in window: NSWindow, file: StaticString = #filePath, line: UInt = #line) -> NSObject? {
    settle("No accessibility element \(identifier)", file: file, line: line) { element(identifier, in: window) != nil }
    guard let found = element(identifier, in: window) else { return nil }
    guard let frame = (found as? NSAccessibilityElementProtocol)?.accessibilityFrame() else {
        XCTFail("No accessibility frame for \(identifier)", file: file, line: line)
        return nil
    }
    click(window.convertPoint(fromScreen: NSPoint(x: frame.midX, y: frame.midY)), in: window)
    return found
}

// Finds the element by its identifier and sends it the press action, as VoiceOver does. Settings is not the
// key window of the inactive test runner, so its SwiftUI controls take a click only to activate it.
@MainActor
func press(_ identifier: String, in window: NSWindow, file: StaticString = #filePath, line: UInt = #line) {
    settle("No accessibility element \(identifier)", file: file, line: line) { element(identifier, in: window) != nil }
    let pressed = (element(identifier, in: window) as AnyObject?)?.accessibilityPerformPress?() ?? false
    XCTAssertTrue(pressed, "\(identifier) did not take the press action", file: file, line: line)
}
