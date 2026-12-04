// Ported from the reference app, Screenshots/UI/ScreenshotSelectionSurface.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// Via Islandcast's former crates/ui/src/capture/selector.rs.
// AGPL-3.0-or-later.

import AppKit

enum CaptureSelection {
    case still(CaptureFrame)
    case area(CGDirectDisplayID, CGRect)
    case window(CGWindowID)
    case display(CGDirectDisplayID)
}

@MainActor
final class CaptureSelector {
    enum Mode { case still, area, window }

    private let mode: Mode
    private let displays: [CaptureDisplay]
    private let windows: [CaptureWindow]
    private var finish: ((CaptureSelection?) -> Void)?
    private(set) var panels: [NSPanel]
    private var completed = false
    private var drag: (display: CaptureDisplay, start: CGPoint)?
    private var error: String?

    init(mode: Mode, displays: [CaptureDisplay], windows: [CaptureWindow],
         panels: [NSPanel] = [],
         finish: ((CaptureSelection?) -> Void)? = nil) {
        self.mode = mode
        self.displays = displays
        self.windows = windows
        self.panels = panels
        self.finish = finish
    }

    func waitForChoice(show: (CaptureSelector) -> Void) async -> CaptureSelection? {
        await withCheckedContinuation { continuation in
            finish = { continuation.resume(returning: $0) }
            if Task.isCancelled {
                choose(nil)
            } else {
                show(self)
            }
        }
    }

    func show() {
        for display in displays {
            guard let screen = NSScreen.screens.first(where: { screen in
                (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value == display.id
            }) else { continue }
            let panel = SelectionPanel(contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel],
                                       backing: .buffered, defer: false)
            panel.backgroundColor = .clear
            panel.isOpaque = false
            panel.hasShadow = false
            panel.level = .screenSaver
            panel.sharingType = .none
            panel.hidesOnDeactivate = false
            panel.acceptsMouseMovedEvents = true
            panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
            let view = SelectionView(display: display, owner: self)
            panel.contentView = view
            panel.initialFirstResponder = view
            panel.orderFrontRegardless()
            panels.append(panel)
        }
        guard let key = panels.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? panels.first else {
            choose(nil)
            return
        }
        key.makeKey()
        move(CGEvent(source: nil)?.location ?? .zero)
    }

    private func close() {
        for panel in panels { panel.orderOut(nil) }
        panels.removeAll()
    }

    fileprivate func begin(_ display: CaptureDisplay, at point: CGPoint) {
        drag = (display, point)
        move(point)
    }

    fileprivate func move(_ point: CGPoint) {
        var highlight = mode == .area ? nil : window(at: point)?.frame
        if let drag, mode != .window,
           (try? drag.display.crop(from: drag.start, to: point)) != nil {
            highlight = rectangle(between: drag.start, and: point).intersection(drag.display.frame)
        }
        for panel in panels {
            (panel.contentView as? SelectionView)?.update(highlight: highlight, error: error)
        }
    }

    fileprivate func end(_ point: CGPoint) {
        guard let drag else { return }
        self.drag = nil
        do {
            if mode != .window, let crop = try drag.display.crop(from: drag.start, to: point) {
                if mode == .still, let still = drag.display.still {
                    choose(.still(try still.cropped(to: crop)))
                } else if mode == .area {
                    choose(.area(drag.display.id,
                                 rectangle(between: drag.start, and: point).intersection(drag.display.frame)))
                }
                return
            }
            if mode != .area, let window = window(at: point) {
                if mode == .window {
                    choose(.window(window.id))
                } else {
                    guard let still = window.still else { throw CaptureFailure.windowUnavailable }
                    choose(.still(still))
                }
            } else if mode == .still, let still = drag.display.still {
                choose(.still(still))
            }
        } catch {
            self.error = error.localizedDescription
            move(point)
        }
    }

    fileprivate func keyboardDisplay(_ pointer: CGPoint) {
        guard let display = displays.first(where: { $0.frame.contains(pointer) }) ?? displays.first else { return }
        if mode == .still, let still = display.still {
            choose(.still(still))
        } else if mode == .area {
            choose(.display(display.id))
        }
    }

    func choose(_ selection: CaptureSelection?) {
        guard !completed else { return }
        completed = true
        close()
        finish?(selection)
        finish = nil
    }

    private func window(at pointer: CGPoint) -> CaptureWindow? {
        windows.first { $0.frame.contains(pointer) }
    }

    private func rectangle(between start: CGPoint, and end: CGPoint) -> CGRect {
        CGRect(x: min(start.x, end.x), y: min(start.y, end.y),
               width: abs(start.x - end.x), height: abs(start.y - end.y))
    }
}

private final class SelectionPanel: NSPanel {
    override var canBecomeKey: Bool { true }
}

private final class SelectionView: NSView {
    private let display: CaptureDisplay
    private weak var owner: CaptureSelector?
    private let image: NSImage?
    private let help: NSTextField = {
        let field = NSTextField(labelWithString: "")
        field.font = .preferredFont(forTextStyle: .callout)
        field.textColor = CaptureTokens.selectionText
        field.backgroundColor = CaptureTokens.selectionLabel
        field.drawsBackground = true
        field.isHidden = true
        return field
    }()
    private var highlight: CGRect?

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }

    init(display: CaptureDisplay, owner: CaptureSelector) {
        self.display = display
        self.owner = owner
        image = display.still.map { NSImage(cgImage: $0.image, size: display.frame.size) }
        super.init(frame: CGRect(origin: .zero, size: display.frame.size))
        addSubview(help)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: .crosshair)
    }

    override func draw(_ dirtyRect: NSRect) {
        image?.draw(in: bounds, from: .zero, operation: .copy, fraction: 1, respectFlipped: true, hints: nil)
        let shade = NSBezierPath(rect: bounds)
        shade.windingRule = .evenOdd
        if let highlight, !highlight.isNull, !highlight.isEmpty { shade.appendRect(highlight) }
        CaptureTokens.selectionShade.setFill()
        shade.fill()
        if let highlight, !highlight.isNull, !highlight.isEmpty {
            CaptureTokens.selectionBorder.setStroke()
            NSBezierPath(rect: highlight).stroke()
        }
    }

    func update(highlight: CGRect?, error: String?) {
        self.highlight = highlight.map {
            $0.intersection(display.frame).offsetBy(dx: -display.frame.minX, dy: -display.frame.minY)
        }
        help.isHidden = error == nil
        if let error {
            help.stringValue = error
            help.sizeToFit()
            help.frame.origin = CGPoint(x: (bounds.width - help.frame.width) / 2, y: CaptureTokens.padding)
        }
        needsDisplay = true
    }

    override func mouseMoved(with event: NSEvent) { owner?.move(point(event)) }
    override func mouseDown(with event: NSEvent) { owner?.begin(display, at: point(event)) }
    override func mouseDragged(with event: NSEvent) { owner?.move(point(event)) }
    override func mouseUp(with event: NSEvent) { owner?.end(point(event)) }
    override func rightMouseDown(with event: NSEvent) { owner?.choose(nil) }

    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 53: owner?.choose(nil)
        case 36, 49, 76: owner?.keyboardDisplay(CGEvent(source: nil)?.location ?? .zero)
        default: super.keyDown(with: event)
        }
    }

    private func point(_ event: NSEvent) -> CGPoint {
        let local = convert(event.locationInWindow, from: nil)
        return CGPoint(x: display.frame.minX + local.x, y: display.frame.minY + local.y)
    }
}
