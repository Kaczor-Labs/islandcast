import AppKit
import CIslandcast
import CoreGraphics
import Foundation
import XCTest

final class CaptureTests: XCTestCase {
    @MainActor
    private func capture(_ work: (CaptureHost, URL, Probe) async throws -> Void) async throws {
        let folder = try CaptureFiles.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let host = CaptureHost(directory: folder)
        let probe = Probe()
        host.onNotice = { probe.notices.append($0) }
        host.endProgress = { probe.ended += 1 }
        host.copyText = { probe.copied.append($0); return probe.clipboardWorks }
        host.warm = { probe.warms += 1 }
        try await work(host, folder, probe)
    }

    @MainActor
    private final class Probe {
        var notices: [IslandNotice] = []
        var copied: [String] = []
        var ended = 0
        var warms = 0
        var clipboardWorks = true
    }

    @MainActor
    func testTextCapturePublishesOnlyASuccessfulReadingWhileScreenshotsStayOn() async throws {
        try await capture { host, folder, probe in
            let image = try XCTUnwrap(CaptureFrame.makeImage(Data([0, 0, 0, 255]), width: 1, height: 1))
            let frame = CaptureFrame(image: image, scale: 1)
            host.recognize = { _ in .init(text: "First line\n\nSecond", first: "First line") }
            await host.readText(frame)
            XCTAssertEqual(probe.copied, ["First line\n\nSecond"])
            XCTAssertEqual(probe.notices.map(\.text), ["Recognizing text…", "First line"])
            XCTAssertEqual(probe.notices.map(\.progress), [true, false])
            XCTAssertNil(probe.notices.last?.action, "A notice without an action stays click-through")

            // Failed and empty readings leave the clipboard alone.
            host.recognize = { _ in .init(text: "", first: nil) }
            await host.readText(frame)
            host.recognize = { _ in throw CaptureText.Failure.recognize }
            await host.readText(frame)
            XCTAssertEqual(probe.copied.count, 1)
            XCTAssertEqual(probe.notices.filter(\.failure).map(\.text),
                           ["No text found in the selected area.", "Could not read text from the selection."])

            // Screenshots goes off while Vision reads: the result cannot publish.
            host.recognize = { _ in
                _ = try await CaptureState.load(from: folder, ["op": "preferences", "screenshots": false])
                return .init(text: "Late", first: "Late")
            }
            await host.readText(frame)
            XCTAssertEqual(probe.copied.count, 1)
            XCTAssertEqual(probe.ended, 1)
            XCTAssertNotEqual(probe.notices.last?.text, "Late")

            // A shortcut still reaches the command; the switch stops it with a way to Settings.
            host.run(id: "command:nc-capture-text")
            await host.task?.value
            XCTAssertEqual(probe.notices.last?.text, "Capture Text is off")
            XCTAssertNotNil(probe.notices.last?.action)
        }
    }

    @MainActor
    func testPickColorCopiesWithoutAlphaKeepsHistoryAndDropsAPendingResultWhenSwitchedOff() async throws {
        try await capture { host, _, probe in
            var samples = 0
            host.sample = {
                samples += 1
                return NSColor(srgbRed: 1, green: 0, blue: 0, alpha: 0.25)
            }
            await host.pick()?.value
            XCTAssertEqual(samples, 0, "The loupe opened with Color Picker off")
            XCTAssertEqual(probe.notices.map(\.text), ["Pick Color is off"])

            _ = await host.settings.apply(["op": "preferences", "colorPicker": true]).value
            await host.pick()?.value
            XCTAssertEqual(probe.copied, ["#FF0000"])
            XCTAssertEqual(probe.notices.last?.swatch, host.settings.state?.recent.first?.swatch)
            XCTAssertNotNil(probe.notices.last?.swatch)
            XCTAssertEqual(host.settings.state?.recent.map(\.hex), ["#FF0000"])

            // A failed copy keeps the pick out of history.
            probe.clipboardWorks = false
            host.sample = { NSColor(srgbRed: 0, green: 0, blue: 1, alpha: 1) }
            await host.pick()?.value
            XCTAssertEqual(host.settings.state?.recent.map(\.hex), ["#FF0000"])
            probe.clipboardWorks = true
            await host.pick()?.value

            // An existing row copies in the current format and keeps its place.
            _ = await host.settings.apply(["op": "preferences", "colorFormat": "rgb"]).value
            let red = try XCTUnwrap(host.settings.state?.recent.last)
            await host.copyRecent(red).value
            XCTAssertEqual(probe.copied.last, "rgb(255, 0, 0)")
            XCTAssertEqual(host.settings.state?.recent.map(\.hex), ["#0000FF", "#FF0000"])

            // Color Picker goes off while the loupe is open.
            let copies = probe.copied.count
            host.sample = { [settings = host.settings] in
                _ = await settings.apply(["op": "preferences", "colorPicker": false]).value
                return NSColor(srgbRed: 0, green: 1, blue: 0, alpha: 1)
            }
            await host.pick()?.value
            XCTAssertEqual(probe.copied.count, copies)
            XCTAssertEqual(host.settings.state?.recent.map(\.hex), ["#0000FF", "#FF0000"])
        }
    }

