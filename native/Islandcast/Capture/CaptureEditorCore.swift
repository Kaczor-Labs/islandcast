import CIslandcast
import CoreGraphics
import CoreText
import Foundation

struct CaptureEditorState: Decodable {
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

    struct TextDraft: Decodable {
        let bounds: [Double]
        let value: String

        init(from decoder: Decoder) throws {
            var fields = try decoder.unkeyedContainer()
            bounds = try fields.decode([Double].self)
            value = try fields.decode(String.self)
        }
    }
}

final class CaptureEditorCore {
    private var handle: OpaquePointer?

    struct Result {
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

    func call(_ op: String, _ fields: [String: Any] = [:]) throws -> Result {
        let data = try JSONSerialization.data(withJSONObject: fields.merging(["op": op]) { _, op in op })
        var reply = ic_buf()
        let frame = VisitedFrame()
        defer { _ = ic_buf_free(reply) }
        let status = submit(data, frame: frame, reply: &reply)
        guard status == IC_OK, let bytes = reply.data else { throw CaptureFailure.image }
        let state = try JSONDecoder().decode(CaptureEditorState.self, from: Data(bytes: bytes, count: Int(reply.len)))
        return Result(state: state, image: frame.image)
    }

    deinit {
        var out = ic_buf()
        _ = submit(Data("{\"op\":\"close\"}".utf8), frame: VisitedFrame(), reply: &out)
    }

    private func submit(_ data: Data, frame: VisitedFrame, reply: inout ic_buf) -> Int32 {
        data.withUnsafeBytes {
            ic_capture_edit(&handle, $0.bindMemory(to: UInt8.self).baseAddress, UInt32(clamping: $0.count),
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
