import AppKit
import CIslandcast

struct CaptureDimensions: Sendable {
    let width: Int
    let height: Int
    let scale: Double

    init(_ frame: CaptureFrame) {
        width = frame.width
        height = frame.height
        scale = frame.scale
    }
}

enum CaptureFiles {
    static func temporaryDirectory(
        in parent: URL = FileManager.default.temporaryDirectory, prefix: String = "islandcast-capture."
    ) throws -> URL {
        let path = parent.appendingPathComponent(prefix + "XXXXXX").path
        var template = Array(path.utf8CString)
        let folder = template.withUnsafeMutableBufferPointer {
            mkdtemp($0.baseAddress!).map { String(cString: $0) }
        }
        guard let folder else { throw POSIXError(.EIO) }
        return URL(fileURLWithPath: folder, isDirectory: true)
    }

    static func raw(_ frame: CaptureFrame, in folder: URL) async throws -> URL {
        try await Task.detached {
            let path = folder.appendingPathComponent("Original.rgba")
            try frame.rgba().write(to: path, options: .withoutOverwriting)
            return path
        }.value
    }

    static func write(
        _ frame: CaptureFrame, to destination: URL, publication: MediaWorker.Publication = .unique
    ) async throws -> URL {
        let folder = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = try await raw(frame, in: folder)
        return try await write(source, dimensions: CaptureDimensions(frame), to: destination, publication: publication)
    }

    static func write(
        _ source: URL, dimensions: CaptureDimensions, to destination: URL,
        publication: MediaWorker.Publication = .unique,
        authorize: @escaping @Sendable () async throws -> Void = {}
    ) async throws -> URL {
        try await MediaWorker.run(MediaWorker.Still(
            source: source.path, destination: destination.path, width: dimensions.width,
            height: dimensions.height, scale: dimensions.scale, publication: publication
        ), authorize: authorize)
    }

    static func screenshotName() -> String { "Screenshot \(timestamp()).png" }

    static func timestamp() -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd 'at' HH.mm.ss"
        return formatter.string(from: Date())
    }

    @MainActor
    static func copyPNG(_ url: URL) async throws {
        let data = try await Task.detached { try Data(contentsOf: url, options: .mappedIfSafe) }.value
        try Task.checkCancellation()
        let item = NSPasteboardItem()
        guard item.setData(data, forType: .png) else { throw CaptureFailure.image }
        NSPasteboard.general.clearContents()
        guard NSPasteboard.general.writeObjects([item]) else { throw CaptureFailure.image }
    }
}

extension CaptureFiles {
    static func freeSpace(in directory: URL) -> Int? {
        try? directory.resourceValues(forKeys: [.volumeAvailableCapacityKey]).volumeAvailableCapacity
    }

    struct RecordingInfo: Decodable {
        let stem: String
        let orphan: Bool

        func destination(in directory: URL, type: String) -> URL {
            directory.appendingPathComponent(stem).appendingPathExtension(type)
        }
    }

    static func recordingInfo(_ source: URL) throws -> RecordingInfo {
        let input = try JSONSerialization.data(withJSONObject: [
            "source": source.path, "fallback": "Screen Recording \(timestamp())"
        ])
        var reply = ic_buf()
        defer { _ = ic_buf_free(reply) }
        let status = input.withUnsafeBytes {
            ic_capture_recording_info($0.bindMemory(to: UInt8.self).baseAddress, UInt32(clamping: $0.count), &reply)
        }
        guard status == IC_OK, let data = reply.data else { throw MediaWorker.Failure.movie }
        return try JSONDecoder().decode(RecordingInfo.self, from: Data(bytes: data, count: Int(reply.len)))
    }
}