    @MainActor
    func testShortcutsStayBoundForHiddenCommandsAndVisionWarmsWhenScreenshotsStart() async throws {
        try await capture { host, _, probe in
            let text = "command:nc-capture-text"
            _ = await host.settings.apply(["op": "shown", "id": text, "shown": false]).value
            XCTAssertEqual(probe.warms, 1, "Screenshots starts enabled")
            _ = await host.settings.apply(["op": "preferences", "screenshots": false]).value
            let saved = await host.settings.apply(
                ["op": "shortcut", "id": text, "keyCode": 17, "modifiers": 256 | 512]).value
            let state = try XCTUnwrap(saved)
            XCTAssertEqual(probe.warms, 1)
            XCTAssertEqual(CaptureShortcuts.bindings(state.commands),
                           [.init(id: 4, keyCode: 17, modifiers: 768, command: text)])

            // Without `start` no hot key reaches macOS; `pressed` is what its handler calls.
            var ran: [String] = []
            let shortcuts = CaptureShortcuts { ran.append($0) }
            XCTAssertEqual(shortcuts.register(state.commands), [])
            shortcuts.suspend(true)
            shortcuts.pressed(4)
            shortcuts.suspend(false)
            shortcuts.pressed(4)
            shortcuts.pressed(5)
            XCTAssertEqual(ran, [text])

            _ = await host.settings.apply(["op": "preferences", "screenshots": true]).value
            XCTAssertEqual(probe.warms, 2)
        }
    }

