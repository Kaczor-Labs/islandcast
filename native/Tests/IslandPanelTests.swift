import AppKit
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
