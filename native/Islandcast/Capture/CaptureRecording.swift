// Ported from the reference app, ScreenRecording/Service/RecordingCaptureEngine.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// Via Islandcast's crates/mac/src/capture/recording.rs.
// AGPL-3.0-or-later.

import AVFoundation
import Foundation
import ObjectiveC
import ScreenCaptureKit

@available(macOS 15, *)
@MainActor
final class CaptureRecording: NSObject, SCRecordingOutputDelegate, SCStreamDelegate {
    private static var discardedDelegateKey: UInt8 = 0

    private let file: URL
    private let complete: (Result<URL, Error>) -> Void
    private var stopCapture: (() async throws -> Void)?
    private var output: SCRecordingOutput?
    private var activity: NSObjectProtocol?
    private var disk: DispatchSourceFileSystemObject?
    private var lastDiskCheck: TimeInterval = 0
    private var stopTask: Task<Void, Error>?
    private var starting = true
    private var startResult: Result<URL, Error>?
    private var completed = false
    private var discarded = false

    enum Failure: LocalizedError {
        case noSpace

        var errorDescription: String? { "There is not enough space to record." }
    }

    init(file: URL, stopCapture: (() async throws -> Void)? = nil, complete: @escaping (Result<URL, Error>) -> Void) {
        self.file = file
        self.stopCapture = stopCapture
        self.complete = complete
    }

    func start(_ selection: CaptureSelection, preferences: CapturePreferences, excluding exclusions: CaptureExclusions) async throws {
        if let available = CaptureFiles.freeSpace(in: file.deletingLastPathComponent()), available < 2_000_000_000 {
            throw Failure.noSpace
        }
        let content = try await CaptureAcquisition.shareable()
        try Task.checkCancellation()
        let config = SCStreamConfiguration()
        let filter: SCContentFilter
        switch selection {
        case .window(let id):
            guard let window = content.windows.first(where: { $0.windowID == id }),
                  !exclusions.contains(id: id, owner: window.owningApplication?.processID ?? 0) else {
                throw CaptureFailure.unavailable
            }
            filter = SCContentFilter(desktopIndependentWindow: window)
            config.scalesToFit = true
        case .area(let id, _), .display(let id):
            guard let display = content.displays.first(where: { $0.displayID == id }) else {
                throw CaptureFailure.unavailable
            }
            filter = SCContentFilter(display: display, excludingWindows: exclusions.filter(content.windows))
            if case .area(_, let bounds) = selection {
                config.sourceRect = bounds.offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
            }
        case .still:
            throw CaptureFailure.unavailable
        }
        let size = config.sourceRect.isEmpty ? filter.contentRect.size : config.sourceRect.size
        let scale = Double(filter.pointPixelScale)
        let width = floor(size.width * scale)
        let height = floor(size.height * scale)
        guard width > 0, height > 0, width < 16_386, height < 16_386 else { throw CaptureFailure.unavailable }
        config.width = max(32, Int(width) & ~1)
        config.height = max(32, Int(height) & ~1)
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.captureResolution = .best
        config.ignoreShadowsDisplay = true
        config.ignoreShadowsSingleWindow = true
        config.shouldBeOpaque = true
        config.capturesAudio = preferences.systemAudio
        config.excludesCurrentProcessAudio = true
        config.sampleRate = 48_000
        config.channelCount = 2
        config.captureMicrophone = preferences.microphone

        let stream = SCStream(filter: filter, configuration: config, delegate: self)
        let outputConfig = SCRecordingOutputConfiguration()
        outputConfig.outputURL = file
        outputConfig.outputFileType = preferences.container == "mp4" ? .mp4 : .mov
        outputConfig.videoCodecType = preferences.hevc ? .hevc : .h264
        let output = SCRecordingOutput(configuration: outputConfig, delegate: self)
        try stream.addRecordingOutput(output)
        stopCapture = { try await stream.stopCapture() }
        self.output = output
        activity = ProcessInfo.processInfo.beginActivity(
            options: [.idleSystemSleepDisabled, .userInitiated], reason: "Recording the screen"
        )
        do {
            try await stream.startCapture()
        } catch {
            if !Task.isCancelled {
                completed = true
                release()
            }
            throw error
        }
    }

    func didStart() {
        starting = false
        if let result = startResult {
            startResult = nil
            finish(result)
        }
    }

    func stop() async {
        guard !completed, stopTask == nil, let stopTask = stopStream() else { return }
        do {
            try await stopTask.value
        } catch {
            finish(.failure(error))
        }
    }

    func discard() async {
        discarded = true
        completed = true
        startResult = nil
        if let output {
            // Keep the weak delegate alive while ScreenCaptureKit still owns the output.
            objc_setAssociatedObject(output, &Self.discardedDelegateKey, self, .OBJC_ASSOCIATION_RETAIN)
        }
        if let stopTask = stopStream() { _ = await stopTask.result }
        release()
        try? FileManager.default.removeItem(at: file)
    }

    private func stopStream() -> Task<Void, Error>? {
        if let stopTask { return stopTask }
        guard let stopCapture else { return nil }
        let task = Task { try await stopCapture() }
        stopTask = task
        return task
    }

    nonisolated func recordingOutputDidStartRecording(_ recordingOutput: SCRecordingOutput) {
        Task { @MainActor in
            if !completed { watchDisk() }
        }
    }

    nonisolated func recordingOutputDidFinishRecording(_ recordingOutput: SCRecordingOutput) {
        Task { @MainActor in finish(.success(file)) }
    }

    nonisolated func recordingOutput(_ recordingOutput: SCRecordingOutput, didFailWithError error: any Error) {
        Task { @MainActor in finish(.failure(error)) }
    }

    nonisolated func stream(_ stream: SCStream, didStopWithError error: any Error) {
        Task { @MainActor in finish(.failure(error)) }
    }

    private func watchDisk() {
        guard disk == nil else { return }
        let descriptor = open(file.path, O_EVTONLY | O_CLOEXEC)
        guard descriptor >= 0 else { return }
        let source = DispatchSource.makeFileSystemObjectSource(
            fileDescriptor: descriptor, eventMask: [.write, .extend], queue: .main
        )
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated { self?.checkDisk() }
        }
        source.setCancelHandler { close(descriptor) }
        disk = source
        source.activate()
    }

    private func checkDisk() {
        let now = ProcessInfo.processInfo.systemUptime
        guard now - lastDiskCheck >= 1 else { return }
        lastDiskCheck = now
        guard let available = CaptureFiles.freeSpace(in: file.deletingLastPathComponent()), available < 500_000_000 else { return }
        Task { await stop() }
    }

    func finish(_ result: Result<URL, Error>) {
        if discarded {
            try? FileManager.default.removeItem(at: file)
            return
        }
        guard !completed else { return }
        if starting {
            if startResult == nil { startResult = result }
            return
        }
        completed = true
        _ = stopStream()
        release()
        complete(result)
    }

    private func release() {
        disk?.cancel()
        disk = nil
        stopCapture = nil
        output = nil
        if let activity {
            ProcessInfo.processInfo.endActivity(activity)
            self.activity = nil
        }
    }
}
