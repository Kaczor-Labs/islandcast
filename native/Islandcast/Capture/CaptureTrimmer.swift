// Ported from the reference app, ScreenRecording/UI/RecordingTrimmerView.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// Via Islandcast's crates/ui/src/capture/recording.rs.
// AGPL-3.0-or-later.

import AVFoundation
import AVKit
import SwiftUI

@MainActor
final class CaptureTrimmer: ObservableObject {
    let player: AVPlayer
    let duration: Double
    private let source: URL
    private let preferences: CapturePreferences
    private var window: NSPanel?
    private var task: Task<Void, Never>?
    private var filmstrip: Task<Void, Never>?

    @Published var start: Double = 0
    @Published var end: Double
    @Published private(set) var frames: [CGImage] = []
    @Published private(set) var busy = false
    @Published var error: String?

    var onClose: (() -> Void)?
    var retainClipboard: ((URL) -> Void)?
    var minimum: Double { min(0.2, duration) }

    init(source: URL, duration: Double, preferences: CapturePreferences) {
        self.source = source
        self.duration = duration
        self.preferences = preferences
        end = duration
        player = AVPlayer(url: source)
    }

    func show() {
        let panel = CaptureTrimmerPanel(contentRect: CGRect(origin: .zero, size: CaptureTokens.trimmerSize),
            styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        panel.title = "Trim Recording"
        panel.isReleasedWhenClosed = false
        panel.sharingType = .none
        panel.appearance = NSAppearance(named: .darkAqua)
        panel.contentView = NSHostingView(rootView: CaptureTrimmerView(trimmer: self))
        panel.onClose = { [weak self] in self?.close() }
        panel.center()
        window = panel
        panel.makeKeyAndOrderFront(nil)
        filmstrip = Task { [weak self, source, duration] in
            let generator = AVAssetImageGenerator(asset: AVURLAsset(url: source))
            generator.appliesPreferredTrackTransform = true
            generator.maximumSize = CaptureTokens.filmstripFrame
            let count = 8
            for index in 0..<count {
                guard !Task.isCancelled else { return }
                let time = (Double(index) + 0.5) * duration / Double(count)
                if let result = try? await generator.image(at: CMTime(seconds: time, preferredTimescale: 600)) {
                    self?.frames.append(result.image)
                }
            }
        }
    }

    func seek(_ seconds: Double) {
        player.pause()
        player.seek(to: CMTime(seconds: seconds, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
    }

    func export(copy: Bool) {
        guard task == nil else { return }
        busy = true
        task = Task { [weak self] in
            guard let self else { return }
            defer { self.task = nil; self.busy = false }
            var clipboardFolder: URL?
            defer {
                if let clipboardFolder { try? FileManager.default.removeItem(at: clipboardFolder) }
            }
            do {
                let folder: URL
                if copy {
                    folder = try CaptureFiles.temporaryDirectory()
                    clipboardFolder = folder
                } else {
                    folder = try self.preferences.recordingFolder.map { URL(fileURLWithPath: $0, isDirectory: true) }
                        ?? FileManager.default.url(for: .desktopDirectory, in: .userDomainMask, appropriateFor: nil, create: false)
                }
                let dest = try CaptureFiles.recordingInfo(self.source).destination(in: folder, type: self.preferences.container)
                let output = try await MediaWorker.run(MediaWorker.Movie(
                    source: self.source.path, destination: dest.path, range: .init(duration: duration, start: start, end: end)
                ))
                if copy {
                    NSPasteboard.general.clearContents()
                    guard NSPasteboard.general.writeObjects([output as NSURL]) else { throw MediaWorker.Failure.movie }
                    retainClipboard?(folder)
                    clipboardFolder = nil
                }
                try? FileManager.default.removeItem(at: self.source)
                self.close()
            } catch is CancellationError {
            } catch {
                self.error = error.localizedDescription
                await rescue()
            }
        }
    }

    func discard() {
        guard !busy else { return }
        try? FileManager.default.removeItem(at: source)
        close()
    }

    private func rescue() async {
        guard let desktop = try? FileManager.default.url(for: .desktopDirectory, in: .userDomainMask, appropriateFor: nil, create: false) else { return }
        guard let info = try? CaptureFiles.recordingInfo(source) else { return }
        let dest = info.destination(in: desktop, type: source.pathExtension)
        if let output = try? await MediaWorker.run(MediaWorker.Movie(source: source.path, destination: dest.path, range: nil)) {
            error = "Export failed. The complete recording is also saved as \(output.lastPathComponent)."
        }
    }

    func close() {
        task?.cancel()
        filmstrip?.cancel()
        player.pause()
        window?.close()
        window = nil
        onClose?()
    }
}

private final class CaptureTrimmerPanel: NSPanel {
    var onClose: (() -> Void)?
    override func performClose(_ sender: Any?) { onClose?() }
}

private struct CaptureTrimmerView: View {
    @ObservedObject var trimmer: CaptureTrimmer

    var body: some View {
        VStack(spacing: CaptureTokens.spacing) {
            VideoPlayer(player: trimmer.player)
            if !trimmer.frames.isEmpty {
                HStack(spacing: CaptureTokens.spacing) {
                    ForEach(trimmer.frames.indices, id: \.self) { i in
                        Image(decorative: trimmer.frames[i], scale: 1)
                            .resizable().scaledToFit()
                    }
                }
                .frame(height: CaptureTokens.filmstripHeight)
                .accessibilityHidden(true)
            }
            if trimmer.duration > trimmer.minimum {
                Slider(value: $trimmer.start, in: 0...max(0, trimmer.end - trimmer.minimum)) { Text("Start") }
                    .onChange(of: trimmer.start) { _, value in trimmer.seek(value) }
                Slider(value: $trimmer.end, in: min(trimmer.duration, trimmer.start + trimmer.minimum)...trimmer.duration) {
                    Text("End")
                }
                .onChange(of: trimmer.end) { _, value in trimmer.seek(value) }
            }
            if let error = trimmer.error { Text(error).font(.callout).foregroundStyle(.secondary) }
            HStack {
                Button("Discard", role: .destructive) { trimmer.discard() }
                Spacer()
                Button("Copy") { trimmer.export(copy: true) }
                Button("Save") { trimmer.export(copy: false) }.keyboardShortcut(.defaultAction)
                    .buttonStyle(.islandProminent)
            }
        }
        .padding(CaptureTokens.padding)
        .disabled(trimmer.busy)
        .background {
            InterfaceSurface(fill: CaptureTokens.editorSurface, roundness: CaptureTokens.editorRadius,
                             tint: InterfaceDesign.panelTint)
        }
        .buttonStyle(.island)
        .tint(InterfaceDesign.accent)
    }
}
