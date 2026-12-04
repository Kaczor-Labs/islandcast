// Ported from the reference app, Screenshots/UI/CaptureEditor{View,Toolbar,Canvas}.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// Via Islandcast's former crates/ui/src/capture/editor.rs.
// AGPL-3.0-or-later.

import AppKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor
final class CaptureEditor: ObservableObject, Identifiable {
    private let core = CaptureEditorCore()
    private let jobs = CaptureEditorJobs()
    private let saveFolder: URL?
    private var viewport: CGSize?
    private var lastPointer: TimeInterval?
    private let dragDirectory: URL
    private var exportTask: Task<Void, Never>?
    private var window: NSPanel?

    @Published private(set) var state: CaptureEditorState
    @Published private(set) var preview: CaptureFrame?
    @Published private(set) var busy = false
    @Published var error: String?
    @Published var color = 0
    @Published var stroke = 1
    @Published var blur = 0
    @Published var textSize = 19

    var onClose: (() -> Void)?

    init(source: URL, dimensions: CaptureDimensions, saveFolder: URL?, dragDirectory: URL? = nil) async throws {
        self.saveFolder = saveFolder
        state = try await core.call("open", [
            "source": source.path, "width": dimensions.width, "height": dimensions.height,
            "scale": dimensions.scale, "seed": UInt64.random(in: UInt64.min...UInt64.max)
        ]).state
        self.dragDirectory = try dragDirectory ?? CaptureFiles.temporaryDirectory()
    }

    func show() {
        let panel = CaptureEditorPanel(
            contentRect: CGRect(origin: .zero, size: editorSize()),
            styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered, defer: false
        )
        panel.title = "Screenshot Editor"
        panel.titleVisibility = .hidden
        panel.titlebarAppearsTransparent = true
        panel.isMovableByWindowBackground = true
        panel.appearance = NSAppearance(named: .darkAqua)
        panel.sharingType = .none
        panel.isReleasedWhenClosed = false
        panel.contentView = NSHostingView(rootView: CaptureEditorView(editor: self))
        panel.onClose = { [weak self] in self?.requestClose() }
        panel.onKey = { [weak self, weak panel] event in
            self?.key(event) { [weak panel] in panel?.forward(event) } ?? false
        }
        panel.center()
        window = panel
        panel.makeKeyAndOrderFront(nil)
    }

