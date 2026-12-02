// Ported from the reference app, Screenshots/UI/CaptureEditor{View,Toolbar,Canvas}.swift,
// via Islandcast's crates/ui/src/capture/editor.rs at the public cutover baseline c151138.
// AGPL-3.0-or-later.

import AppKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor
final class CaptureEditor: ObservableObject, Identifiable {
    private let core = CaptureEditorCore()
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

    init(source: URL, dimensions: CaptureDimensions) throws {
        state = try core.call("open", [
            "source": source.path, "width": dimensions.width, "height": dimensions.height,
            "scale": dimensions.scale, "seed": UInt64.random(in: UInt64.min...UInt64.max)
        ]).state
        dragDirectory = try CaptureFiles.temporaryDirectory()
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
        panel.center()
        window = panel
        panel.makeKeyAndOrderFront(nil)
    }

    func change(_ op: String, _ fields: [String: Any] = [:], viewport: CGSize? = nil) {
        do {
            state = try core.call(op, fields).state
            if let viewport { refresh(viewport) }
        } catch {
            self.error = error.localizedDescription
        }
    }

    func refresh(_ viewport: CGSize) {
        guard viewport.width > 0, viewport.height > 0 else { return }
        do {
            preview = try core.call("preview", [
                "width": Int(viewport.width * state.scale), "height": Int(viewport.height * state.scale)
            ]).image
        } catch {
            self.error = error.localizedDescription
        }
    }

    func style(_ viewport: CGSize) {
        change("style", ["color": color, "stroke": stroke, "blur": blur, "text_size": textSize], viewport: viewport)
    }

    func copy() {
        export(to: dragDirectory.appendingPathComponent("Screenshot.png"), copy: true)
    }

    func save() {
        guard let window, !busy else { return }
        let dialog = NSSavePanel()
        dialog.allowedContentTypes = [.png]
        dialog.nameFieldStringValue = CaptureFiles.screenshotName()
        dialog.beginSheetModal(for: window) { [weak self] result in
            if result == .OK, let url = dialog.url { self?.export(to: url, copy: false) }
        }
    }

    private func export(to destination: URL, copy: Bool) {
        guard exportTask == nil else { return }
        do {
            guard let frame = try core.call("render").image else { throw CaptureFailure.image }
            busy = true
            exportTask = Task { [weak self] in
                guard let self else { return }
                defer { self.exportTask = nil; self.busy = false }
                do {
                    let result = try await CaptureFiles.write(frame, to: destination)
                    if copy { try CaptureFiles.copyPNG(result) }
                    self.close()
                } catch is CancellationError {
                } catch {
                    self.error = error.localizedDescription
                }
            }
        } catch {
            self.error = error.localizedDescription
        }
    }

    func drag() -> NSItemProvider {
        let provider = NSItemProvider()
        guard let frame = (try? core.call("render"))?.image else { return provider }
        let folder = dragDirectory
        let name = CaptureFiles.screenshotName()
        provider.registerFileRepresentation(forTypeIdentifier: UTType.png.identifier,
                                            fileOptions: [], visibility: .all) { completion in
            let progress = Progress(totalUnitCount: 1)
            let task = Task {
                do {
                    let result = try await CaptureFiles.write(frame, to: folder.appendingPathComponent(name))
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
        guard let window else { return }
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

    private func close() {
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

private final class CaptureEditorPanel: NSPanel {
    var onClose: (() -> Void)?
    override func performClose(_ sender: Any?) { onClose?() }
}
