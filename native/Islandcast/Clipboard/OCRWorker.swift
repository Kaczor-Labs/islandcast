import Foundation
import ImageIO
import Vision

enum OCRWorker {
    static func run(_ input: [String: Any]) -> Data? {
        guard let path = input["path"] as? String else { return nil }
        let url = URL(fileURLWithPath: path)
        guard let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey]),
              values.isRegularFile == true, let size = values.fileSize, size <= 32_000_000 else { return nil }
        var result = ""
        if input["pdf"] as? Bool == true {
            guard let pdf = CGPDFDocument(url as CFURL), !pdf.isEncrypted || pdf.isUnlocked else { return nil }
            for index in 1...max(1, min(pdf.numberOfPages, 64)) {
                guard let page = pdf.page(at: index), let image = render(page) else { continue }
                if let text = try? recognize(image), !text.isEmpty { result += text + "\n" }
                if result.utf8.count >= 32_000 { break }
            }
        } else {
            guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                    kCGImageSourceCreateThumbnailFromImageAlways: true,
                    kCGImageSourceThumbnailMaxPixelSize: 2048,
                    kCGImageSourceCreateThumbnailWithTransform: true
                  ] as CFDictionary),
                  let text = try? recognize(image) else { return nil }
            result = text
        }
        let bounded = String(decoding: result.utf8.prefix(32_000), as: UTF8.self)
        return try? JSONSerialization.data(withJSONObject: ["text": bounded])
    }

    private static func recognize(_ image: CGImage) throws -> String {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        try VNImageRequestHandler(cgImage: image).perform([request])
        return (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n")
    }

    private static func render(_ page: CGPDFPage) -> CGImage? {
        let bounds = page.getBoxRect(.mediaBox)
        guard bounds.width.isFinite, bounds.height.isFinite, bounds.width > 0, bounds.height > 0 else { return nil }
        let scale = 2048 / max(bounds.width, bounds.height)
        let width = max(1, Int(bounds.width * scale))
        let height = max(1, Int(bounds.height * scale))
        guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8,
                                      bytesPerRow: width * 4, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        let canvas = CGRect(x: 0, y: 0, width: width, height: height)
        context.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
        context.fill(canvas)
        context.concatenate(page.getDrawingTransform(.mediaBox, rect: canvas, rotate: 0, preserveAspectRatio: true))
        context.drawPDFPage(page)
        return context.makeImage()
    }
}
