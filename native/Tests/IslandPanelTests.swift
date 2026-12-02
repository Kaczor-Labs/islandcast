import Combine
import AppKit
import Observation
import XCTest

final class IslandPanelTests: XCTestCase {
    @MainActor
    func testCompositionOnlyPublishesCommittedQuery() {
        let editor = SearchEditor()
        var queries: [String] = []
        editor.onQuery = { queries.append($0) }

        let automatic = NSRange(location: NSNotFound, length: 0)
        editor.insertText("a", replacementRange: automatic)
        editor.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0), replacementRange: automatic)
        XCTAssertTrue(editor.hasMarkedText())
        XCTAssertEqual(queries, ["a"])
        editor.insertText("日本", replacementRange: automatic)
        XCTAssertFalse(editor.hasMarkedText())
        XCTAssertEqual(editor.string, "a日本")
        XCTAssertEqual(queries, ["a", "a日本"])

        editor.setMarkedText("語", selectedRange: NSRange(location: 1, length: 0), replacementRange: automatic)
        editor.discardComposition()
        XCTAssertFalse(editor.hasMarkedText())
        XCTAssertEqual(editor.string, "a日本")
        XCTAssertEqual(queries, ["a", "a日本"])
    }
}

extension IslandPanelTests {
    func testReversalStartsFromTheInFlightOutline() {
        let pill = CGRect(x: 350, y: 680, width: 100, height: 24)
        let launcher = CGRect(x: 25, y: 229, width: 750, height: 475)
        let opening = PanelTransition(source: pill, destination: launcher, start: 0, duration: InterfaceDesign.grow)
        let midway = opening.frame(at: InterfaceDesign.grow / 2)
        XCTAssertLessThan(midway.width, launcher.width)
        XCTAssertGreaterThan(midway.width, pill.width)
        XCTAssertEqual(midway.maxY, pill.maxY)
        let closing = PanelTransition(source: midway, destination: pill, start: 1, duration: InterfaceDesign.shrink)
        XCTAssertEqual(closing.frame(at: 1), midway)
        XCTAssertEqual(closing.frame(at: 2), pill)
        let instant = PanelTransition(source: pill, destination: launcher, start: 2, duration: 0)
        XCTAssertEqual(instant.frame(at: 2), launcher)
    }

    @MainActor
    func testSettingsSearchAndDestructiveActionCancellation() throws {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        let preferences = Preferences(file: FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString).appendingPathComponent("settings.json"))
        let launcher = Launcher(core: core, preferences: preferences)
        let hotKey = LauncherHotKey(core: core, preferences: preferences, toggle: {})
        let settings = SettingsState(core: core, launcher: launcher, hotKey: hotKey, page: .general)
        hotKey.begin()
        XCTAssertTrue(hotKey.recording)
        settings.query = "resting pill size"
        let result = try XCTUnwrap(settings.results.first { $0.target == "Resting pill size" })
        settings.open(result)
        XCTAssertEqual(settings.page, .island)
        XCTAssertEqual(settings.jump?.target, "Resting pill size")
        XCTAssertFalse(hotKey.recording)
        XCTAssertTrue(settings.canGoBack)
        settings.goBack()
        XCTAssertEqual(settings.page, .general)
        XCTAssertNil(settings.jump)
        let reopened = SettingsState(core: core, launcher: launcher, hotKey: hotKey, page: .general)
        XCTAssertTrue(reopened.query.isEmpty)
        XCTAssertFalse(reopened.canGoBack)

        var executions = 0
        launcher.runSystemAction = { _, _, done in executions += 1; done(nil) }
        launcher.query("Shut Down")
        launcher.update("primary")
        XCTAssertNotNil(launcher.prompt)
        XCTAssertEqual(executions, 0)
        launcher.cancel()
        launcher.confirm()
        XCTAssertNil(launcher.prompt)
        XCTAssertEqual(executions, 0)
    }
}

