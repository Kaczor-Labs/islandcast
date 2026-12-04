// Ported from the reference app, ScreenRecording/Service/ScreenRecordingModule.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. Via Islandcast's crates/app/src/capture/recording.rs.

import AppKit
import AVFoundation
import ScreenCaptureKit

@MainActor
final class CaptureHost: NSObject, NSMenuDelegate {
    enum Command { case stillArea, stillScreen, recordArea, recordWindow, recordScreen }

    private let directory: URL
    private let leases = PrivacyLeases()
    private var selector: CaptureSelector?
    private var editor: CaptureEditor?
    private var openingEditor = false
    private var trimmer: CaptureTrimmer?
    private var recording: AnyObject?
    private var stop: (() -> Void)?
    private var task: Task<Void, Never>?
    private var recovery: Task<Void, Never>?
    private var clipboardFolder: URL?
    private var last: (source: URL, dimensions: CaptureDimensions)?

    private(set) var preferences: CapturePreferences? { didSet { onStateChange?() } }
    private(set) var capturing = false { didSet { onStateChange?() } }
    private(set) var recordingActive = false { didSet { onStateChange?() } }
    private var reviewingRecording = false
    private var shuttingDown = false
    private var terminationReply: (() -> Void)?
    private var terminationDeadline: Timer?

    var onSharing: ((Bool) -> Void)?
    var onStateChange: (() -> Void)?

    var isCapturing: Bool { capturing }
    var isRecordingEnabled: Bool { preferences?.recordingEnabled == true }
    var isRecordingActive: Bool { recordingActive }

