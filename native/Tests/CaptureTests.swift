import AppKit
import CIslandcast
import CoreGraphics
import Foundation
import XCTest

final class CaptureTests: XCTestCase {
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
                                         pushes: PushBoard(core: core), clipboard: ClipboardMonitor(core: core), pages: pages)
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