extension IslandPanelTests {
    func testPushListenerPreservesExistingPathsAndReleasesSlowWriters() throws {
        var template = Array("/tmp/ic-push-test.XXXXXX".utf8CString)
        let name = template.withUnsafeMutableBufferPointer {
            mkdtemp($0.baseAddress!).map { String(cString: $0) }
        }
        let directory = URL(fileURLWithPath: try XCTUnwrap(name))
        defer { try? FileManager.default.removeItem(at: directory) }
        let path = directory.appendingPathComponent("island.sock").path
        let fixture = Data("keep this file".utf8)
        try fixture.write(to: URL(fileURLWithPath: path))
        XCTAssertThrowsError(try PushListener(path: path) { _ in nil })
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: path)), fixture)
        try FileManager.default.removeItem(atPath: path)

        var listener: PushListener? = try PushListener(path: path) { frame in
            frame == "{}\n" ? nil : "unexpected frame"
        }
        XCTAssertThrowsError(try PushListener(path: path) { _ in "wrong listener" })
        let slow = try connectPush(path)
        defer { close(slow) }
        XCTAssertEqual(send(slow, "{", 1, 0), 1)
        XCTAssertEqual(try reply(slow), "error: timed out\n")
        let healthy = try connectPush(path)
        defer { close(healthy) }
        XCTAssertEqual(send(healthy, "{}\n", 3, 0), 3)
        XCTAssertEqual(try reply(healthy), "ok\n")
        XCTAssertNotNil(listener)
        listener = nil
        XCTAssertFalse(FileManager.default.fileExists(atPath: path))
    }

    private func connectPush(_ path: String) throws -> Int32 {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = path.utf8CString
        let length = MemoryLayout<sockaddr_un>.size - MemoryLayout.size(ofValue: address.sun_path) + bytes.count
        address.sun_len = UInt8(length)
        withUnsafeMutableBytes(of: &address.sun_path) { storage in
            bytes.withUnsafeBytes { storage.copyBytes(from: $0) }
        }
        let descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw POSIXError(.EIO) }
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(descriptor, $0, socklen_t(length))
            }
        }
        guard result == 0 else {
            close(descriptor)
            throw POSIXError(.EIO)
        }
        return descriptor
    }

    private func reply(_ descriptor: Int32) throws -> String {
        var event = pollfd(fd: descriptor, events: Int16(POLLIN), revents: 0)
        guard poll(&event, 1, 4_000) == 1 else { throw POSIXError(.ETIMEDOUT) }
        return String(decoding: try FileHandle(fileDescriptor: descriptor).readToEnd() ?? Data(), as: UTF8.self)
    }
}

extension IslandPanelTests {
    func testOpeningAndClosingUseTheContractDurations() {
        let pill = CGRect(x: 350, y: 680, width: 100, height: 24)
        let launcher = CGRect(x: 25, y: 229, width: 750, height: 475)
        let open = PanelTransition.forMovement(from: pill, to: launcher, at: 0, expanded: true,
                                              animated: true, showsAnimations: true, reduceMotion: false)
        let close = PanelTransition.forMovement(from: launcher, to: pill, at: 0, expanded: false,
                                               animated: true, showsAnimations: true, reduceMotion: false)
        XCTAssertEqual(open?.duration, 0.18)
        XCTAssertEqual(close?.duration, 0.12)
        for expanded in [false, true] {
            let from = expanded ? pill : launcher
            let to = expanded ? launcher : pill
            XCTAssertNil(PanelTransition.forMovement(from: from, to: to, at: 0, expanded: expanded,
                                                     animated: true, showsAnimations: true, reduceMotion: true))
            XCTAssertNil(PanelTransition.forMovement(from: from, to: to, at: 0, expanded: expanded,
                                                     animated: true, showsAnimations: false, reduceMotion: false))
        }
    }

