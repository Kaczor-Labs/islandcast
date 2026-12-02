import AppKit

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

    static func write(_ frame: CaptureFrame, to destination: URL) async throws -> URL {
        let folder = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = try await raw(frame, in: folder)
        return try await write(source, dimensions: CaptureDimensions(frame), to: destination)
    }

    static func write(
        _ source: URL, dimensions: CaptureDimensions, to destination: URL,
        authorize: @escaping @Sendable () async throws -> Void = {}
    ) async throws -> URL {
        try await MediaWorker.run(MediaWorker.Still(
            source: source.path, destination: destination.path, width: dimensions.width,
            height: dimensions.height, scale: dimensions.scale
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
    static func copyPNG(_ url: URL) throws {
        let data = try Data(contentsOf: url)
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

    static func pendingDestination(for source: URL, in directory: URL, type: String) -> URL {
        let stem = source.deletingPathExtension().lastPathComponent
        let timestamped = stem.split(separator: "@", maxSplits: 1).last.map(String.init)
        let name = timestamped.flatMap { $0.hasPrefix("Screen Recording ") ? $0 : nil }
            ?? "Screen Recording \(timestamp())"
        return directory.appendingPathComponent(name).appendingPathExtension(type)
    }

    static func isOrphan(_ url: URL) -> Bool {
        guard ["mov", "mp4"].contains(url.pathExtension),
              url.lastPathComponent.hasPrefix("pending-") else { return false }
        let idAndName = url.deletingPathExtension().lastPathComponent.dropFirst("pending-".count)
        let parts = idAndName.split(separator: "-", maxSplits: 1)
        guard parts.count == 2, let pid = pid_t(parts[0]), pid > 0,
              let id = parts[1].split(separator: "@", maxSplits: 1).first,
              UUID(uuidString: String(id)) != nil else { return false }
        return kill(pid, 0) == -1 && errno == ESRCH
    }
}
