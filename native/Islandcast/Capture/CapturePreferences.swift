import CIslandcast
import Foundation

struct CapturePreferences: Decodable, Sendable {
    enum Destination: String, Decodable, Sendable { case clipboard, file, both }

    let screenshots: Bool
    let colorPicker: Bool
    let colorFormat: String
    let shareHost: Bool
    let captureSharesHost: Bool
    let editAfterCapture: Bool
    let screenshotFolder: String?
    let destination: Destination
    let recordingEnabled: Bool
    let systemAudio: Bool
    let microphone: Bool
    let hevc: Bool
    let container: String
    let recordingFolder: String?

    static func load(from directory: URL, recording: Bool? = nil) async throws -> CapturePreferences {
        try await Task.detached {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let path = Array(directory.path.utf8)
            var reply = ic_buf()
            let status = path.withUnsafeBufferPointer {
                ic_capture_settings($0.baseAddress, UInt32(clamping: $0.count), recording.map { $0 ? 1 : 0 } ?? -1, &reply)
            }
            defer { _ = ic_buf_free(reply) }
            guard status == IC_OK, let data = reply.data else { throw CaptureFailure.unavailable }
            return try JSONDecoder().decode(Self.self, from: Data(bytes: data, count: Int(reply.len)))
        }.value
    }
}