    @MainActor
    func testClosingReturnsFocusWithoutTakingItFromAnotherApp() {
        let islandPID: pid_t = 101
        var restored: [String] = []
        func close(previous: pid_t?, frontmost: pid_t?, visible: Bool = true, requested: Bool = true,
                   terminated: Bool = false) {
            PanelController.restoreFocus(requested: requested, previousPID: previous, previousTerminated: terminated,
                                         frontmostPID: frontmost, islandPID: islandPID, savedWindowVisible: visible,
                                         activate: { restored.append("app") }, makeKey: { restored.append("window") })
        }
        close(previous: islandPID, frontmost: islandPID)
        XCTAssertEqual(restored, ["window"])
        close(previous: 102, frontmost: islandPID, visible: false)
        XCTAssertEqual(restored, ["window", "app"])
        close(previous: islandPID, frontmost: islandPID, visible: false)
        close(previous: islandPID, frontmost: 102)
        close(previous: 102, frontmost: islandPID, requested: false)
        close(previous: 102, frontmost: islandPID, terminated: true)
        close(previous: nil, frontmost: islandPID)
        XCTAssertEqual(restored, ["window", "app"])
    }

    @MainActor
    func testClipboardChecksOnlyWhenTheSessionIsActiveAndAnEventArrives() {
        var version = 17
        let clipboard = ClipboardMonitor(changeCount: { version })
        var baselines: [Int] = []
        var changes: [Int] = []
        clipboard.baseline = { baselines.append($0) }
        let subscription = clipboard.changes.sink { changes.append($0) }
        defer {
            clipboard.stop()
            subscription.cancel()
        }
        clipboard.setEnabled(true)
        clipboard.launcherOpened()
        XCTAssertTrue(baselines.isEmpty)
        clipboard.sessionWake()
        XCTAssertEqual(baselines, [17])
        version = 18
        XCTAssertTrue(changes.isEmpty)
        clipboard.launcherOpened()
        XCTAssertEqual(changes, [18])
        clipboard.sessionResigned()
        version = 19
        clipboard.launcherOpened()
        XCTAssertEqual(changes, [18])
        clipboard.sessionWake()
        XCTAssertEqual(baselines, [17, 19])
    }

    @MainActor
    func testIMEEnterDoesNotActivateTheSelectedResult() {
        let editor = SearchEditor()
        let enter = NSSelectorFromString("insertNewline:")
        var activations = 0
        editor.onCommand = { selector, _ in
            guard selector == enter else { return false }
            activations += 1
            return true
        }
        let automatic = NSRange(location: NSNotFound, length: 0)
        editor.setMarkedText("に", selectedRange: NSRange(location: 1, length: 0), replacementRange: automatic)
        XCTAssertTrue(editor.hasMarkedText())
        editor.doCommand(by: enter)
        XCTAssertEqual(activations, 0)
        editor.insertText("日本", replacementRange: automatic)
        XCTAssertFalse(editor.hasMarkedText())
        XCTAssertEqual(activations, 0)
        editor.doCommand(by: enter)
        XCTAssertEqual(activations, 1)
    }

    @MainActor
    func testSettingsObservesTheApplicationCatalogueRefresh() async throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let bundle = root.appendingPathComponent("Fixture.app")
        let contents = bundle.appendingPathComponent("Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let info = try PropertyListSerialization.data(fromPropertyList: [
            "CFBundleIdentifier": "example.fixture", "CFBundleName": "Fixture", "CFBundlePackageType": "APPL"
        ], format: .xml, options: 0)
        try info.write(to: contents.appendingPathComponent("Info.plist"))
        let preferences = Preferences(file: root.appendingPathComponent("settings.json"))
        preferences.save(["launcherSearchScopes": [root.path]])
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        let launcher = Launcher(core: core, preferences: preferences)
        launcher.load()
        let changed = DispatchSemaphore(value: 0)
        let initial = withObservationTracking {
            launcher.items("applications", query: "")
        } onChange: {
            changed.signal()
        }
        XCTAssertTrue(initial.items.isEmpty)
        await launcher.refreshApplications().value
        XCTAssertEqual(launcher.items("applications", query: "").items.map(\.title), ["Fixture"])
        XCTAssertEqual(changed.wait(timeout: .now()), .success)
    }

    @MainActor
    func testApplicationIconIsLoadedOncePerPath() {
        var requests: [String] = []
        let icons = ApplicationIcons { path in
            requests.append(path)
            return NSImage(size: NSSize(width: 16, height: 16))
        }
        let first = icons.image(for: "/Applications/Fixture.app")
        let second = icons.image(for: "/Applications/Other.app")
        XCTAssertTrue(icons.image(for: "/Applications/Fixture.app") === first)
        XCTAssertTrue(icons.image(for: "/Applications/Other.app") === second)
        XCTAssertEqual(requests, ["/Applications/Fixture.app", "/Applications/Other.app"])
    }
}

