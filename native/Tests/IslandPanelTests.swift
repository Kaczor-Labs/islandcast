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
    @MainActor
    func testLauncherRoutesTextAndPageCommands() throws {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        let preferences = Preferences(file: FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString).appendingPathComponent("settings.json"))
        let launcher = Launcher(core: core, preferences: preferences)
        let features = TextHost()
        launcher.features = features
        defer { features.closed() }
        var pageCommands: [String] = []
        var pageQueries: [String] = []
        launcher.runPageCommand = { id, query in
            pageCommands.append(id)
            pageQueries.append(query)
        }
        launcher.load()
        launcher.update("page_commands", ["pages": ["day": true]])

        launcher.query("Search Emoji")
        let emoji = try XCTUnwrap(launcher.screen.rows.first { $0.item == "command:search-emoji" }?.row)
        launcher.update("row", ["row": emoji])
        XCTAssertEqual(features.page, .emoji)
        XCTAssertTrue(pageCommands.isEmpty)

        features.closed()
        launcher.query("Day")
        let day = try XCTUnwrap(launcher.screen.rows.first { $0.item == "day:open" }?.row)
        launcher.update("row", ["row": day])
        XCTAssertEqual(pageCommands, ["day:open"])
        XCTAssertEqual(pageQueries, ["Day"])
        XCTAssertNil(features.page)
    }

    func testReversalStartsFromTheInFlightOutline() {
        let pill = CGRect(x: 350, y: 680, width: 100, height: 24)
        let launcher = CGRect(x: 25, y: 229, width: 750, height: 475)
        let opening = PanelTransition(source: pill, destination: launcher, start: 0, duration: RoleTokens.islandGrow)
        let midway = opening.frame(at: RoleTokens.islandGrow / 2)
        XCTAssertLessThan(midway.width, launcher.width)
        XCTAssertGreaterThan(midway.width, pill.width)
        XCTAssertEqual(midway.maxY, pill.maxY, accuracy: 1e-9)
        let closing = PanelTransition(source: midway, destination: pill, start: 1, duration: RoleTokens.islandShrink)
        XCTAssertEqual(closing.frame(at: 1), midway)
        XCTAssertEqual(closing.frame(at: 2), pill)
        let instant = PanelTransition(source: pill, destination: launcher, start: 2, duration: 0)
        XCTAssertEqual(instant.frame(at: 2), launcher)
    }

    func testCurveIsACriticallyDampedSpringWithoutOvershoot() {
        XCTAssertEqual(PanelTransition.curve(0), 0)
        XCTAssertEqual(PanelTransition.curve(1), 1)
        XCTAssertGreaterThan(PanelTransition.curve(0.5), 0.75)
        var previous = 0.0
        for step in 1...200 {
            let fraction = Double(step) / 200
            let value = PanelTransition.curve(fraction)
            XCTAssertGreaterThan(value, previous)
            XCTAssertLessThanOrEqual(value, 1)
            previous = value
        }
        for fraction in [0.05, 0.1, 0.2, 0.3] {
            XCTAssertGreaterThan(PanelTransition.curve(fraction), fraction * fraction * (3 - 2 * fraction))
        }
        XCTAssertEqual(PanelTransition.curve(1.5), 1)
        XCTAssertEqual(PanelTransition.curve(-1), 0)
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

        settings.query = "system monitor"
        let monitor = try XCTUnwrap(settings.results.first { $0.target == "System Monitor" })
        settings.open(monitor)
        XCTAssertEqual(settings.page, .island)
        XCTAssertEqual(settings.jump?.target, "System Monitor")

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
    func testPushListenerDescriptorsAreCloseOnExec() throws {
        var template = Array("/tmp/ic-push-test.XXXXXX".utf8CString)
        let name = template.withUnsafeMutableBufferPointer {
            mkdtemp($0.baseAddress!).map { String(cString: $0) }
        }
        let directory = URL(fileURLWithPath: try XCTUnwrap(name))
        defer { try? FileManager.default.removeItem(at: directory) }
        let path = directory.appendingPathComponent("island.sock").path
        let inspected = expectation(description: "Inspect both push descriptors")
        let listener = try PushListener(path: path, inspectDescriptors: { listener, client in
            XCTAssertEqual(fcntl(listener, F_GETFD), FD_CLOEXEC, "Listening socket")
            XCTAssertEqual(fcntl(client, F_GETFD), FD_CLOEXEC, "Accepted socket")
            inspected.fulfill()
        }) { _ in nil }
        try withExtendedLifetime(listener) {
            let client = try connectPush(path)
            defer { close(client) }
            XCTAssertEqual(send(client, "{}\n", 3, 0), 3)
            XCTAssertEqual(try reply(client), "ok\n")
            wait(for: [inspected], timeout: 1)
        }
    }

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
    @MainActor
    func testNotchedGeometryTucksIdleAndClampsActiveAndOpenFrames() {
        let screenFrame = CGRect(x: 0, y: 0, width: 1024, height: 665)
        let visibleFrame = CGRect(x: 0, y: 0, width: 1024, height: 633)
        let notch: CGFloat = 32

        let wideBase = CGRect(x: 442, y: 639, width: 140, height: 26)
        let narrowTuck = PanelController.restingFrame(base: wideBase, screenFrame: screenFrame,
                                                      visibleWidth: visibleFrame.width, notch: notch,
                                                      housingWidth: 126, hasActivity: false)
        XCTAssertEqual(narrowTuck.width, 126)
        XCTAssertEqual(narrowTuck.height, notch)
        XCTAssertEqual(narrowTuck.maxY, screenFrame.maxY)

        let compactBase = CGRect(x: 462, y: 639, width: 100, height: 26)
        let wideTuck = PanelController.restingFrame(base: compactBase, screenFrame: screenFrame,
                                                    visibleWidth: visibleFrame.width, notch: notch,
                                                    housingWidth: 180, hasActivity: false)
        XCTAssertEqual(wideTuck.width, 180)
        XCTAssertEqual(wideTuck.height, notch)
        XCTAssertEqual(wideTuck.maxY, screenFrame.maxY)

        let chin = PanelController.restingFrame(base: compactBase, screenFrame: screenFrame,
                                                visibleWidth: visibleFrame.width, notch: notch,
                                                housingWidth: 180, hasActivity: true)
        XCTAssertEqual(chin.width, 180 + 2 * NotchShape.earRadius)
        XCTAssertEqual(chin.height, notch + compactBase.height)
        XCTAssertEqual(chin.maxY, screenFrame.maxY)

        let overflowBase = CGRect(x: 0, y: 639, width: visibleFrame.width, height: 26)
        let clampedChin = PanelController.restingFrame(base: overflowBase, screenFrame: screenFrame,
                                                       visibleWidth: visibleFrame.width, notch: notch,
                                                       housingWidth: 126, hasActivity: true)
        XCTAssertEqual(clampedChin.width, visibleFrame.width)

        let oddResting = PanelController.restingFrame(base: compactBase, screenFrame: screenFrame,
                                                      visibleWidth: visibleFrame.width, notch: notch,
                                                      housingWidth: 127, hasActivity: false)
        let open = PanelController.openFrame(resting: oddResting, visibleFrame: visibleFrame,
                                             notch: notch, full: true)
        XCTAssertEqual(open.frame.maxY, oddResting.maxY)
        XCTAssertEqual(open.frame.origin.x, floor(open.frame.origin.x))
        XCTAssertLessThanOrEqual(open.frame.width, visibleFrame.width)

        let notchless = PanelController.restingFrame(base: wideBase, screenFrame: screenFrame,
                                                     visibleWidth: visibleFrame.width, notch: 0,
                                                     housingWidth: 126, hasActivity: false)
        XCTAssertEqual(notchless, wideBase)
    }

    @MainActor
    func testLegacyClipboardFilesHitsRedirectToClipboardWithoutDuplicatingPage() {
        let legacyPage = SettingsState.Result(id: "legacy-page", page: "Clipboard & Files",
                                              title: "Clipboard & Files", breadcrumb: "Clipboard & Files",
                                              target: nil)
        let clipboardPage = SettingsState.Result(id: "clipboard-page", page: "Clipboard",
                                                 title: "Clipboard", breadcrumb: "Clipboard",
                                                 target: nil)
        let settingHit = SettingsState.Result(id: "clean-links", page: "Clipboard & Files",
                                              title: "Clean Copied Links", breadcrumb: "Clipboard & Files · Links",
                                              target: "Clean Copied Links")
        let normalized = SettingsState.normalizeResults([legacyPage, clipboardPage, settingHit], availableActions: [])
        XCTAssertEqual(normalized.map(\.id), ["clipboard-page", "clean-links"])
        XCTAssertEqual(normalized.last?.page, SettingsPage.clipboard.rawValue)
        XCTAssertEqual(normalized.last?.breadcrumb, "Clipboard · Links")
        XCTAssertEqual(SettingsPage(searchPage: "Clipboard"), .clipboard)
        XCTAssertEqual(SettingsPage(searchPage: "Clipboard & Files"), .clipboard)
    }

    @MainActor
    func testLauncherCaptureCommandsExcludeTaildropPrefix() {
        let expected: Set<String> = [
            "command:nc-screenshot-area",
            "command:nc-screenshot-display",
            "command:nc-edit-last-screenshot",
            "command:nc-record-area",
            "command:nc-record-window",
            "command:nc-record-screen",
            "command:nc-stop-recording",
            "command:nc-cancel-capture",
        ]
        XCTAssertEqual(Launcher.captureCommands, expected)
        XCTAssertFalse(Launcher.captureCommands.contains("command:nc-taildrop-send"))
    }

    func testOpeningAndClosingUseTheContractDurations() {
        let pill = CGRect(x: 350, y: 680, width: 100, height: 24)
        let launcher = CGRect(x: 25, y: 229, width: 750, height: 475)
        let open = PanelTransition.forMovement(from: pill, to: launcher, at: 0, expanded: true,
                                              animated: true, showsAnimations: true, reduceMotion: false)
        let close = PanelTransition.forMovement(from: launcher, to: pill, at: 0, expanded: false,
                                               animated: true, showsAnimations: true, reduceMotion: false)
        XCTAssertEqual(open?.duration, 0.11)
        XCTAssertEqual(close?.duration, 0.09)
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
    func testInactiveClipboardSessionHasNoScheduledTimer() throws {
        let clipboard = ClipboardMonitor(changeCount: { 17 }, installKeyboard: { _ in nil })
        defer { clipboard.stop() }
        clipboard.setEnabled(true)
        XCTAssertNil(clipboard.fallbackTimer)
        clipboard.sessionWake()
        let timer = try XCTUnwrap(clipboard.fallbackTimer)
        XCTAssertTrue(timer.isValid)
        XCTAssertEqual(timer.timeInterval, 0.5)
        XCTAssertEqual(timer.tolerance, 0.1)
        clipboard.sessionResigned()
        XCTAssertFalse(timer.isValid)
        XCTAssertNil(clipboard.fallbackTimer)
        clipboard.launcherOpened()
        XCTAssertNil(clipboard.fallbackTimer)
        clipboard.sessionWake()
        XCTAssertTrue(clipboard.fallbackTimer?.isValid == true)
        XCTAssertFalse(clipboard.fallbackTimer === timer)
    }

    @MainActor
    func testClipboardFallbackRunsOnlyInActiveSessionWithoutKeyboardMonitor() throws {
        var version = 17
        @MainActor final class Keyboard { var available = false }
        let keyboard = Keyboard()
        let clipboard = ClipboardMonitor(changeCount: { version }, installKeyboard: { _ in
            keyboard.available ? {} : nil
        })
        var baselines: [Int] = []
        var changes: [Int] = []
        clipboard.baseline = { baselines.append($0) }
        let subscription = clipboard.changes.sink { changes.append($0) }
        defer {
            clipboard.stop()
            subscription.cancel()
        }
        clipboard.setEnabled(true)
        clipboard.screenWake()
        XCTAssertTrue(baselines.isEmpty)
        XCTAssertNil(clipboard.fallbackTimer)

        clipboard.sessionWake()
        XCTAssertEqual(baselines, [17])
        let fallback = try XCTUnwrap(clipboard.fallbackTimer)
        version = 18
        fallback.fire()
        XCTAssertEqual(changes, [18])

        keyboard.available = true
        clipboard.activity()
        XCTAssertNil(clipboard.fallbackTimer)
        XCTAssertFalse(fallback.isValid)
        version = 19
        XCTAssertEqual(changes, [18])
        clipboard.launcherOpened()
        XCTAssertEqual(changes, [18, 19])

        clipboard.sessionResigned()
        keyboard.available = false
        clipboard.screenWake()
        XCTAssertNil(clipboard.fallbackTimer)
        clipboard.sessionWake()
        let next = try XCTUnwrap(clipboard.fallbackTimer)
        clipboard.sessionResigned()
        XCTAssertFalse(next.isValid)
        XCTAssertNil(clipboard.fallbackTimer)
        clipboard.setEnabled(true, fallback: false)
        clipboard.sessionWake()
        XCTAssertNil(clipboard.fallbackTimer)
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

final class SystemAdapterTests: XCTestCase {
    @MainActor
    func testAudioQueueMatchesEachCompletionByID() {
        var requests: [String] = []
        var completionID = 0
        var results: [String] = []
        let adapters = SystemAdapters { request in
            let event = request["event"] as? String
            switch event {
            case "start", "stop":
                return Data("true".utf8)
            case "step_volume", "toggle_mute":
                requests.append(event ?? "")
                return Data("{\"id\":\(requests.count)}".utf8)
            case "snapshot":
                return Data("{\"audio_command\":{\"id\":\(completionID)}}".utf8)
            default:
                return nil
            }
        }
        let changed = Notification.Name("IslandcastDisplaySoundChanged")
        adapters.start()
        defer { adapters.stop() }
        XCTAssertTrue(adapters.runVolume("volume-up") { results.append($0 ?? "step") })
        XCTAssertTrue(adapters.runVolume("toggle-mute") { results.append($0 ?? "mute") })
        XCTAssertEqual(requests, ["step_volume"])

        completionID = 2
        NotificationCenter.default.post(name: changed, object: nil)
        XCTAssertTrue(results.isEmpty)
        XCTAssertEqual(requests, ["step_volume"])

        completionID = 1
        NotificationCenter.default.post(name: changed, object: nil)
        XCTAssertEqual(results, ["step"])
        XCTAssertEqual(requests, ["step_volume", "toggle_mute"])
        NotificationCenter.default.post(name: changed, object: nil)
        XCTAssertEqual(results, ["step"])

        completionID = 2
        NotificationCenter.default.post(name: changed, object: nil)
        XCTAssertEqual(results, ["step", "mute"])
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
    @MainActor
    func testSnippetWatcherDescriptorClosesOnExec() throws {
        let descriptor = TextHost.openSnippetFolder(FileManager.default.temporaryDirectory.path)
        guard descriptor >= 0 else { throw POSIXError(.EIO) }
        defer { close(descriptor) }
        XCTAssertEqual(fcntl(descriptor, F_GETFD), FD_CLOEXEC)
    }

    @MainActor
    func testStaleKeywordActionFinishesPrompt() async throws {
        for eventToSuspend in ["placeholder_history", "snippet_expand"] {
            let (pending, started) = AsyncStream<CheckedContinuation<[String: Any], Never>>.makeStream()
            let (finished, promptFinished) = AsyncStream<Void>.makeStream()
            let host = TextHost(pasteEnvironment: .init(changeCount: { 0 }, text: { nil })) { event, _ in
                if event == eventToSuspend {
                    return await withCheckedContinuation { started.yield($0) }
                }
                if event == "snippet_prompt_finished" { promptFinished.yield(()) }
                return [:]
            }
            let action = host.startTextAction(id: "test", quicklink: false, copy: false, target: nil, trigger: ";test")
            var requests = pending.makeAsyncIterator()
            let suspended = await requests.next()
            let reply = try XCTUnwrap(suspended)
            XCTAssertTrue(host.keywordPrompt)
            host.closed()
            reply.resume(returning: [:])
            await action.value
            XCTAssertFalse(host.keywordPrompt, "The prompt stayed open after \(eventToSuspend)")
            if !host.keywordPrompt {
                var completions = finished.makeAsyncIterator()
                _ = await completions.next()
            }
        }
    }

    @MainActor
    func testStaleSnippetReplacementKeepsNewKeywordPromptOpen() async throws {
        let element = AXUIElementCreateApplication(42)
        var emptyRange = CFRange(location: 0, length: 0)
        let selection = try XCTUnwrap(AXValueCreate(.cfRange, &emptyRange))
        let target = PasteTarget(pid: 42, environment: .init(
            frontmost: { 42 }, secureInput: { false }, focused: { _ in element },
            attribute: { _, name in
                switch name {
                case kAXRoleAttribute: kAXTextFieldRole as CFString
                case kAXValueAttribute: "" as CFString
                case kAXSelectedTextRangeAttribute: selection
                default: nil
                }
            }))
        let (pending, started) = AsyncStream<CheckedContinuation<[String: Any], Never>>.makeStream()
        let (finished, promptFinished) = AsyncStream<Void>.makeStream()
        var finishRequests = 0
        let host = TextHost(pasteEnvironment: .init(changeCount: { 0 }, text: { nil })) { event, values in
            switch event {
            case "snippet_expand" where values["id"] as? String == "manual":
                return ["text": "replacement"]
            case "snippet_plan", "snippet_expand":
                return await withCheckedContinuation { started.yield($0) }
            case "snippet_prompt_finished":
                finishRequests += 1
                promptFinished.yield(())
                return [:]
            default:
                return [:]
            }
        }

        var requests = pending.makeAsyncIterator()
        let stale = host.startTextAction(id: "manual", quicklink: false, copy: false, target: target)
        let plan = await requests.next()
        let planReply = try XCTUnwrap(plan)
        let keyword = host.startTextAction(id: "keyword", quicklink: false, copy: false, target: nil, trigger: ";test")
        let expansion = await requests.next()
        let expansionReply = try XCTUnwrap(expansion)

        planReply.resume(returning: [:])
        await stale.value
        XCTAssertTrue(host.keywordPrompt, "The old replacement closed the newer keyword prompt")
        XCTAssertEqual(finishRequests, 0)

        expansionReply.resume(returning: [:])
        await keyword.value
        var completions = finished.makeAsyncIterator()
        _ = await completions.next()
        XCTAssertFalse(host.keywordPrompt)
        XCTAssertEqual(finishRequests, 1)
    }

    @MainActor
    func testDelayedPasteKeepsTheCapturedProcessAndClipboardVersion() async {
        var frontmost: pid_t? = 42
        var changeCount = 7
        var secureInput = false
        var waits: [Duration] = []
        var posts = 0
        var writes = 0
        var slept: () -> Void = {}
        let host = TextHost(pasteEnvironment: .init(
            frontmost: { frontmost }, changeCount: { changeCount }, secureInput: { secureInput },
            sleep: { waits.append($0); slept() },
            write: { _, version in
                guard changeCount == version else { return nil }
                writes += 1
                changeCount += 1
                return changeCount
            }))
        let target = PasteDestination(pid: 42, isTerminated: { false }, post: { posts += 1 })
        let reply = ["delay_ms": 80]
        frontmost = 43
        XCTAssertNil(host.deliver(["text": "test"], reply: reply, version: changeCount, to: target))
        XCTAssertEqual(writes, 0)
        frontmost = 42
        secureInput = true
        XCTAssertNil(host.deliver(["text": "test"], reply: reply, version: changeCount, to: target))
        XCTAssertEqual(writes, 0)
        secureInput = false

        for interrupt in [
            { frontmost = 43 },
            { changeCount += 1 },
            { secureInput = true },
            { host.remember(nil, window: nil) },
        ] {
            frontmost = 42
            secureInput = false
            slept = interrupt
            let delivery = host.deliver(["text": "test"], reply: reply, version: changeCount, to: target)
            await delivery?.value
            XCTAssertEqual(posts, 0)
        }
        slept = {}
        let delivery = host.deliver(["text": "test"], reply: reply, version: changeCount, to: target)
        await delivery?.value
        XCTAssertEqual(posts, 1)
        XCTAssertEqual(writes, 5)
        XCTAssertEqual(waits, Array(repeating: .milliseconds(80), count: 5))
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
    func testSelectionCanReadWebContentButRespectsSecureInput() {
        let element = AXUIElementCreateApplication(42)
        var secureInput = false
        var subrole: String?
        var role = "AXWebArea"
        var textReads = 0
        let target = PasteTarget(pid: 42, environment: .init(
            frontmost: { 42 }, secureInput: { secureInput }, focused: { _ in element },
            attribute: { _, name in
                switch name {
                case kAXRoleAttribute: role as CFString
                case kAXSubroleAttribute: subrole.map { $0 as CFString }
                case kAXSelectedTextAttribute:
                    { textReads += 1; return "web selection" as CFString }()
                default: nil
                }
            }))
        XCTAssertEqual(target.selectedText, "web selection")
        XCTAssertFalse(target.hasSameEditableField)
        role = kAXTextFieldRole
        XCTAssertTrue(target.hasSameEditableField)
        secureInput = true
        XCTAssertNil(target.selectedText)
        XCTAssertFalse(target.hasSameEditableField)
        secureInput = false
        subrole = kAXSecureTextFieldSubrole
        XCTAssertNil(target.selectedText)
        XCTAssertFalse(target.hasSameEditableField)
        XCTAssertEqual(textReads, 1)
    }

    @MainActor
    func testSecretPromptPausesCaptureAndDropsInFlightRecognition() async throws {
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        var events: [String] = []
        var finish: CheckedContinuation<Data?, Never>?
        let started = expectation(description: "recognition started")
        let history = ClipboardHistory(board: board, recognize: { _ in
            await withCheckedContinuation { continuation in
                finish = continuation
                started.fulfill()
            }
        }, request: { input in
            let event = input["event"] as? String ?? ""
            events.append(event)
            if event == "ocr_next" { return ["ticket": UInt64(1), "path": "fixture"] }
            return [:]
        })
        let recognition = await history.startRecognition()
        await fulfillment(of: [started], timeout: 2)
        await history.beginSecret()
        XCTAssertTrue(recognition?.isCancelled == true)
        XCTAssertTrue(board.setString("fixture", forType: .string))
        XCTAssertNil(history.capture(board.changeCount))
        await history.finishSecret(nil)
        finish?.resume(returning: Data(#"{"text":"stale"}"#.utf8))
        await recognition?.value
        XCTAssertEqual(events, ["ocr_next", "secret_begin", "secret_end"])
        await history.capture(board.changeCount)?.value
        XCTAssertEqual(events.last, "capture")
    }

    @MainActor
    func testCaptureReadsImageOnlyForTheAdvertisedVersion() async throws {
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        board.clearContents()
        let bytes = Data([1, 2, 3])
        XCTAssertTrue(board.setData(bytes, forType: .png))
        let version = board.changeCount
        let snapshot = try XCTUnwrap(HostPasteboard.snapshot(version: version, board: board))
        let name = try XCTUnwrap(snapshot.imageBoard)
        let first = await Task.detached { HostPasteboard.imageData(version: version, boardName: name) }.value
        XCTAssertEqual(first, bytes)
        board.clearContents()
        XCTAssertTrue(board.setData(Data([4]), forType: .png))
        let stale = await Task.detached { HostPasteboard.imageData(version: version, boardName: name) }.value
        XCTAssertNil(stale)
    }

    func testPlainPasteShortcutIsOnlyUsedForClipboardHistory() {
        let flags: NSEvent.ModifierFlags = [.control, .command]
        XCTAssertEqual(TextHost.returnAction(for: .clipboard, flags: flags), "plain")
        XCTAssertEqual(TextHost.returnAction(for: .files, flags: flags), "plain")
        XCTAssertEqual(TextHost.returnAction(for: .emoji, flags: flags), "copy")
    }
}

extension IslandPanelTests {
    @MainActor
    func testShortcutOpenedLauncherTakesTyping() throws {
        let island = LiveIsland(["animationsEnabled": true])
        defer { island.stop() }
        let panel = island.place()
        let resting = island.resting
        XCTAssertTrue(panel.isVisible)

        island.controller.toggle()
        settle { panel.frame.height == PanelLayout.searchHeight }
        let editor = try XCTUnwrap(island.editor, "The search field left the window")
        XCTAssertTrue(editor.window === panel)
        XCTAssertTrue(panel.isKeyWindow)
        XCTAssertTrue(panel.firstResponder === editor)

        type("sett", in: panel)
        XCTAssertEqual(editor.string, "sett")
        XCTAssertEqual(island.launcher.screen.query, "sett")
        let full = min(PanelLayout.height, resting.maxY - (panel.screen?.visibleFrame.minY ?? 0))
        settle { panel.frame.height == full }
        XCTAssertGreaterThan(full, PanelLayout.searchHeight)
        key(.down, in: panel)
        let below = island.launcher.screen.selection
        key(.up, in: panel)
        XCTAssertNotEqual(island.launcher.screen.selection, below)
        island.select("command:settings", in: panel)
        key(.return, in: panel)
        XCTAssertEqual(island.actions, ["settings"])

        if !panel.isKeyWindow { island.controller.toggle() }
        settle { panel.firstResponder === editor }
        for _ in 0..<4 { key(.delete, in: panel) }
        type("2+2", in: panel)
        XCTAssertEqual(editor.string, "2+2")
        XCTAssertEqual(island.launcher.screen.query, "2+2")
        XCTAssertFalse(island.launcher.screen.rows.isEmpty)

        for _ in 0..<3 where panel.isKeyWindow { key(.escape, in: panel) }
        settle { panel.frame == resting }
        XCTAssertFalse(panel.isKeyWindow)
    }

    @MainActor
    func testSearchEditorStaysInAMountedHostAndHoldsNone() {
        _ = NSApplication.shared
        let window = NSWindow(contentRect: .zero, styleMask: [.borderless], backing: .buffered, defer: true)
        let root = NSView()
        window.contentView = root
        let editor = SearchEditor()
        let live = NSView()
        root.addSubview(live)
        editor.mount(in: live)
        XCTAssertTrue(editor.window === window)

        weak var transient: NSView?
        autoreleasepool {
            let host = NSView()
            transient = host
            editor.mount(in: host)
            XCTAssertTrue(editor.superview === live, "A host outside the window took the editor")
        }
        XCTAssertNil(transient, "The editor keeps a freed host alive")

        let detached = NSView()
        let rebuilt = NSView()
        root.addSubview(rebuilt)
        editor.mount(in: rebuilt)
        editor.mount(in: detached)
        XCTAssertTrue(editor.superview === rebuilt)
        editor.unmount(from: rebuilt)
        XCTAssertTrue(editor.superview === live, "The editor left the window for a detached host")
    }
}
