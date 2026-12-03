//
//  NotchWindow.swift
//  Islandcast
//
//  A borderless, transparent, click-through NSPanel that positions itself
//  at the top center of the screen -- flush with the hardware notch or just
//  below the menu bar on external displays.
//

import AppKit
import SwiftUI

class NotchWindow: NSPanel {

    var shadowPadding: CGFloat = 20
    var contentWidth: CGFloat = 360
    var contentHeight: CGFloat = 140

    init() {
        super.init(
            contentRect: .zero,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )

        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        isMovableByWindowBackground = false
        ignoresMouseEvents = true
    }

    /// Show centered at the top edge of the hardware-notch display.
    func showNotch<Content: View>(content: Content) {
        level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        collectionBehavior = [.stationary, .canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]

        let totalWidth = contentWidth + shadowPadding * 2
        let totalHeight = contentHeight + shadowPadding

        if let screen = NSScreen.main {
            let x = screen.frame.origin.x + (screen.frame.width - totalWidth) / 2
            let y = screen.frame.origin.y + screen.frame.height - totalHeight
            setFrame(CGRect(x: x, y: y, width: totalWidth, height: totalHeight), display: false)
        }

        let hosting = NSHostingView(rootView:
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        )
        hosting.translatesAutoresizingMaskIntoConstraints = false
        contentView = hosting

        alphaValue = 1
        orderFront(nil)
    }

    /// Show as a top-edge floating pill aligned below the menu bar on notchless displays.
    func showPill<Content: View>(content: Content) {
        level = .floating
        collectionBehavior = [.stationary, .canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]

        let size = CGSize(width: contentWidth, height: contentHeight)
        if let screen = NSScreen.main {
            let x = screen.visibleFrame.midX - size.width / 2
            let y = screen.visibleFrame.maxY - size.height
            setFrame(CGRect(origin: CGPoint(x: x, y: y), size: size), display: false)
        }

        let hosting = NSHostingView(rootView:
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        )
        hosting.translatesAutoresizingMaskIntoConstraints = false
        contentView = hosting

        alphaValue = 1
        orderFront(nil)
    }

    /// Hide using a caller-supplied duration (from pinned shrink token, or 0 for Reduce Motion).
    func hideNotch(duration: TimeInterval, completion: (() -> Void)? = nil) {
        if duration <= 0 {
            orderOut(nil)
            completion?()
            return
        }
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = duration
            animator().alphaValue = 0
        }, completionHandler: { [weak self] in
            self?.orderOut(nil)
            completion?()
        })
    }

    /// Whether the current main screen has a hardware notch.
    static var screenHasNotch: Bool {
        guard let screen = NSScreen.main else { return false }
        return screen.safeAreaInsets.top > 0
    }
}
