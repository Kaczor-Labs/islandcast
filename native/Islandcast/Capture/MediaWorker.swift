// Ported from the reference app, ScreenRecording/Service/RecordingExporter.swift,
// via Islandcast's crates/mac/src/capture/recording.rs
// (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later.

import AVFoundation
import CIslandcast
import Foundation

enum MediaWorker {
    protocol Request: Encodable, Sendable {
        var destination: String { get }
        var staging: String? { get set }
    }

    enum Publication: String, Encodable, Sendable {
        case unique, exclusive, replace
    }

    struct Still: Request {
        let op = "still"
        let source: String
        let destination: String
        let width: Int
        let height: Int
        let scale: Double
        var staging: String?
        var publication: Publication = .unique
    }

    struct Movie: Request {
        struct Range: Encodable, Sendable {
            let duration: Double
            let start: Double
            let end: Double
        }

        let op = "movie"
        let source: String
        let destination: String
        let range: Range?
        var recover = false
        var staging: String?
    }

    enum Failure: LocalizedError {
        case worker(String)
        case incomplete
        case movie

        var errorDescription: String? {
            switch self {
            case .worker(let message): message
            case .incomplete: "The media worker exited before finishing."
            case .movie: "The recording could not be exported."
            }
        }
    }

    static func run(
        _ request: some Request, authorize: @escaping @Sendable () async throws -> Void = {}
    ) async throws -> URL {
        try Task.checkCancellation()
        let parent = URL(fileURLWithPath: request.destination).deletingLastPathComponent()
        let attempt = try CaptureFiles.temporaryDirectory(in: parent, prefix: ".islandcast-media.")
        defer { try? FileManager.default.removeItem(at: attempt) }
        var request = request
        request.staging = attempt.path
        let input = Data("media:1\n".utf8) + (try JSONEncoder().encode(request))
        let job = try await Task.detached {
            try WorkerJob(id: 1, kind: UInt8(IC_WORKER_MEDIA), input: input)
        }.value
        return try await withTaskCancellationHandler {
            try await Task.detached(priority: .userInitiated) {
                while let reply = try job.next() {
                    switch reply.message {
                    case UInt8(IC_WORKER_QUESTION) where reply.data == Data("publish".utf8):
                        do {
                            try await authorize()
                        } catch {
                            job.cancel()
                            _ = try? job.next()
                            throw error
                        }
                        try job.answer(question: reply.sequence, data: reply.data)
                    case UInt8(IC_WORKER_DONE):
                        guard let path = String(data: reply.data, encoding: .utf8), path.hasPrefix("/") else {
                            throw Failure.incomplete
                        }
                        return URL(fileURLWithPath: path)
                    case UInt8(IC_WORKER_ERROR):
                        if reply.data == Data("cancelled".utf8) { throw CancellationError() }
                        throw Failure.worker(String(decoding: reply.data, as: UTF8.self))
                    default:
                        continue
                    }
                }
                throw Failure.incomplete
            }.value
        } onCancel: {
            job.cancel()
        }
    }

    static let codec: ic_movie_codec = { source, output, start, end in
        guard let source, let output else { return 1 }
        let sourceURL = URL(fileURLWithPath: String(cString: source))
        let outputURL = URL(fileURLWithPath: String(cString: output))
        let finished = DispatchSemaphore(value: 0)
        Task.detached {
            defer { finished.signal() }
            do {
                try await encode(sourceURL, to: outputURL, start: start, end: end)
            } catch {
                try? FileManager.default.removeItem(at: outputURL)
            }
        }
        finished.wait()
        return FileManager.default.fileExists(atPath: outputURL.path) ? 0 : 1
    }

    private static func encode(_ source: URL, to output: URL, start: Double, end: Double) async throws {
        let asset = AVURLAsset(url: source)
        let duration = try await asset.load(.duration)
        let tracks = try await asset.loadTracks(withMediaType: .video)
        guard duration.isNumeric, duration.seconds > 0, !tracks.isEmpty else { throw Failure.movie }
        let container: AVFileType = output.pathExtension == "mp4" ? .mp4 : .mov
        if end == 0, source.pathExtension == output.pathExtension {
            try FileManager.default.copyItem(at: source, to: output)
            return
        }
        for preset in [AVAssetExportPresetPassthrough, AVAssetExportPresetHighestQuality] {
            guard let session = AVAssetExportSession(asset: asset, presetName: preset),
                  session.supportedFileTypes.contains(container) else { continue }
            if end > 0 {
                session.timeRange = CMTimeRange(
                    start: CMTime(seconds: start, preferredTimescale: 600),
                    end: CMTime(seconds: end, preferredTimescale: 600)
                )
            }
            do {
                if #available(macOS 15, *) {
                    try await session.export(to: output, as: container)
                } else {
                    try await exportLegacy(session, to: output, as: container)
                }
                return
            } catch {
                try? FileManager.default.removeItem(at: output)
            }
        }
        throw Failure.movie
    }

    @available(macOS, introduced: 14, obsoleted: 15)
    private static func exportLegacy(_ session: AVAssetExportSession, to url: URL, as type: AVFileType) async throws {
        session.outputURL = url
        session.outputFileType = type
        await session.export()
        guard session.status == .completed else { throw session.error ?? Failure.movie }
    }
}
