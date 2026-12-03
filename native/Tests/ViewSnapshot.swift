import AppKit
import SwiftUI

// Renders a real view offscreen into a 2x PNG, so a surface can be looked at without putting it on a screen.
// The window is never ordered in: no display, key state or wallpaper reaches the picture, and the same
// input gives the same bytes. The view is drawn as in the active window. Glass samples what lies behind a
// window and has no pixels offscreen, so the view draws the solid surface it shows under Reduce Transparency.
@MainActor
enum ViewSnapshot {
    static let scale = 2

    enum Failure: Error, Equatable {
        case closedFolder(String)
        case noImage
    }

    // Reports the capture scale as its own, so layers rasterise at 2x on a 1x display too.
    private final class Window: NSWindow {
        override var backingScaleFactor: CGFloat { CGFloat(ViewSnapshot.scale) }
    }

    static func png(of view: some View, size: CGSize) throws -> Data {
        let host = NSHostingView(rootView: view
            .frame(width: size.width, height: size.height)
            .environment(\._accessibilityReduceTransparency, true)
            .environment(\.controlActiveState, .key)
            .transaction { $0.disablesAnimations = true })
        host.sizingOptions = []
        let window = Window(contentRect: CGRect(origin: .zero, size: size), styleMask: .borderless,
                            backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.appearance = NSAppearance(named: .darkAqua)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        guard let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(size.width) * scale, pixelsHigh: Int(size.height) * scale,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0) else { throw Failure.noImage }
        bitmap.size = size
        host.cacheDisplay(in: host.bounds, to: bitmap)
        guard let data = bitmap.representation(using: .png, properties: [:]) else { throw Failure.noImage }
        return data
    }

    // A capture never lands in the checkout, and never in a personal folder, where the write would also
    // raise a privacy prompt.
    static func refuses(_ folder: URL) -> Bool {
        let checkout = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent()
        let personal = [FileManager.SearchPathDirectory.desktopDirectory, .documentDirectory, .downloadsDirectory]
            .flatMap { FileManager.default.urls(for: $0, in: .userDomainMask) }
        let target = folder.resolvingSymlinksInPath().path
        return ([checkout] + personal).map { $0.resolvingSymlinksInPath().path }
            .contains { target == $0 || target.hasPrefix($0 + "/") }
    }

    // Writes `<name>.png` into `folder`, a scratch folder the caller owns.
    @discardableResult
    static func write(_ view: some View, size: CGSize, named name: String, in folder: URL) throws -> URL {
        guard !refuses(folder) else { throw Failure.closedFolder(folder.path) }
        let data = try png(of: view, size: size)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent(name + ".png")
        try data.write(to: file)
        return file
    }
}
