// Editor text layout ported from Vorssaint Utils,
// Sources/Vorssaint/Services/QuickTools/ScreenshotRenderer.swift (89d2626).
// Copyright (C) 2026 Vorssaint. GPL-3.0-or-later.

import CIslandcast
import CoreGraphics
import CoreText
import Foundation

struct CaptureEditorState: Decodable, Sendable {
    let keyAction: KeyAction?

    enum KeyAction: String, Decodable, Sendable {
        case pass, handled, copy, save, close, discard
        case saveAs = "save_as"
    }

    enum CodingKeys: String, CodingKey {
        case width, height, scale, undo, redo, dirty, selected, tool, crop, text
        case keyAction = "key_action"
    }
    let width: Int
    let height: Int
    let scale: Double
    let undo: Bool
    let redo: Bool
    let dirty: Bool
    let selected: Bool
    let tool: Int
    let crop: [Double]?
    let text: TextDraft?

    struct TextDraft: Decodable, Sendable {
        let bounds: [Double]
        let value: String

        init(from decoder: Decoder) throws {
            var fields = try decoder.unkeyedContainer()
            bounds = try fields.decode([Double].self)
            value = try fields.decode(String.self)
        }
    }
}

final class CaptureEditorCore: Sendable {
    private let queue = DispatchQueue(label: "islandcast.capture.editor", qos: .userInitiated)
    private let storage = Storage()

    // Queue submissions are the only access to the Rust handle, including destruction.
    private final class Storage: @unchecked Sendable {
        var handle: OpaquePointer?
    }

    struct Result: Sendable {
        let state: CaptureEditorState
        let image: CaptureFrame?
    }

    private final class VisitedFrame {
        var image: CaptureFrame?
    }

    static let visit: ic_capture_image_visit = { context, bytes, width, height, scale in
        guard let context, let bytes else { return }
        let count = Int(width) * Int(height) * 4
        let data = Data(bytes: bytes, count: count)
        if let image = CaptureFrame.makeImage(data, width: Int(width), height: Int(height)) {
            Unmanaged<VisitedFrame>.fromOpaque(context).takeUnretainedValue().image =
                CaptureFrame(image: image, scale: scale)
        }
    }

    func call(_ op: String, _ fields: [String: any Sendable] = [:]) async throws -> Result {
        let data = try JSONSerialization.data(withJSONObject: fields.merging(["op": op]) { _, op in op })
        return try await withCheckedThrowingContinuation { continuation in
            queue.async { [storage] in
                continuation.resume(with: Swift.Result { try Self.call(data, storage: storage) })
            }
        }
    }

    private static func call(_ data: Data, storage: Storage) throws -> Result {
        var reply = ic_buf()
        let frame = VisitedFrame()
        defer { _ = ic_buf_free(reply) }
        let status = submit(data, storage: storage, frame: frame, reply: &reply)
        guard status == IC_OK, let bytes = reply.data else { throw CaptureFailure.image }
        let state = try JSONDecoder().decode(CaptureEditorState.self, from: Data(bytes: bytes, count: Int(reply.len)))
        return Result(state: state, image: frame.image)
    }

    deinit {
        queue.async { [storage] in
            var out = ic_buf()
            _ = Self.submit(Data("{\"op\":\"close\"}".utf8), storage: storage, frame: VisitedFrame(), reply: &out)
            _ = ic_buf_free(out)
        }
    }

    private static func submit(_ data: Data, storage: Storage, frame: VisitedFrame, reply: inout ic_buf) -> Int32 {
        data.withUnsafeBytes {
            ic_capture_edit(&storage.handle, $0.bindMemory(to: UInt8.self).baseAddress, UInt32(clamping: $0.count),
                            Self.text, Self.visit, Unmanaged.passUnretained(frame).toOpaque(), &reply)
        }
    }

    private static let text: ic_capture_text_raster = { bytes, len, size, red, green, blue,
        rgba, width, height, measuredWidth, measuredHeight in
        guard let bytes, let space = CGColorSpace(name: CGColorSpace.sRGB),
              let color = CGColor(colorSpace: space, components: [red, green, blue, 1]),
              let font = CTFontCreateUIFontForLanguage(.system, size, nil) else { return 1 }
        let text = String(decoding: UnsafeBufferPointer(start: bytes, count: Int(len)), as: UTF8.self)
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [
            NSAttributedString.Key(kCTFontAttributeName as String): font,
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): color
        ]))
        var ascent: CGFloat = 0
        var descent: CGFloat = 0
        var leading: CGFloat = 0
        measuredWidth?.pointee = CTLineGetTypographicBounds(line, &ascent, &descent, &leading)
        measuredHeight?.pointee = ascent + descent + leading
        guard let rgba else { return 0 }
        guard let context = CGContext(
            data: rgba, width: Int(width), height: Int(height), bitsPerComponent: 8,
            bytesPerRow: Int(width) * 4, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return 1 }
        context.textPosition = CGPoint(x: 2, y: Double(height) - ascent)
        CTLineDraw(line, context)
        CaptureFrame.unpremultiply(rgba, pixels: Int(width) * Int(height))
        return 0
    }
}

@MainActor
final class CaptureEditorJobs {
    typealias Operation = @MainActor () async -> Void

    private struct Job {
        let replaceKey: String?
        let run: Operation
    }

    private var pending: [Job] = []
    private var latestPreview: Operation?
    private var running = false
    private var nextJobIndex: Int?

    func submit(replacing key: String? = nil, _ operation: @escaping Operation) {
        let job = Job(replaceKey: key, run: operation)
        if let index = nextJobIndex {
            pending.insert(job, at: index)
            nextJobIndex = index + 1
        } else if let key, pending.last?.replaceKey == key {
            pending[pending.count - 1] = job
        } else {
            pending.append(job)
        }
        drain()
    }

    // A forwarded native event can enqueue text edits while later keys are already waiting.
    func beforePending(_ action: () -> Void) {
        nextJobIndex = 0
        defer { nextJobIndex = nil }
        action()
    }

    func preview(_ operation: @escaping Operation) {
        latestPreview = operation
        drain()
    }

    private func drain() {
        guard !running else { return }
        running = true
        Task {
            while !pending.isEmpty || latestPreview != nil {
                if !pending.isEmpty {
                    let job = pending.removeFirst()
                    await job.run()
                } else if let preview = latestPreview {
                    latestPreview = nil
                    await preview()
                }
            }
            running = false
        }
    }
}
