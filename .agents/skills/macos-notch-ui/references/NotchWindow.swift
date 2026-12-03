//
//  NotchWindow.swift
//  Islandcast
//
//  Reference borderless, transparent, non-activating NSPanel positioned at the top center
//  of a display with interruptible generation-guarded show/hide transitions.
//

import AppKit
import SwiftUI

class NotchWindow: NSPanel {

    var shadowPadding: CGFloat = 20
    var contentWidth: CGFloat = 360
    var contentHeight: CGFloat = 140
    private var transitionGeneration: UInt64 = 0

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

    /// Show flush at the top center of a hardware-notch display for `NotchShape` overlay mode.
    func showNotch<Content: View>(content: Content) {
        transitionGeneration &+= 1
        level = NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
        collectionBehavior = [.stationary, .canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]

        let totalWidth = contentWidth + shadowPadding * 2
        let totalHeight = contentHeight + shadowPadding

        if let screen = NSScreen.main {
            let x = floor(screen.frame.origin.x + (screen.frame.width - totalWidth) / 2)
            let y = screen.frame.maxY - totalHeight
            setFrame(CGRect(x: x, y: y, width: totalWidth, height: totalHeight), display: false)
        }

        let hosting = NSHostingView(rootView:
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        )
        hosting.translatesAutoresizingMaskIntoConstraints = false
        contentView = hosting

        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0
            animator().alphaValue = 1
        }
        alphaValue = 1
        orderFront(nil)
    }

    /// Show as a top-edge pill whose bottom edge meets the menu bar's bottom edge (`pill_frame_with`).
    func showPill<Content: View>(content: Content) {
        transitionGeneration &+= 1
        level = .statusBar
        collectionBehavior = [.stationary, .canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]

        let size = CGSize(width: contentWidth, height: contentHeight)
        if let screen = NSScreen.main {
            let menuBarHeight = max(0, screen.frame.maxY - screen.visibleFrame.maxY)
            let topGap = floor(max(0, menuBarHeight - size.height))
            let x = floor(screen.frame.origin.x + (screen.frame.width - size.width) / 2)
            let y = screen.frame.maxY - topGap - size.height
            setFrame(CGRect(origin: CGPoint(x: x, y: y), size: size), display: false)
        }

        let hosting = NSHostingView(rootView:
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        )
        hosting.translatesAutoresizingMaskIntoConstraints = false
        contentView = hosting

        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0
            animator().alphaValue = 1
        }
        alphaValue = 1
        orderFront(nil)
    }

    /// Hide using a caller-supplied duration (0 for Reduce Motion). Cancelled hides skip `orderOut` and `completion`.
    func hideNotch(duration: TimeInterval, completion: (() -> Void)? = nil) {
        transitionGeneration &+= 1
        let generation = transitionGeneration
        if duration <= 0 {
            orderOut(nil)
            completion?()
            return
        }
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = duration
            animator().alphaValue = 0
        }, completionHandler: { [weak self] in
            guard let self, self.transitionGeneration == generation else { return }
            self.orderOut(nil)
            completion?()
        })
    }

    /// Whether the current main screen has a hardware notch.
    static var screenHasNotch: Bool {
        guard let screen = NSScreen.main else { return false }
        return screen.safeAreaInsets.top > 0
    }
}
