import AppKit
import ImageIO

@MainActor
enum HostPasteboard {
    static let marker = NSPasteboard.PasteboardType("com.islandcast.clipboard.internal")
    private static let urlTitle = NSPasteboard.PasteboardType("public.url-name")
    private static let privateTypes = Set([marker.rawValue, "org.nspasteboard.ConcealedType",
                                           "org.nspasteboard.TransientType", "com.apple.is-sensitive"])
    private static let promiseTypes = Set(["com.apple.pasteboard.promised-file-url", "com.apple.NSFilePromiseItemMetaData"])
    nonisolated private static let maxBytes = 32_000_000

    static func text(_ board: NSPasteboard = .general) -> String? {
        guard !(board.types ?? []).contains(where: { privateTypes.contains($0.rawValue) && $0 != marker }) else { return nil }
        return board.string(forType: .string)
    }

    static func snapshot(version: Int, board: NSPasteboard = .general) -> (packet: [String: Any], imageBoard: String?)? {
        guard board.changeCount == version else { return nil }
        let types = Set((board.types ?? []).map(\.rawValue))
        let isPrivate = !types.isDisjoint(with: privateTypes) || !types.isDisjoint(with: promiseTypes)
        var packet: [String: Any] = ["version": version, "private": isPrivate]
        packet["source"] = NSWorkspace.shared.frontmostApplication?.bundleIdentifier
        guard !isPrivate else { return (packet, nil) }
        var remaining = 20_000
        let items = board.pasteboardItems ?? []
        packet["items"] = items.prefix(100).map { item in
            item.types.prefix(24).map { type -> [String: Any] in
                var flavor: [String: Any] = ["name": type.rawValue]
                if [NSPasteboard.PasteboardType.string, .URL, .fileURL, urlTitle].contains(type),
                   let text = item.string(forType: type), text.utf8.count <= remaining {
                    remaining -= text.utf8.count
                    flavor["text"] = text
                }
                return flavor
            }
        }
        let hasImage = items.count == 1 && remaining > 0 &&
            !types.contains(NSPasteboard.PasteboardType.fileURL.rawValue) &&
            (types.contains(NSPasteboard.PasteboardType.png.rawValue) ||
             types.contains(NSPasteboard.PasteboardType.tiff.rawValue))
        guard board.changeCount == version else { return nil }
        return (packet, hasImage ? board.name.rawValue : nil)
    }

    nonisolated static func imageData(version: Int, boardName: String) -> Data? {
        let board = NSPasteboard(name: .init(boardName))
        guard board.changeCount == version,
              let data = board.data(forType: .png) ?? board.data(forType: .tiff),
              board.changeCount == version, data.count <= maxBytes else { return nil }
        return data
    }

    nonisolated static func stagePNG(_ data: Data) -> URL? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceThumbnailMaxPixelSize: 4096,
                kCGImageSourceCreateThumbnailWithTransform: true
              ] as CFDictionary) else { return nil }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let path = directory.appendingPathComponent("clipboard.png")
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false,
                                                    attributes: [.posixPermissions: 0o700])
            if let destination = CGImageDestinationCreateWithURL(path as CFURL, "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(destination, image, nil)
                if CGImageDestinationFinalize(destination) { return path }
            }
        } catch {}
        try? FileManager.default.removeItem(at: directory)
        return nil
    }

    static func write(_ value: [String: Any], ifVersion version: Int, board: NSPasteboard = .general) -> Int? {
        let item = NSPasteboardItem()
        if let text = value["text"] as? String {
            item.setString(text, forType: .string)
            if value["url"] as? Bool == true { item.setString(text, forType: .URL) }
            if let title = value["title"] as? String { item.setString(title, forType: urlTitle) }
        } else if let file = value["file"] as? String {
            item.setString(URL(fileURLWithPath: file).absoluteString, forType: .fileURL)
        } else if let image = value["image"] as? String,
                  let bytes = try? Data(contentsOf: URL(fileURLWithPath: image), options: .mappedIfSafe) {
            item.setData(bytes, forType: .png)
        } else {
            return nil
        }
        if value["internal"] as? Bool == true { item.setData(Data(), forType: marker) }
        guard board.changeCount == version else { return nil }
        board.clearContents()
        return board.writeObjects([item]) ? board.changeCount : nil
    }
}