    @MainActor
    func testSelectionFinishesOnceAndCancellationClosesItsPanels() async {
        var finishes = 0
        let selector = CaptureSelector(mode: .area, displays: [], windows: []) { _ in finishes += 1 }
        selector.choose(nil)
        selector.choose(nil)
        XCTAssertEqual(finishes, 1)

        _ = NSApplication.shared
        let host = CaptureHost(directory: FileManager.default.temporaryDirectory)
        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless], backing: .buffered, defer: true)
        panel.isReleasedWhenClosed = false
        let returned = expectation(description: "Cancelled selection returns")
        var presented: CaptureSelector?
        var task: Task<Void, Never>!
        task = Task {
            let result = await host.select(.area, displays: [], windows: [], panels: [panel]) { selector in
                presented = selector
                task.cancel()
            }
            XCTAssertNil(result)
            XCTAssertEqual(presented?.panels.count, 0)
            returned.fulfill()
        }
        await fulfillment(of: [returned], timeout: 2)
        if presented?.panels.isEmpty == false { presented?.choose(nil) }
        await task.value
    }

    @MainActor
    func testCancellingRecordingStartStopsAndDiscardsWithoutCompletion() async throws {
        guard #available(macOS 15, *) else { return }
        let folder = try CaptureFiles.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("Pending.mov")
        try Data([1]).write(to: file)
        let host = CaptureHost(directory: folder)
        let (started, markStarted) = AsyncStream<Void>.makeStream()
        let (pending, _) = AsyncStream<Void>.makeStream()
        var stops = 0
        var completions = 0
        enum StopError: Error { case failed }
        let record = CaptureRecording(file: file, stopCapture: {
            stops += 1
            throw StopError.failed
        }) { _ in completions += 1 }
        let task = Task {
            try await host.startRecording(record) {
                markStarted.finish()
                for await _ in pending {}
            }
        }
        for await _ in started {}
        task.cancel()
        try await task.value
        XCTAssertEqual(stops, 1)
        XCTAssertEqual(completions, 0)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    @MainActor
    func testTerminationWaitsForRecordingCompletionOrDeadline() async throws {
        let host = CaptureHost(directory: FileManager.default.temporaryDirectory)
        XCTAssertEqual(host.terminationDecision(reply: { XCTFail("Unexpected reply") }), .terminateNow)
        guard #available(macOS 15, *) else { return }
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("Pending.mov")
        for deadlineWins in [false, true] {
            let host = CaptureHost(directory: file.deletingLastPathComponent())
            let stopped = expectation(description: "The active recording stops")
            var stops = 0
            let record = CaptureRecording(file: file, stopCapture: {
                stops += 1
                stopped.fulfill()
            }) { [weak host] _ in host?.recordingFinished() }
            try await host.startRecording(record) {}
            var replies = 0
            var expire: (@MainActor () -> Void)?
            let decision = host.terminationDecision(reply: { replies += 1 }, scheduleDeadline: { delay, fire in
                XCTAssertEqual(delay, 3)
                expire = fire
            })
            XCTAssertEqual(decision, .terminateLater)
            guard decision == .terminateLater else {
                stopped.fulfill()
                await fulfillment(of: [stopped], timeout: 2)
                continue
            }
            XCTAssertEqual(host.terminationDecision(reply: { XCTFail("Unexpected second reply") }), .terminateLater)
            XCTAssertEqual(replies, 0)
            await fulfillment(of: [stopped], timeout: 2)
            XCTAssertEqual(replies, 0)
            let deadline = try XCTUnwrap(expire)
            if deadlineWins {
                deadline()
                XCTAssertEqual(replies, 1)
            }
            record.finish(.success(file))
            XCTAssertEqual(replies, 1)
            deadline()
            XCTAssertEqual(replies, 1)
            XCTAssertEqual(stops, 1)
        }
    }

    @MainActor
    func testDiscardRemovesFileWrittenByLateRecordingCompletion() async throws {
        guard #available(macOS 15, *) else { return }
        let folder = try CaptureFiles.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let file = folder.appendingPathComponent("Pending.mov")
        try Data([1]).write(to: file)
        let record = CaptureRecording(file: file, stopCapture: {}) { _ in XCTFail("Unexpected completion") }
        await record.discard()
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        try Data([2]).write(to: file)
        record.finish(.success(file))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
    }

    @MainActor
    func testShutdownStopsRecordingAndClosesEditor() async throws {
        let folder = try CaptureFiles.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let dragDirectory = try CaptureFiles.temporaryDirectory(in: folder)
        let editor = try await makeEditor(in: folder, dragDirectory: dragDirectory)
        defer { editor.close() }
        var stops = 0
        let host = CaptureHost(directory: folder, editor: editor, stop: { stops += 1 })
        host.shutdown()
        XCTAssertEqual(stops, 1)
        XCTAssertFalse(FileManager.default.fileExists(atPath: dragDirectory.path))
    }

    @MainActor
    func testPendingDragCanWriteAfterEditorCloses() async throws {
        let folder = try CaptureFiles.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let editor = try await makeEditor(in: folder)
        defer { editor.close() }
        let provider = editor.drag { _, destination in
            editor.close()
            try Data([42]).write(to: destination)
            return destination
        }
        let loaded = expectation(description: "Drag file loads after close")
        provider.loadFileRepresentation(forTypeIdentifier: "public.png") { url, error in
            defer { loaded.fulfill() }
            XCTAssertNil(error)
            guard let url else { return XCTFail("Missing drag file") }
            XCTAssertEqual(try? Data(contentsOf: url), Data([42]))
        }
        await fulfillment(of: [loaded], timeout: 2)
    }

    @MainActor
    private func makeEditor(in folder: URL, dragDirectory: URL? = nil) async throws -> CaptureEditor {
        let data = Data(repeating: 255, count: 8 * 8 * 4)
        let image = try XCTUnwrap(CaptureFrame.makeImage(data, width: 8, height: 8))
        let frame = CaptureFrame(image: image, scale: 1)
        let source = try await CaptureFiles.raw(frame, in: folder)
        return try await CaptureEditor(source: source, dimensions: CaptureDimensions(frame), saveFolder: nil,
                                       dragDirectory: dragDirectory)
    }

    @MainActor
    func testScreenGrantDenialAndRevocationNeverAcquireFrames() async throws {
        for (requested, authorized) in [(false, false), (true, false), (true, true)] {
            let leases = PrivacyLeases(requestAccess: { service in
                XCTAssertEqual(service, .screenRecording)
                return requested
            }, authorized: { _ in authorized })
            var acquisitions = 0
            do {
                try await CaptureGrant.run(leases, job: 1) { acquisitions += 1 }
                XCTAssertTrue(requested && authorized)
            } catch CaptureFailure.denied {
                XCTAssertFalse(requested && authorized)
            }
            XCTAssertEqual(acquisitions, requested && authorized ? 1 : 0)
        }
    }

    func testRetinaDragFromNegativeOriginStopsAtBoundaryAndShowsNoCropForTap() throws {
        let display = CGRect(x: -100, y: -50, width: 100, height: 75)
        let crop = try CaptureDisplay.crop(frame: display, width: 200, height: 150,
                                           from: CGPoint(x: -10.25, y: -15.75), to: CGPoint(x: 50, y: 1.25))
        XCTAssertEqual(crop, CGRect(x: 179, y: 68, width: 21, height: 35))
        let point = CGPoint(x: -5, y: 0)
        XCTAssertNil(try CaptureDisplay.crop(frame: display, width: 200, height: 150, from: point, to: point))
    }

    func testPrivateCaptureSurfacesStayExcludedAndHostSharingIsOptional() {
        let sharing = CaptureExclusions(privateWindows: [7, 9], host: 5, shareHost: true)
        XCTAssertTrue(sharing.contains(id: 7, owner: 5))
        XCTAssertTrue(sharing.contains(id: 9, owner: 6))
        XCTAssertTrue(sharing.contains(id: 11, owner: 5, shared: false))
        XCTAssertFalse(sharing.contains(id: 11, owner: 5))
        let hidden = CaptureExclusions(privateWindows: [7, 9], host: 5, shareHost: false)
        XCTAssertTrue(hidden.contains(id: 11, owner: 5))
        XCTAssertFalse(hidden.contains(id: 12, owner: 6))
    }

    func testEditorRendersDraftTextAtRetinaScaleAndUndoesSixtyChanges() async throws {
        let folder = try CaptureFiles.temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("Original.rgba")
        try Data(repeating: 255, count: 128 * 64 * 4).write(to: source)
        let editor = CaptureEditorCore()
        let opened = try await editor.call("open", ["source": source.path, "width": 128, "height": 64,
                                              "scale": 2, "seed": 0])
        XCTAssertEqual(opened.state.scale, 2)
        for _ in 0..<61 {
            _ = try await editor.call("deselect")
            _ = try await editor.call("down", ["x": 10, "y": 12])
            _ = try await editor.call("up", ["x": 50, "y": 40, "distance": 40])
        }
        for _ in 0..<60 {
            let state = try await editor.call("deselect").state
            XCTAssertTrue(state.undo)
            _ = try await editor.call("undo")
        }
        let state = try await editor.call("deselect").state
        XCTAssertFalse(state.undo)
        _ = try await editor.call("tool", ["number": 5])
        _ = try await editor.call("down", ["x": 60, "y": 6])
        _ = try await editor.call("up", ["x": 60, "y": 6, "distance": 0])
        _ = try await editor.call("text", ["value": "A"])
        let small = try await editor.call("preview", ["width": 128, "height": 64])
        let preview = try XCTUnwrap(small.image)
        let export = try await editor.call("render")
        let frame = try XCTUnwrap(export.image)
        XCTAssertEqual(frame.width, 128)
        XCTAssertEqual(frame.height, 64)
        XCTAssertEqual(frame.scale, 2)
        XCTAssertEqual(export.state.text?.value, "A")
        XCTAssertNotEqual(try preview.rgba(), try frame.rgba())
    }

    @MainActor
    func testEditorJobsKeepBoundariesAndRenderOnlyTheLatestPendingPreview() async {
        let jobs = CaptureEditorJobs()
        let (blocked, started) = AsyncStream<Void>.makeStream()
        let (unblock, resume) = AsyncStream<Void>.makeStream()
        let (finished, complete) = AsyncStream<Void>.makeStream()
        var calls: [String] = []
        jobs.submit {
            started.finish()
            for await _ in unblock {}
            calls.append("down")
            jobs.beforePending {
                jobs.submit { calls.append("text") }
                jobs.submit { calls.append("commit") }
            }
        }
        for await _ in blocked {}
        jobs.submit(replacing: "move") { calls.append("old move") }
        jobs.submit(replacing: "move") { calls.append("new move") }
        jobs.preview { calls.append("old preview") }
        jobs.submit { calls.append("up") }
        jobs.preview { calls.append("new preview"); complete.finish() }
        resume.finish()
        for await _ in finished {}
        XCTAssertEqual(calls, ["down", "text", "commit", "new move", "up", "new preview"])
    }

    func testCommittedMediaReplySurvivesLocalCancellation() throws {
        XCTAssertNoThrow(try WorkerJob.checkTerminalReply(kind: UInt8(IC_WORKER_MEDIA),
                                                          message: UInt8(IC_WORKER_DONE), wasCancelled: true))
        XCTAssertThrowsError(try WorkerJob.checkTerminalReply(kind: UInt8(IC_WORKER_WEB),
                                                               message: UInt8(IC_WORKER_DONE), wasCancelled: true))
    }
}