    func change(_ op: String, _ fields: [String: any Sendable] = [:], viewport: CGSize? = nil) {
        if op == "down" || op == "move" || op == "up" { lastPointer = ProcessInfo.processInfo.systemUptime }
        if let viewport { self.viewport = viewport }
        jobs.submit(replacing: op == "move" ? op : nil) { [weak self] in
            guard let self, self.window != nil else { return }
            do {
                self.state = try await self.core.call(op, fields).state
                if viewport != nil { self.schedulePreview() }
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    func refresh(_ viewport: CGSize) {
        self.viewport = viewport
        schedulePreview()
    }

    private func schedulePreview() {
        jobs.preview { [weak self] in
            do { try await self?.updatePreview() }
            catch { self?.error = error.localizedDescription }
        }
    }

    private func updatePreview() async throws {
        guard window != nil, let viewport, viewport.width > 0, viewport.height > 0 else { return }
        preview = try await core.call("preview", [
            "width": Int(viewport.width * state.scale), "height": Int(viewport.height * state.scale)
        ]).image
    }

    static func keyFields(for event: NSEvent) -> [String: any Sendable]? {
        guard event.type == .keyDown else { return nil }
        let key: String
        switch event.keyCode {
        case 53: key = "escape"
        case 36, 76: key = "enter"
        case 51, 117: key = "delete"
        default:
            guard let character = event.charactersIgnoringModifiers, character.unicodeScalars.count == 1 else { return nil }
            key = character
        }
        let flags = event.modifierFlags
        let modifiers = (flags.contains(.command) ? 1 : 0) | (flags.contains(.shift) ? 2 : 0)
            | (flags.contains(.option) ? 4 : 0) | (flags.contains(.control) ? 8 : 0)
        return ["key": key, "modifiers": modifiers, "repeat": event.isARepeat]
    }

    private func key(_ event: NSEvent, forward: @escaping @MainActor () -> Void) -> Bool {
        guard var fields = Self.keyFields(for: event) else { return false }
        let flags = event.modifierFlags
        let key = (fields["key"] as? String)?.lowercased()
        if flags.contains(.command), key == "c", let cgEvent = event.cgEvent {
            fields["source"] = cgEvent.getIntegerValueField(.eventSourceUnixProcessID)
        }
        if let lastPointer {
            fields["pointer_ms"] = UInt64(max(0, ProcessInfo.processInfo.systemUptime - lastPointer) * 1000)
        }
        jobs.submit { [weak self] in
            guard let self, self.window != nil else { return }
            do {
                self.state = try await self.core.call("key", fields).state
                self.jobs.beforePending {
                    switch self.state.keyAction {
                    case .pass, nil: forward()
                    case .handled: self.schedulePreview()
                    case .copy: self.copy()
                    case .save: self.save()
                    case .saveAs: self.saveAs()
                    case .close: self.confirmClose()
                    case .discard: self.close()
                    }
                }
            } catch {
                self.error = error.localizedDescription
            }
        }
        return true
    }

    func style(_ viewport: CGSize) {
        change("style", ["color": color, "stroke": stroke, "blur": blur, "text_size": textSize], viewport: viewport)
    }

    func copy() {
        export(to: dragDirectory.appendingPathComponent("Screenshot.png"), copy: true)
    }

    func save() {
        do {
            let folder = try saveFolder ?? FileManager.default.url(
                for: .downloadsDirectory, in: .userDomainMask, appropriateFor: nil, create: false
            )
            export(to: folder.appendingPathComponent(CaptureFiles.screenshotName()), copy: false)
        } catch {
            self.error = error.localizedDescription
        }
    }

    func saveAs() {
        guard let window, !busy else { return }
        let dialog = NSSavePanel()
        dialog.allowedContentTypes = [.png]
        dialog.directoryURL = saveFolder
        dialog.nameFieldStringValue = CaptureFiles.screenshotName()
        dialog.beginSheetModal(for: window) { [weak self] result in
            guard result == .OK, let url = dialog.url else { return }
            let publication: MediaWorker.Publication = FileManager.default.fileExists(atPath: url.path) ? .replace : .exclusive
            self?.export(to: url, copy: false, publication: publication)
        }
    }

    private func render() -> Task<CaptureFrame, Error> {
        let (frames, completion) = AsyncThrowingStream.makeStream(of: CaptureFrame.self)
        jobs.submit { [core] in
            do {
                guard let frame = try await core.call("render").image else { throw CaptureFailure.image }
                completion.yield(frame)
                completion.finish()
            } catch {
                completion.finish(throwing: error)
            }
        }
        return Task {
            var response = frames.makeAsyncIterator()
            guard let frame = try await response.next() else { throw CancellationError() }
            return frame
        }
    }

    private func export(to destination: URL, copy: Bool, publication: MediaWorker.Publication = .unique) {
        guard exportTask == nil, window != nil else { return }
        let frames = render()
        busy = true
        exportTask = Task { [weak self] in
            guard let self else { return }
            defer { self.exportTask = nil; self.busy = false }
            do {
                let frame = try await frames.value
                try Task.checkCancellation()
                let result = try await CaptureFiles.write(frame, to: destination, publication: publication)
                if copy { try await CaptureFiles.copyPNG(result) }
                self.close()
            } catch is CancellationError {
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    func drag(
        write: @escaping @MainActor @Sendable (CaptureFrame, URL) async throws -> URL = {
            try await CaptureFiles.write($0, to: $1)
        }
    ) -> NSItemProvider {
        let provider = NSItemProvider()
        let frames = render()
        let name = CaptureFiles.screenshotName()
        provider.registerFileRepresentation(forTypeIdentifier: UTType.png.identifier,
                                            fileOptions: [], visibility: .all) { completion in
            let progress = Progress(totalUnitCount: 1)
            let task = Task {
                do {
                    let frame = try await frames.value
                    try Task.checkCancellation()
                    let folder = try CaptureFiles.temporaryDirectory()
                    defer { try? FileManager.default.removeItem(at: folder) }
                    let result = try await write(frame, folder.appendingPathComponent(name))
                    completion(result, false, nil)
                    progress.completedUnitCount = 1
                } catch {
                    completion(nil, false, error)
                }
            }
            progress.cancellationHandler = { task.cancel() }
            return progress
        }
        return provider
    }

    func focus() { window?.makeKeyAndOrderFront(nil) }

    func requestClose(after: (() -> Void)? = nil) {
        jobs.submit { [weak self] in self?.confirmClose(after: after) }
    }

    private func confirmClose(after: (() -> Void)? = nil) {
        guard let window, window.attachedSheet == nil else { return }
        if state.dirty {
            let alert = NSAlert()
            alert.messageText = "Discard edits to this screenshot?"
            alert.addButton(withTitle: "Keep Editing")
            alert.addButton(withTitle: "Discard")
            alert.beginSheetModal(for: window) { [weak self] response in
                if response == .alertSecondButtonReturn {
                    self?.close()
                    after?()
                }
            }
        } else {
            close()
            after?()
        }
    }

    func close() {
        exportTask?.cancel()
        window?.close()
        window = nil
        try? FileManager.default.removeItem(at: dragDirectory)
        onClose?()
    }

    private func editorSize() -> CGSize {
        let visible = NSScreen.main?.visibleFrame.size ?? CaptureTokens.editorFallback
        let minimum = CaptureTokens.editorMinimum
        let available = CaptureTokens.editorScreenFraction
        return CGSize(width: min(visible.width * available, max(minimum.width, Double(state.width) / state.scale)),
                      height: min(visible.height * available, max(minimum.height, Double(state.height) / state.scale)))
    }
}

final class CaptureEditorPanel: NSPanel {
    var onClose: (() -> Void)?
    var onKey: ((NSEvent) -> Bool)?
    private var forwarding = false

    override func performClose(_ sender: Any?) { onClose?() }

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown, !forwarding, attachedSheet == nil, onKey?(event) == true { return }
        super.sendEvent(event)
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if event.type == .keyDown, event.modifierFlags.contains(.command), !forwarding,
           attachedSheet == nil, onKey?(event) == true { return true }
        return super.performKeyEquivalent(with: event)
    }

    func forward(_ event: NSEvent) {
        guard isKeyWindow, attachedSheet == nil else { return }
        forwarding = true
        defer { forwarding = false }
        if !performTextCommand(event), !super.performKeyEquivalent(with: event) {
            super.sendEvent(event)
        }
    }

    func performTextCommand(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown, let text = firstResponder as? NSTextView else { return false }
        let shortcuts: NSEvent.ModifierFlags = [.command, .shift, .option, .control]
        let flags = event.modifierFlags.intersection(shortcuts)
        let key = event.charactersIgnoringModifiers?.lowercased()
        if flags == [.command, .shift], key == "z", let undo = text.undoManager {
            undo.redo()
            return true
        }
        guard flags == .command else { return false }
        let action: Selector
        switch key {
        case "c": action = #selector(NSText.copy(_:))
        case "v": action = #selector(NSText.paste(_:))
        case "x": action = #selector(NSText.cut(_:))
        case "z":
            guard let undo = text.undoManager else { return false }
            undo.undo()
            return true
        default: return false
        }
        return NSApp.sendAction(action, to: text, from: nil)
    }
}
