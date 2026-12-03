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
    func testInactiveClipboardSessionHasNoScheduledTimer() throws {
        let core = NativeCore()
        XCTAssertTrue(core.open(dataRoot: []))
        defer { core.close() }
        let clipboard = ClipboardMonitor(core: core, changeCount: { 17 })
        defer { clipboard.stop() }
        clipboard.setEnabled(true)
        XCTAssertNil(clipboard.timer)
        clipboard.sessionWake()
        let timer = try XCTUnwrap(clipboard.timer)
        XCTAssertTrue(timer.isValid)
        XCTAssertEqual(timer.timeInterval, 0.5)
        XCTAssertEqual(timer.tolerance, 0.1)
        clipboard.sessionResigned()
        XCTAssertFalse(timer.isValid)
        XCTAssertNil(clipboard.timer)
        clipboard.launcherOpened()
        XCTAssertNil(clipboard.timer)
        clipboard.sessionWake()
        XCTAssertTrue(clipboard.timer?.isValid == true)
        XCTAssertFalse(clipboard.timer === timer)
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