extension CaptureTests {
    @MainActor
    func testRestingPillRemainsClickThrough() {
        _ = NSApplication.shared
        let core = NativeCore()
        let settings = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let preferences = Preferences(file: settings.appendingPathComponent("settings.json"))
        let launcher = Launcher(core: core, preferences: preferences)
        let pages = IslandPages(core: core, preferences: preferences, launcher: launcher)
        let controller = PanelController(core: core, preferences: preferences, launcher: launcher,
                                         pushes: PushBoard(core: core), clipboard: ClipboardMonitor(), pages: pages)
        let panel = controller.makePanel()
        XCTAssertTrue(panel.ignoresMouseEvents)
        XCTAssertFalse(panel.isVisible)
    }

    @MainActor
    func testEditorMapsNativeKeyCodesAndModifiers() throws {
        _ = NSApplication.shared
        for (code, key) in [(53, "escape"), (36, "enter"), (76, "enter"), (51, "delete"), (117, "delete")] {
            let event = try keyEvent(code: UInt16(code), character: "")
            XCTAssertEqual(CaptureEditor.keyFields(for: event)?["key"] as? String, key)
        }
        for (flag, bit) in [(NSEvent.ModifierFlags.command, 1), (.shift, 2), (.option, 4), (.control, 8)] {
            let event = try keyEvent(code: 1, character: "s", modifiers: flag, repeatKey: true)
            let fields = try XCTUnwrap(CaptureEditor.keyFields(for: event))
            XCTAssertEqual(fields["key"] as? String, "s")
            XCTAssertEqual(fields["modifiers"] as? Int, bit)
            XCTAssertEqual(fields["repeat"] as? Bool, true)
        }
    }