    init(directory: URL, editor: CaptureEditor? = nil, stop: (() -> Void)? = nil) {
        self.directory = directory
        self.editor = editor
        self.stop = stop
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        func add(_ title: String, action: Selector, enabled: Bool = true) -> NSMenuItem {
            let item = menu.addItem(withTitle: title, action: action, keyEquivalent: "")
            item.target = self
            item.isEnabled = enabled
            return item
        }
        if capturing {
            _ = add("Cancel Capture", action: #selector(cancelCapture))
        } else if recordingActive {
            _ = add("Stop Recording", action: #selector(stopRecording))
        } else {
            let screenshots = preferences?.screenshots != false && !openingEditor
            _ = add("Capture Area", action: #selector(captureArea), enabled: screenshots)
            _ = add("Capture Screen", action: #selector(captureScreen), enabled: screenshots)
            _ = add("Edit Last Screenshot", action: #selector(edit), enabled: screenshots && last != nil)
            menu.addItem(.separator())
            let recording = preferences?.recordingEnabled == true
            add("Screen Recording", action: #selector(toggleRecording)).state = recording ? .on : .off
            if recording {
                _ = add("Record Area", action: #selector(recordArea), enabled: !reviewingRecording)
                _ = add("Record Window", action: #selector(recordWindow), enabled: !reviewingRecording)
                _ = add("Record Screen", action: #selector(recordScreen), enabled: !reviewingRecording)
            }
        }
    }

    func runCommand(_ id: String) {
        let stills = preferences?.screenshots != false && !openingEditor && !capturing && !recordingActive
        let records = isRecordingEnabled && !reviewingRecording && !capturing && !recordingActive
        switch id {
        case "command:nc-screenshot-area" where stills: run(.stillArea)
        case "command:nc-screenshot-display" where stills: run(.stillScreen)
        case "command:nc-edit-last-screenshot" where stills: editLast()
        case "command:nc-record-area" where records: run(.recordArea)
        case "command:nc-record-window" where records: run(.recordWindow)
        case "command:nc-record-screen" where records: run(.recordScreen)
        case "command:nc-stop-recording" where recordingActive: stop?()
        case "command:nc-cancel-capture" where capturing: cancel()
        default: break
        }
    }

    @objc private func captureArea() { run(.stillArea) }
    @objc private func captureScreen() { run(.stillScreen) }
    @objc private func edit() { editLast() }
    @objc private func cancelCapture() { cancel() }
    @objc private func stopRecording() { stop?() }
    @objc private func toggleRecording() { setRecording(preferences?.recordingEnabled != true) }
    @objc private func recordArea() { run(.recordArea) }
    @objc private func recordWindow() { run(.recordWindow) }
    @objc private func recordScreen() { run(.recordScreen) }

    func prepare() {
        recovery = Task { [weak self] in
            guard let self else { return }
            self.preferences = try? await CapturePreferences.load(from: self.directory)
            if let preferences { onSharing?(preferences.captureSharesHost) }
            await recoverPending()
        }
    }

    func terminationDecision(
        reply: @escaping () -> Void,
        scheduleDeadline: ((TimeInterval, @escaping @MainActor () -> Void) -> Void)? = nil
    ) -> NSApplication.TerminateReply {
        if terminationReply != nil { return .terminateLater }
        guard recordingActive else { return .terminateNow }
        terminationReply = reply
        let expire: @MainActor () -> Void = { [weak self] in self?.finishTermination() }
        let delay: TimeInterval = 3
        if let scheduleDeadline {
            scheduleDeadline(delay, expire)
        } else {
            let timer = Timer(timeInterval: delay, repeats: false) { _ in
                MainActor.assumeIsolated { expire() }
            }
            terminationDeadline = timer
            // AppKit runs in modal panel mode while waiting for the reply.
            RunLoop.main.add(timer, forMode: .modalPanel)
        }
        shutdown()
        return .terminateLater
    }

    private func finishTermination() {
        guard let reply = terminationReply else { return }
        terminationReply = nil
        terminationDeadline?.invalidate()
        terminationDeadline = nil
        reply()
    }

    func shutdown() {
        guard !shuttingDown else { return }
        shuttingDown = true
        recovery?.cancel()
        cancel()
        stop?()
        editor?.close()
        trimmer?.close()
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
        guard !shuttingDown, task == nil, !recordingActive, !openingEditor else { return }
        capturing = true
        task = Task { [weak self] in
            guard let self else { return }
            defer { self.task = nil; self.capturing = false }
            do {
                let preferences = try await CapturePreferences.load(from: directory)
                self.preferences = preferences
                self.onSharing?(preferences.captureSharesHost)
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
            try await CaptureFiles.copyPNG(output)
            try? FileManager.default.removeItem(at: output)
        case .file, .both:
            let destination = try preferences.screenshotFolder.map { URL(fileURLWithPath: $0, isDirectory: true) }
                ?? FileManager.default.url(for: .downloadsDirectory, in: .userDomainMask, appropriateFor: nil, create: false)
            let output = try await CaptureFiles.write(source, dimensions: dimensions,
                to: destination.appendingPathComponent(CaptureFiles.screenshotName()), authorize: authorize)
            if preferences.destination == .both { try? await CaptureFiles.copyPNG(output) }
        }
    }

    private func editLast(replace: Bool = false) {
        guard !shuttingDown, !openingEditor, preferences?.screenshots != false, let last else { return }
        if let editor {
            if replace { editor.requestClose { [weak self] in self?.editLast() } }
            else { editor.focus() }
            return
        }
        let saveFolder = preferences?.screenshotFolder.map { URL(fileURLWithPath: $0, isDirectory: true) }
        openingEditor = true
        Task { [weak self] in
            guard let self else { return }
            defer { openingEditor = false }
            do {
                let editor = try await CaptureEditor(source: last.source, dimensions: last.dimensions, saveFolder: saveFolder)
                guard !shuttingDown else { editor.close(); return }
                editor.onClose = { [weak self] in self?.editor = nil }
                self.editor = editor
                editor.show()
            } catch {
                if !shuttingDown { report(error) }
            }
        }
    }

    func select(
        _ mode: CaptureSelector.Mode, displays: [CaptureDisplay], windows: [CaptureWindow],
        panels: [NSPanel] = [],
        show: (CaptureSelector) -> Void = { $0.show() }
    ) async -> CaptureSelection? {
        let selector = CaptureSelector(mode: mode, displays: displays, windows: windows, panels: panels)
        self.selector = selector
        defer { self.selector = nil }
        let selection = await withTaskCancellationHandler {
            await selector.waitForChoice(show: show)
        } onCancel: {
            Task { @MainActor in selector.choose(nil) }
        }
        return Task.isCancelled ? nil : selection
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
        try await startRecording(record) {
            if preferences.microphone {
                try await CaptureGrant.run(leases, job: UInt64.random(in: 1...UInt64.max), service: .microphone) {
                    try await record.start(selection, preferences: preferences, excluding: exclusions)
                }
            } else {
                try await record.start(selection, preferences: preferences, excluding: exclusions)
            }
        }
    }

    @available(macOS 15, *)
    func startRecording(_ record: CaptureRecording, start: () async throws -> Void) async throws {
        recording = record
        do {
            try await start()
        } catch {
            if Task.isCancelled {
                await record.discard()
                recording = nil
                throw CancellationError()
            }
            recording = nil
            throw error
        }
        if Task.isCancelled {
            await record.discard()
            recording = nil
        } else {
            recordingActive = true
            stop = { Task { await record.stop() } }
            record.didStart()
        }
    }

    func recordingFinished() {
        recording = nil
        stop = nil
        recordingActive = false
        finishTermination()
    }

    private func recorded(_ result: Result<URL, Error>, preferences: CapturePreferences) {
        recordingFinished()
        guard !shuttingDown else { return }
        switch result {
        case .success(let url):
            reviewingRecording = true
            Task { [weak self] in
                guard let self else { return }
                do {
                    let duration = try await AVURLAsset(url: url).load(.duration).seconds
                    guard !shuttingDown else { return }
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
                    if !shuttingDown { report(error) }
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
        for source in files {
            if Task.isCancelled { return }
            guard let info = try? CaptureFiles.recordingInfo(source), info.orphan else { continue }
            let destination = info.destination(in: desktop, type: "mov")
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