extension IslandPanelTests {
    @MainActor
    func testNativeTextRowsUseTheCoreWithoutOpeningWindows() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: Array(root.path.utf8)))
        defer { core.close() }
        func request(_ input: [String: Any]) -> [String: Any]? {
            guard let reply = core.response(input) else { return nil }
            return (try? JSONSerialization.jsonObject(with: reply)) as? [String: Any]
        }
        XCTAssertEqual(request(["kind": "url_cleaner", "text": "https://example.com/?utm_source=test&page=2"])?["text"] as? String,
                       "https://example.com/?page=2")
        XCTAssertNotNil(request(["kind": "history", "event": "search", "query": "", "now": 1])?["rows"] as? [[String: Any]])
        XCTAssertEqual(request(["kind": "history", "event": "secret_begin", "now": 1])?["paused"] as? Bool, true)
        XCTAssertEqual(request(["kind": "history", "event": "secret_end", "now": 1, "version_at_end": 2])?["paused"] as? Bool, false)
        XCTAssertEqual(request(["kind": "emoji", "event": "deliver", "glyph": "👩‍💻", "now": 1])?["text"] as? String, "👩‍💻")
        XCTAssertNotNil(request(["kind": "text_items", "event": "quicklinks", "query": ""])?["rows"] as? [[String: Any]])
        XCTAssertNotNil(request(["kind": "text_items", "event": "snippets", "query": ""])?["rows"] as? [[String: Any]])
        XCTAssertNotNil(request(["kind": "launcher", "event": "calculator_history", "query": "", "now": 1])?["rows"] as? [[String: Any]])
    }
}

extension IslandPanelTests {
    func testDelayedPasteKeepsTheCapturedProcessAndClipboardVersion() {
        let paste = PasteGuard(target: 42, clipboard: 7)
        XCTAssertTrue(paste.canDeliver(frontmost: 42, changeCount: 7, terminated: false))
        XCTAssertFalse(paste.canDeliver(frontmost: 43, changeCount: 7, terminated: false))
        XCTAssertFalse(paste.canDeliver(frontmost: 42, changeCount: 8, terminated: false))
        XCTAssertFalse(paste.canDeliver(frontmost: 42, changeCount: 7, terminated: true))
    }

    @MainActor
    func testNativePasteboardMarksItsOwnWritesAndKeepsTheNewerCopy() {
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        let before = board.changeCount
        let now = HostPasteboard.write(["text": "👩‍💻", "internal": true], ifVersion: before, board: board)
        XCTAssertEqual(now, board.changeCount)
        XCTAssertEqual(board.string(forType: .string), "👩‍💻")
        XCTAssertTrue(board.types?.contains(HostPasteboard.marker) == true)
        XCTAssertNil(HostPasteboard.write(["text": "stale"], ifVersion: before, board: board))
        XCTAssertEqual(board.string(forType: .string), "👩‍💻")
    }

    @MainActor
    func testSnippetsRefuseSecureFieldsAndSecureInput() {
        XCTAssertTrue(PasteTarget.isEditable(role: "AXTextField", subrole: nil, secureInput: false))
        XCTAssertFalse(PasteTarget.isEditable(role: "AXTextField", subrole: "AXSecureTextField", secureInput: false))
        XCTAssertFalse(PasteTarget.isEditable(role: "AXTextArea", subrole: nil, secureInput: true))
        XCTAssertFalse(PasteTarget.isEditable(role: "AXButton", subrole: nil, secureInput: false))
    }
}
