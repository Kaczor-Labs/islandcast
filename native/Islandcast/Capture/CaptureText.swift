// Ported from the reference app, Screenshots/Service/ScreenshotsModule.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. Via Islandcast's crates/mac/src/capture/text.rs.

import CIslandcast
import CoreText
import Foundation
import Vision

enum CaptureText {
    struct Reading: Decodable, Sendable {
        let text: String
        let first: String?
    }

    enum Failure: Error { case recognize }

    @MainActor private static var warmup: Task<Void, Never>?

    // The first recognition loads Vision's models. A job that starts meanwhile waits for the same work.
    @MainActor
    @discardableResult
    static func warm() -> Task<Void, Never> {
        if let warmup { return warmup }
        let task = Task.detached(priority: .utility) {
            if let image = sample() { _ = try? observations(in: image) }
        }
        warmup = task
        return task
    }

    static func read(_ frame: CaptureFrame) async throws -> Reading {
        await warm().value
        try Task.checkCancellation()
        return try await Task.detached(priority: .userInitiated) {
            guard let seen = try? observations(in: frame.image),
                  let reading: Reading = rules(["op": "order", "observations": seen]) else { throw Failure.recognize }
            return reading
        }.value
    }

    static func rules<T: Decodable>(_ request: [String: Any]) -> T? {
        guard JSONSerialization.isValidJSONObject(request),
              let input = try? JSONSerialization.data(withJSONObject: request),
              let length = UInt32(exactly: input.count) else { return nil }
        var reply = ic_buf()
        defer { _ = ic_buf_free(reply) }
        let status = input.withUnsafeBytes {
            ic_capture_text($0.bindMemory(to: UInt8.self).baseAddress, length, &reply)
        }
        guard status == IC_OK, let data = reply.data else { return nil }
        return try? JSONDecoder().decode(T.self, from: Data(bytes: data, count: Int(reply.len)))
    }

    private static func observations(in image: CGImage) throws -> [[String: Any]] {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        request.automaticallyDetectsLanguage = true
        if let supported = try? request.supportedRecognitionLanguages(),
           let hints: [String] = rules(["op": "languages", "preferred": Locale.preferredLanguages,
                                        "supported": supported]), !hints.isEmpty {
            request.recognitionLanguages = hints
        }
        try VNImageRequestHandler(cgImage: image).perform([request])
        return (request.results ?? []).compactMap { result in
            guard let best = result.topCandidates(1).first else { return nil }
            // Vision measures from the lower-left corner; the ordering rule reads from the top.
            let box = result.boundingBox
            return ["text": best.string, "x": box.origin.x, "y": 1 - box.origin.y - box.height,
                    "width": box.width, "height": box.height]
        }
    }

    private static func sample() -> CGImage? {
        let size = CGSize(width: 800, height: 200)
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8,
                                      bytesPerRow: 0, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        context.setFillColor(gray: 1, alpha: 1)
        context.fill(CGRect(origin: .zero, size: size))
        let font = CTFontCreateUIFontForLanguage(.emphasizedSystem, 48, nil) as Any
        let text = NSAttributedString(string: "Sample text", attributes: [
            NSAttributedString.Key(kCTFontAttributeName as String): font
        ])
        context.textPosition = CGPoint(x: 40, y: 80)
        CTLineDraw(CTLineCreateWithAttributedString(text), context)
        return context.makeImage()
    }
}
