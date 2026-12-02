import AppKit
import AVFoundation
import ScreenCaptureKit
import SwiftUI

@MainActor
final class CaptureHost: ObservableObject {
    enum Command { case stillArea, stillScreen, recordArea, recordWindow, recordScreen }

    private let directory: URL
    private let leases = PrivacyLeases()
    private var selector: CaptureSelector?
    private var editor: CaptureEditor?
    private var trimmer: CaptureTrimmer?
    private var recording: AnyObject?
    private var stop: (() -> Void)?
    private var task: Task<Void, Never>?
    private var recovery: Task<Void, Never>?
    private var clipboardFolder: URL?
    private var last: (source: URL, dimensions: CaptureDimensions)?

    @Published private(set) var preferences: CapturePreferences?
    @Published private(set) var capturing = false
    @Published private(set) var recordingActive = false
    @Published private var reviewingRecording = false

    var onSharing: ((Bool) -> Void)?

    init(directory: URL) {
        self.directory = directory
    }

    @ViewBuilder
    var menu: some View {
        if capturing {
            Button("Cancel Capture") { self.cancel() }
        } else if recordingActive {
            Button("Stop Recording") { self.stop?() }
        } else {
            Button("Capture Area") { self.run(.stillArea) }.disabled(preferences?.screenshots == false)
            Button("Capture Screen") { self.run(.stillScreen) }.disabled(preferences?.screenshots == false)
            Button("Edit Last Screenshot") { self.editLast() }.disabled(last == nil || preferences?.screenshots == false)
            Divider()
            Toggle("Screen Recording", isOn: Binding(
                get: { self.preferences?.recordingEnabled ?? false },
                set: { self.setRecording($0) }
            ))
            if preferences?.recordingEnabled == true {
                Group {
                    Button("Record Area") { self.run(.recordArea) }
                    Button("Record Window") { self.run(.recordWindow) }
                    Button("Record Screen") { self.run(.recordScreen) }
                }.disabled(reviewingRecording)
            }
        }
    }

    func prepare() {
        recovery = Task { [weak self] in
            guard let self else { return }
            self.preferences = try? await CapturePreferences.load(from: self.directory)
            if let preferences { onSharing?(preferences.shareHost) }
            await recoverPending()
        }
    }

    func shutdown() {
        recovery?.cancel()
        cancel()
        if let last { try? FileManager.default.removeItem(at: last.source.deletingLastPathComponent()) }
        if let clipboardFolder { try? FileManager.default.removeItem(at: clipboardFolder) }
    }

    private func setRecording(_ enabled: Bool) {
        Task {
            do {
                preferences = try await CapturePreferences.load(from: directory, recording: enabled)
            } catch {
                report(error)
            }
        }
    }

    private func cancel() {
        task?.cancel()
        selector?.choose(nil)
    }

    private func run(_ command: Command) {
        guard task == nil, !recordingActive else { return }
        capturing = true
        task = Task { [weak self] in
            guard let self else { return }
            defer { self.task = nil; self.capturing = false }
            do {
                let preferences = try await CapturePreferences.load(from: directory)
                self.preferences = preferences
                self.onSharing?(preferences.shareHost)
                try Task.checkCancellation()
                let id = UInt64.random(in: 1...UInt64.max)
                if command == .stillArea || command == .stillScreen {
                    guard preferences.screenshots else { return }
                    try await CaptureGrant.run(leases, job: id) {
                        try await self.still(command, preferences: preferences)
                    }
                } else {
                    guard preferences.recordingEnabled, !reviewingRecording else { return }
                    guard #available(macOS 15, *) else { throw CaptureFailure.oldSystem }
                    try await CaptureGrant.run(leases, job: id) {
                        try await self.beginRecording(command, preferences: preferences)
                    }
                }
            } catch is CancellationError {
            } catch {
                if !(error is CaptureFailure), !CGPreflightScreenCaptureAccess() { report(CaptureFailure.denied) }
                else { report(error) }
            }
        }
    }

    private func exclusions(_ preferences: CapturePreferences) -> CaptureExclusions {
        let windows = NSApp.windows.filter { $0.sharingType == .none }.map(\.windowNumber)
        return CaptureExclusions(privateWindows: Set(windows.compactMap(CGWindowID.init(exactly:))),
                                 host: getpid(), shareHost: preferences.shareHost)
    }