    @MainActor
    func testEditorRoutesCommandKeysToItsTextFirstResponder() throws {
        _ = NSApplication.shared
        let panel = CaptureEditorPanel(contentRect: .zero, styleMask: [.titled], backing: .buffered, defer: true)
        let field = CommandTextView(frame: .zero, textContainer: nil)
        panel.contentView = field
        XCTAssertTrue(panel.makeFirstResponder(field))
        XCTAssertTrue(panel.firstResponder === field)
        XCTAssertFalse(panel.isVisible)

        for key in ["c", "v", "x", "z"] {
            XCTAssertTrue(panel.performTextCommand(try keyEvent(code: 0, character: key, modifiers: .command)))
        }
        XCTAssertEqual(field.commands, ["copy", "paste", "cut", "undo"])
        XCTAssertTrue(panel.performTextCommand(try keyEvent(code: 6, character: "Z", modifiers: [.shift, .command])))
        XCTAssertEqual(field.commands, ["copy", "paste", "cut", "undo", "redo"])
        XCTAssertFalse(panel.performTextCommand(try keyEvent(code: 0, character: "c", modifiers: [.command, .option])))
    }

    @MainActor
    private func keyEvent(code: UInt16, character: String, modifiers: NSEvent.ModifierFlags = [],
                          repeatKey: Bool = false) throws -> NSEvent {
        try XCTUnwrap(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: modifiers,
            timestamp: 0, windowNumber: 0, context: nil, characters: character,
            charactersIgnoringModifiers: character, isARepeat: repeatKey, keyCode: code))
    }
}

private final class CommandTextView: NSTextView {
    private let testUndo = UndoManager()
    var commands: [String] = []

    override var undoManager: UndoManager? { testUndo }

    override init(frame: NSRect, textContainer: NSTextContainer?) {
        super.init(frame: frame, textContainer: textContainer)
        testUndo.groupsByEvent = false
        testUndo.beginUndoGrouping()
        testUndo.registerUndo(withTarget: self) { view in
            MainActor.assumeIsolated {
                view.commands.append("undo")
                view.testUndo.registerUndo(withTarget: view) { view in
                    MainActor.assumeIsolated { view.commands.append("redo") }
                }
            }
        }
        testUndo.endUndoGrouping()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func copy(_ sender: Any?) { commands.append("copy") }
    override func paste(_ sender: Any?) { commands.append("paste") }
    override func cut(_ sender: Any?) { commands.append("cut") }
}
