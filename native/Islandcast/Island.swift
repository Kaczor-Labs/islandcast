import AppKit
import CIslandcast
import OSLog
import SwiftUI

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private var panel: NSPanel?
    private var core: OpaquePointer?
    private var capture: CaptureHost?
    private var captureItem: NSStatusItem?

    func applicationDidFinishLaunching(_ notification: Notification) {
        var version: UInt32 = 0
        guard ic_abi_version(&version) == IC_OK, version == IC_ABI_VERSION else {
            writeError("Islandcast could not load its core")
            NSApp.terminate(nil)
            return
        }
        let dataRoot = homePath("Library/Application Support/Islandcast") ?? []
        let opened = dataRoot.withUnsafeBufferPointer {
            ic_core_open($0.baseAddress, UInt32($0.count), &core)
        }
        guard opened == IC_OK else {
            writeError("Islandcast could not open its core")
            NSApp.terminate(nil)
            return
        }
        let capture = CaptureHost(directory: FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Islandcast", isDirectory: true))
        capture.onSharing = { [weak self] share in self?.panel?.sharingType = share ? .readOnly : .none }
        self.capture = capture
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.title = "Capture"
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = capture
        item.menu = menu
        captureItem = item
        applicationDidChangeScreenParameters(notification)
        capture.prepare()
    }

    func applicationWillTerminate(_ notification: Notification) {
        capture?.shutdown()
        if let core {
            _ = ic_core_close(core)
            self.core = nil
        }
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        let displays = NSScreen.screens.compactMap { screen -> ic_display? in
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else {
                return nil
            }
            let frame = screen.frame
            return ic_display(
                frame: ic_rect(x: frame.origin.x, y: frame.origin.y, width: frame.width, height: frame.height),
                menu_bar_height: frame.maxY - screen.visibleFrame.maxY,
                built_in: CGDisplayIsBuiltin(number.uint32Value) != 0 ? 1 : 0
            )
        }
        var frame = ic_rect()
        var visible: UInt8 = 0
        let status = displays.withUnsafeBufferPointer {
            ic_pill_frame($0.baseAddress, UInt32($0.count), &frame, &visible)
        }
        guard status == IC_OK, visible == 1 else {
            if status != IC_OK {
                Logger(subsystem: "com.kaczor-labs.islandcast", category: "Island")
                    .error("Hiding the pill after a placement error (status \(status, privacy: .public))")
            }
            panel?.orderOut(nil)
            return
        }
        let bounds = NSRect(x: frame.x, y: frame.y, width: frame.width, height: frame.height)
        let window = panel ?? Self.makePanel()
        panel = window
        window.setFrame(bounds, display: true)
        window.orderFrontRegardless()
    }

    private static func makePanel() -> NSPanel {
        let window = NSPanel(
            contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: true
        )
        window.isOpaque = false
        window.backgroundColor = .clear
        window.level = .statusBar
        window.hidesOnDeactivate = false
        window.ignoresMouseEvents = true
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        window.appearance = NSAppearance(named: .darkAqua)
        window.contentView = NSHostingView(rootView: RestingPill())
        return window
    }
}

private struct RestingPill: View {
    var body: some View {
        Group {
            if #available(macOS 26, *) {
                Color.clear.glassEffect(.regular, in: .capsule)
            } else {
                Capsule().fill(RoleTokens.islandSurface)
            }
        }
    }
}