    private func still(_ command: Command, preferences: CapturePreferences) async throws {
        let frame: CaptureFrame
        if command == .stillArea {
            let (displays, windows) = try await CaptureAcquisition.freeze(excluding: exclusions(preferences))
            try Task.checkCancellation()
            guard case .still(let result)? = await select(.still, displays: displays, windows: windows) else { return }
            frame = result
        } else {
            let pointer = CGEvent(source: nil)?.location ?? .zero
            frame = try await CaptureAcquisition.screen(at: pointer, excluding: exclusions(preferences))
        }
        try Task.checkCancellation()
        let folder = try CaptureFiles.temporaryDirectory()
        let source: URL
        do {
            source = try await CaptureFiles.raw(frame, in: folder)
            try Task.checkCancellation()
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
        if let previous = last { try? FileManager.default.removeItem(at: previous.source.deletingLastPathComponent()) }
        let dimensions = CaptureDimensions(frame)
        last = (source, dimensions)
        if preferences.editAfterCapture {
            editLast(replace: true)
            return
        }
        let authorize: @Sendable () async throws -> Void = { [directory] in
            let current = try await CapturePreferences.load(from: directory)
            guard current.screenshots else { throw CancellationError() }
        }
        switch preferences.destination {
        case .clipboard:
            let output = try await CaptureFiles.write(source, dimensions: dimensions,
                to: folder.appendingPathComponent("Screenshot.png"), authorize: authorize)
            try CaptureFiles.copyPNG(output)
            try? FileManager.default.removeItem(at: output)
        case .file, .both:
            let destination = try preferences.screenshotFolder.map { URL(fileURLWithPath: $0, isDirectory: true) }
                ?? FileManager.default.url(for: .downloadsDirectory, in: .userDomainMask, appropriateFor: nil, create: false)
            let output = try await CaptureFiles.write(source, dimensions: dimensions,
                to: destination.appendingPathComponent(CaptureFiles.screenshotName()), authorize: authorize)
            if preferences.destination == .both { try? CaptureFiles.copyPNG(output) }
        }
    }

    private func editLast(replace: Bool = false) {
        guard preferences?.screenshots != false, let last else { return }
        if let editor {
            if replace { editor.requestClose { [weak self] in self?.editLast() } }
            else { editor.focus() }
            return
        }
        do {
            let editor = try CaptureEditor(source: last.source, dimensions: last.dimensions)
            editor.onClose = { [weak self] in self?.editor = nil }
            self.editor = editor
            editor.show()
        } catch {
            report(error)
        }
    }

    private func select(
        _ mode: CaptureSelector.Mode, displays: [CaptureDisplay], windows: [CaptureWindow]
    ) async -> CaptureSelection? {
        await withCheckedContinuation { continuation in
            let selector = CaptureSelector(mode: mode, displays: displays, windows: windows) { [weak self] choice in
                self?.selector = nil
                continuation.resume(returning: choice)
            }
            self.selector = selector
            selector.show()
        }
    }

    @available(macOS 15, *)
    private func beginRecording(_ command: Command, preferences: CapturePreferences) async throws {
        let exclusions = exclusions(preferences)
        let content = try await CaptureAcquisition.shareable()
        let pointer = CGEvent(source: nil)?.location ?? .zero
        let displays = content.displays.sorted { lhs, rhs in
            lhs.displayID == CGMainDisplayID() && rhs.displayID != CGMainDisplayID()
        }.map { CaptureDisplay(id: $0.displayID, frame: $0.frame, still: nil) }
        let selection: CaptureSelection
        if command == .recordScreen {
            guard let display = displays.first(where: { $0.frame.contains(pointer) }) ?? displays.first else {
                throw CaptureFailure.unavailable
            }
            selection = .display(display.id)
        } else {
            let mode: CaptureSelector.Mode = command == .recordArea ? .area : .window
            let windows = CaptureAcquisition.frontToBack(excluding: exclusions)
            try Task.checkCancellation()
            guard let target = await select(mode, displays: displays, windows: windows) else { return }
            selection = target
        }
        try Task.checkCancellation()
        let directory = directory.appendingPathComponent("Recordings", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let file = directory.appendingPathComponent(
            "pending-\(getpid())-\(UUID().uuidString)@Screen Recording \(CaptureFiles.timestamp())"
        ).appendingPathExtension(preferences.container)
        let record = CaptureRecording(file: file) { [weak self] result in self?.recorded(result, preferences: preferences) }
        guard CGPreflightScreenCaptureAccess() else { throw CaptureFailure.denied }
        recording = record
        do {
            if preferences.microphone {
                try await CaptureGrant.run(leases, job: UInt64.random(in: 1...UInt64.max), service: .microphone) {
                    try await record.start(selection, preferences: preferences, excluding: exclusions)
                }
            } else {
                try await record.start(selection, preferences: preferences, excluding: exclusions)
            }
        } catch {
            recording = nil
            throw error
        }
        if Task.isCancelled {
            await record.stop()
        } else if recording != nil {
            recordingActive = true
            stop = { Task { await record.stop() } }
        }
    }

    private func recorded(_ result: Result<URL, Error>, preferences: CapturePreferences) {
        recording = nil
        stop = nil
        recordingActive = false
        switch result {
        case .success(let url):
            reviewingRecording = true
            Task { [weak self] in
                guard let self else { return }
                do {
                    let duration = try await AVURLAsset(url: url).load(.duration).seconds
                    guard duration.isFinite, duration > 0 else { throw MediaWorker.Failure.movie }
                    let trimmer = CaptureTrimmer(source: url, duration: duration, preferences: preferences)
                    trimmer.onClose = { [weak self] in
                        self?.trimmer = nil
                        self?.reviewingRecording = false
                    }
                    trimmer.retainClipboard = { [weak self] folder in
                        if let previous = self?.clipboardFolder { try? FileManager.default.removeItem(at: previous) }
                        self?.clipboardFolder = folder
                    }
                    self.trimmer = trimmer
                    trimmer.show()
                } catch {
                    reviewingRecording = false
                    report(error)
                }
            }
        case .failure(let error):
            report(error)
        }
    }

    private func recoverPending() async {
        let work = directory.appendingPathComponent("Recordings", isDirectory: true)
        guard let files = try? FileManager.default.contentsOfDirectory(at: work, includingPropertiesForKeys: nil),
              let desktop = try? FileManager.default.url(for: .desktopDirectory, in: .userDomainMask, appropriateFor: nil, create: false) else { return }
        for source in files where CaptureFiles.isOrphan(source) {
            if Task.isCancelled { return }
            let destination = CaptureFiles.pendingDestination(for: source, in: desktop, type: "mov")
            _ = try? await MediaWorker.run(MediaWorker.Movie(source: source.path, destination: destination.path,
                                                             range: nil, recover: true))
        }
    }

    private func report(_ error: Error) {
        let alert = NSAlert(error: error)
        if case CaptureFailure.denied = error {
            alert.addButton(withTitle: "Open System Settings")
            if alert.runModal() == .alertSecondButtonReturn,
               let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") {
                NSWorkspace.shared.open(url)
            }
        } else {
            alert.runModal()
        }
    }
}
