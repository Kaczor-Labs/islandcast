import AppKit
import Observation
import OSLog
import QuartzCore
import SwiftUI

enum PanelLayout {
    static let width: CGFloat = 750
    static let height: CGFloat = 475
    static let searchHeight: CGFloat = 52
}

@MainActor
final class IslandPanel: NSPanel {
    var acceptsKeys = false
    var backFromPage: () -> Bool = { false }

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown, event.keyCode == 53, backFromPage() { return }
        super.sendEvent(event)
    }
    override var canBecomeKey: Bool { acceptsKeys }
    override var canBecomeMain: Bool { false }
}

// A short message on the resting pill. It outranks every activity while it shows.
struct IslandNotice {
    var text: String
    var symbol: String
    var swatch: Color?
    var progress = false
    var failure = false
    var action: (() -> Void)?
}

@MainActor
@Observable
final class IslandCanvas {
    var showsLauncher = false
    var page: IslandPage?
    var badge: String?
    var symbol: String?
    var badgeDimmed = false
    var swatch: Color?
    var progress = false
    var failure = false
    var alpha = 0.60
    var width = PanelLayout.width
    var height = PanelLayout.height
    var roundness: CGFloat = RoleTokens.launcherRadius
    var open: () -> Void = {}
    var showSearch: () -> Void = {}
    static let swatchSize: CGFloat = 10
    static let noticeWidth: CGFloat = 300

    struct Content: View {
        let state: IslandCanvas
        let launcher: Launcher
        let editor: SearchEditor
        let pushes: PushBoard
        let pages: IslandPages

        var body: some View {
            GeometryReader { available in
                let shape = RoundedRectangle(cornerRadius: state.roundness)
                InterfaceSurface(fill: state.showsLauncher ? RoleTokens.launcherSurface : RoleTokens.islandSurface,
                                 roundness: state.roundness, tint: state.alpha, interactive: !state.showsLauncher)
                    .overlay(alignment: .top) {
                        if state.showsLauncher {
                            Group {
                                if let page = state.page, page != .waiting {
                                    IslandPageView(page: page, pages: pages, back: state.showSearch)
                                } else {
                                    LauncherView(launcher: launcher, editor: editor, pushes: pushes,
                                                 waiting: state.page == .waiting, showSearch: state.showSearch)
                                }
                            }
                            .frame(width: state.width, height: state.height)
                            .offset(x: (available.size.width - state.width) / 2)
                            .frame(width: available.size.width, alignment: .leading)
                        } else {
                            Button(action: state.open) {
                                Group {
                                    if let badge = state.badge {
                                        HStack(spacing: 5) {
                                            if let symbol = state.symbol { Image(systemName: symbol) }
                                            if let swatch = state.swatch {
                                                Circle().fill(swatch).overlay { Circle().strokeBorder(.tertiary) }
                                                    .frame(width: IslandCanvas.swatchSize, height: IslandCanvas.swatchSize)
                                            }
                                            Text(badge).lineLimit(1).truncationMode(.tail)
                                            if state.progress { ProgressView().controlSize(.mini) }
                                        }
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(state.failure ? AnyShapeStyle(.red)
                                            : AnyShapeStyle(state.badgeDimmed ? .secondary : .primary))
                                    } else {
                                        Image(systemName: "magnifyingglass").font(.caption)
                                    }
                                }
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                                .padding(.horizontal, 12)
                                .contentShape(Capsule())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(state.badge ?? "Open Launcher")
                            .accessibilityIdentifier(AccessibilityID.pill)
                            .contextMenu { Button("Quit Islandcast") { NSApp.terminate(nil) } }
                        }
                    }
                    .clipShape(shape)
            }
        }
    }
}

@MainActor
final class PanelController: NSObject, NSWindowDelegate {
    enum Role: UInt16 {
        case level, alarm, archive, systemNotice, bluetooth, script, dictation, countdown, push, download, music, systemMonitor
    }

    private struct Activity {
        let label: String
        let symbol: String?
        let dimmed: Bool
        let action: () -> Void
    }

    private struct Placement: Decodable {
        struct Bounds: Decodable {
            let x: CGFloat
            let y: CGFloat
            let width: CGFloat
            let height: CGFloat
            var frame: CGRect { CGRect(x: x, y: y, width: width, height: height) }
        }
        let bounds: Bounds?
        let alpha: Double
        let role: UInt16?
    }

    private let core: NativeCore
    private let preferences: Preferences
    private let launcher: Launcher
    private let pushes: PushBoard
    private let clipboard: ClipboardMonitor
    private let pages: IslandPages
    private let canvas = IslandCanvas()
    private var surface: IslandPanel?
    private var editor: SearchEditor?
    private var savedFocus: NSRunningApplication?
    private weak var savedKeyWindow: NSWindow?
    private var display: NSScreen?
    private var resting: CGRect?
    private var expanded = false
    private var captureSharing = true
    private var transition: PanelTransition?
    private var frames: CADisplayLink?
    private var outsideClick: Any?
    private var activities: [Role: Activity] = [:]
    private var activity: Activity?
    private var activeRole: Role?
    private var notice: IslandNotice?
    private let noticeExpiry = OneShot()

    init(core: NativeCore, preferences: Preferences, launcher: Launcher, pushes: PushBoard, clipboard: ClipboardMonitor, pages: IslandPages) {
        self.core = core
        self.preferences = preferences
        self.launcher = launcher
        self.pushes = pushes
        self.clipboard = clipboard
        self.pages = pages
        super.init()
        canvas.open = { [weak self] in
            guard let self else { return }
            if let activity = self.activity { activity.action() } else { self.open() }
        }
        canvas.showSearch = { [weak self] in self?.showSearch() }
        launcher.close = { [weak self] in self?.close() }
        launcher.features?.closeLauncher = { [weak self] in self?.close() }
        launcher.features?.closeForPaste = { [weak self] in self?.close(animated: false) }
        launcher.features?.focusSearch = { [weak self] in
            Task { @MainActor in
                await Task.yield()
                guard let self, self.expanded, let editor = self.editor else { return }
                editor.wantsFocus = true
                self.surface?.makeFirstResponder(editor)
            }
        }
        launcher.features?.showLauncher = { [weak self] in
            guard let self else { return }
            if self.expanded { self.showSearch() } else { self.open() }
        }
        launcher.features?.onChange = { [weak self] in
            guard let self, self.expanded else { return }
            self.move(animated: true)
        }
        launcher.onScreenChange = { [weak self] in
            guard let self, self.expanded else { return }
            self.move(animated: true)
        }
        pushes.onBadge = { [weak self] badge in
            self?.setActivity(.push, label: badge, symbol: "bell") { [weak self] in self?.open(page: .waiting) }
        }
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(activated(_:)),
            name: NSWorkspace.didActivateApplicationNotification, object: nil)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(accessibilityChanged),
            name: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil)
    }

    private func showScriptCard(_ card: ScriptCommands.Presentation) {
        guard let title = card.title else { return }
        let label = [title, card.subtitle, card.badge].compactMap { $0 }.joined(separator: " · ")
        let symbol = switch card.tone {
        case "danger", "warning": "exclamationmark.triangle"
        case "success": "checkmark"
        default: "terminal"
        }
        setActivity(.script, label: label, symbol: symbol) { [weak self] in
            guard let self else { return }
            dismissScriptCard()
            if let url = card.action?.url {
                NSWorkspace.shared.open(url)
            } else {
                let progress = card.progress?.formatted(.percent)
                let detail = [card.subtitle, progress, card.detail].compactMap { $0 }.joined(separator: "\n")
                if !detail.isEmpty {
                    open()
                    launcher.showScriptOutput(title: title, text: detail)
                }
            }
        }
        scriptCardExpiry.schedule(after: 6) { [weak self] in self?.dismissScriptCard() }
    }

    private func dismissScriptCard() {
        scriptCardExpiry.cancel()
        setActivity(.script, label: nil) {}
    }

    func connectPages() {
        launcher.showScriptCard = { [weak self] card in self?.showScriptCard(card) }
        pages.present = { [weak self] page in self?.open(page: page) }
        launcher.runPageCommand = { [weak pages] id, query in pages?.run(id, query: query) }
        pages.alarms.onBadge = { [weak self] label in
            self?.setActivity(.alarm, label: label, symbol: "alarm") { [weak self] in self?.open(page: .alarms) }
        }
        pages.alarms.onListChange = { [weak self] in
            self?.pages.updateCommands()
            self?.checkPage()
        }
        pages.timer.onBadge = { [weak self] label, paused in
            self?.setActivity(.countdown, label: label, symbol: "timer", dimmed: paused) { [weak self] in
                self?.pages.timer.update("acknowledge")
                self?.open(page: .timer)
            }
            self?.pages.updateCommands()
        }
        pages.music.onBadge = { [weak self] label in
            self?.setActivity(.music, label: label, symbol: "music.note") { [weak self] in self?.open(page: .music) }
        }
        pages.monitor.onBadge = { [weak self] label, symbol in
            self?.setActivity(.systemMonitor, label: label, symbol: symbol) { [weak self] in self?.open(page: .monitor) }
        }
        pages.notices.onBadge = { [weak self] label, symbol in
            self?.setActivity(.systemNotice, label: label, symbol: symbol) { [weak self] in self?.pages.notices.dismiss() }
        }
        pages.day.onConfiguration = { [weak self] in
            self?.pages.updateCommands()
            self?.checkPage()
        }
    }

    private func checkPage() {
        if expanded, let page = canvas.page, !pages.canOpen(page) { showSearch() }
    }

    func preferencesChanged() {
        checkPage()
        if !pages.monitorEnabled { activities[.systemMonitor] = nil }
        place()
    }

    private let scriptCardExpiry = OneShot()

    func setActivity(_ role: Role, label: String?, symbol: String? = nil, dimmed: Bool = false, action: @escaping () -> Void) {
        let previous = activities[role]
        guard label != nil || previous != nil else { return }
        activities[role] = label.map { Activity(label: $0, symbol: symbol, dimmed: dimmed, action: action) }
        guard previous?.label != label || previous?.symbol != symbol || previous?.dimmed != label.map({ _ in dimmed }) else { return }
        place()
    }

    func place() {
        defer { updateCountdownVisibility() }
        let screens = NSScreen.screens
        let displays: [[String: Any]] = screens.compactMap { screen in
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { return nil }
            let frame = screen.frame
            return ["frame": ["x": frame.minX, "y": frame.minY, "width": frame.width, "height": frame.height],
                    "menu_bar_height": frame.maxY - screen.visibleFrame.maxY,
                    "built_in": CGDisplayIsBuiltin(number.uint32Value) != 0 ? 1 : 0]
        }
        let active = activities.keys.reduce(UInt16(0)) { $0 | 1 << $1.rawValue }
        let placement: Placement? = core.update([
            "kind": "placement", "displays": displays, "appearance": preferences.appearance, "active": active
        ])
        if placement == nil {
            Logger(subsystem: "com.kaczor-labs.islandcast", category: "Island")
                .error("Hiding the pill after a placement error")
        }
        guard let placement, var frame = placement.bounds?.frame,
              let screen = screens.first(where: { $0.frame.contains(CGPoint(x: frame.midX, y: frame.midY)) }) else {
            resting = nil
            close(restoreFocus: true)
            stopFrames()
            finishClosing()
            surface?.orderOut(nil)
            return
        }
        display = screen
        activity = placement.role.flatMap(Role.init(rawValue:)).flatMap { activities[$0] }
        activeRole = placement.role.flatMap(Role.init(rawValue:))
        if let notice {
            activity = Activity(label: notice.text, symbol: notice.symbol, dimmed: false) { [weak self] in
                self?.showNotice(nil)
                notice.action?()
            }
            activeRole = nil
        }
        canvas.badge = activity?.label
        canvas.symbol = activity?.symbol
        canvas.badgeDimmed = activity?.dimmed ?? false
        canvas.swatch = notice?.swatch
        canvas.progress = notice?.progress ?? false
        canvas.failure = notice?.failure ?? false
        canvas.alpha = placement.alpha
        if let badge = canvas.badge {
            let font = NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)
            var width = (badge as NSString).size(withAttributes: [.font: font]).width + (canvas.symbol == nil ? 30 : 48)
            if canvas.swatch != nil { width += IslandCanvas.swatchSize + 5 }
            if canvas.progress { width += 21 }
            if notice != nil { width = min(width, IslandCanvas.noticeWidth) }
            frame = frame.insetBy(dx: -(min(screen.visibleFrame.width, max(width, frame.width)) - frame.width) / 2, dy: 0)
        }
        resting = frame
        let panel = surface ?? makePanel()
        applySharing(to: panel)
        panel.ignoresMouseEvents = !expanded && restsClickThrough
        if expanded || canvas.showsLauncher {
            move(animated: transition != nil)
        } else {
            setFrame(frame)
        }
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    // A notice without an action lets clicks through, as the idle pill does.
    private var restsClickThrough: Bool { notice.map { $0.action == nil } ?? (activity == nil) }

    // Shows a notice until it is replaced; one that is not progress leaves after three seconds.
    // Returns false when the display arrangement has no pill to show it on. VoiceOver hears it either way,
    // except a failure without a pill, which the caller shows as an alert.
    @discardableResult
    func showNotice(_ next: IslandNotice?) -> Bool {
        noticeExpiry.cancel()
        notice = next
        if let next, !next.progress {
            noticeExpiry.schedule(after: 3) { [weak self] in self?.showNotice(nil) }
        }
        place()
        guard let next else { return true }
        if resting != nil || !next.failure {
            NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested, userInfo: [
                .announcement: next.text, .priority: NSAccessibilityPriorityLevel.high.rawValue
            ])
        }
        return resting != nil
    }

    // Ends a progress notice and leaves a later notice in place.
    func endProgress() {
        if notice?.progress == true { showNotice(nil) }
    }

    func setCaptureSharing(_ share: Bool) {
        captureSharing = share
        if let surface { applySharing(to: surface) }
    }

    private func applySharing(to window: NSWindow) {
        window.sharingType = preferences.showsInCaptures && captureSharing ? .readOnly : .none
    }

    func toggle() {
        if expanded { close() } else { open() }
    }

    var isMoving: Bool { frames != nil }

    func open(page: IslandPage? = nil) {
        if let page, !pages.canOpen(page) { return }
        if expanded {
            if let page { showPage(page) }
            return
        }
        guard resting != nil, let surface else { return }
        savedFocus = NSWorkspace.shared.frontmostApplication
        if let keyWindow = NSApp.keyWindow, keyWindow !== surface { savedKeyWindow = keyWindow }
        if launcher.features?.preservesActionOnOpen != true {
            launcher.features?.remember(savedFocus, window: savedKeyWindow)
        }
        expanded = true
        canvas.page = page
        canvas.showsLauncher = true
        launcher.opened()
        launcher.refreshApplications()
        clipboard.launcherOpened()
        pages.select(page)
        pages.notices.sample()
        updateCountdownVisibility()
        surface.ignoresMouseEvents = false
        surface.acceptsKeys = true
        surface.makeKeyAndOrderFront(nil)
        if let editor {
            editor.wantsFocus = page == nil
            if page == nil { surface.makeFirstResponder(editor) }
        }
        move(animated: true)
        outsideClick = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] _ in
            DispatchQueue.main.async { self?.close(restoreFocus: false) }
        }
    }

    func close(restoreFocus: Bool = true, animated: Bool = true) {
        guard expanded else { return }
        expanded = false
        pages.select(nil)
        updateCountdownVisibility()
        if let outsideClick { NSEvent.removeMonitor(outsideClick) }
        outsideClick = nil
        launcher.closed()
        let previous = savedFocus
        let previousWindow = savedKeyWindow
        savedFocus = nil
        savedKeyWindow = nil
        surface?.ignoresMouseEvents = restsClickThrough
        surface?.acceptsKeys = false
        editor?.wantsFocus = false
        editor?.discardComposition()
        surface?.makeFirstResponder(nil)
        if surface?.isKeyWindow == true { surface?.resignKey() }
        Self.restoreFocus(
            requested: restoreFocus, previousPID: previous?.processIdentifier,
            previousTerminated: previous?.isTerminated ?? false,
            frontmostPID: NSWorkspace.shared.frontmostApplication?.processIdentifier,
            islandPID: ProcessInfo.processInfo.processIdentifier,
            savedWindowVisible: previousWindow?.isVisible == true,
            activate: { previous?.activate() },
            makeKey: { previousWindow?.makeKey() }
        )
        move(animated: animated)
    }

    static func restoreFocus(
        requested: Bool, previousPID: pid_t?, previousTerminated: Bool,
        frontmostPID: pid_t?, islandPID: pid_t, savedWindowVisible: Bool,
        activate: () -> Void, makeKey: () -> Void
    ) {
        guard requested, let previousPID, !previousTerminated, frontmostPID == islandPID else { return }
        if previousPID != islandPID {
            activate()
        } else if savedWindowVisible {
            makeKey()
        }
    }

    func windowDidResignKey(_ notification: Notification) {
        close(restoreFocus: false)
    }

    @objc private func activated(_ notice: Notification) {
        guard let app = notice.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
              app.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return }
        close(restoreFocus: false)
    }

    @objc private func accessibilityChanged() { move(animated: false) }

    private func showSearch() {
        pages.select(nil)
        canvas.page = nil
        updateCountdownVisibility()
        if let editor {
            editor.wantsFocus = true
            surface?.makeFirstResponder(editor)
        }
        move(animated: true)
    }

    private func showPage(_ page: IslandPage) {
        canvas.page = page
        pages.select(page)
        editor?.wantsFocus = false
        editor?.discardComposition()
        surface?.makeFirstResponder(nil)
        updateCountdownVisibility()
        move(animated: true)
    }

    private func updateCountdownVisibility() {
        pages.timer.setShown((expanded && canvas.page == .timer) ||
            (!canvas.showsLauncher && resting != nil && activeRole == .countdown))
    }

    func makePanel() -> IslandPanel {
        let window = IslandPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        window.isOpaque = false
        window.backgroundColor = .clear
        window.level = .statusBar
        window.hidesOnDeactivate = false
        window.ignoresMouseEvents = true
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
        window.appearance = NSAppearance(named: .darkAqua)
        window.delegate = self
        window.backFromPage = { [weak self] in
            guard let self, self.expanded, self.canvas.page != nil else { return false }
            self.showSearch()
            return true
        }
        let editor = SearchEditor()
        editor.drawsBackground = false
        editor.font = .systemFont(ofSize: NSFont.systemFontSize)
        editor.textColor = InterfaceDesign.editorInk
        editor.insertionPointColor = InterfaceDesign.editorCaret
        editor.isRichText = false
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isAutomaticDashSubstitutionEnabled = false
        editor.isAutomaticTextReplacementEnabled = false
        editor.setAccessibilityLabel("Search")
        editor.setAccessibilityIdentifier(AccessibilityID.search)
        editor.textContainer?.maximumNumberOfLines = 1
        editor.textContainer?.lineBreakMode = .byClipping
        editor.onQuery = { [weak self] query in
            guard let self else { return }
            self.launcher.query(query)
        }
        editor.onCommand = { [weak self] selector, flags in
            guard let self else { return false }
            let keys = ["moveUp:": "up", "moveDown:": "down", "moveLeft:": "left", "moveRight:": "right",
                        "cancelOperation:": "escape", "insertNewline:": "return", "insertTab:": "tab"]
            guard let key = keys[NSStringFromSelector(selector)] else { return false }
            let handled = self.launcher.key(key, flags)
            return handled || key == "return"
        }
        editor.onShortcut = { [weak self] event in
            guard let self, let key = event.charactersIgnoringModifiers, !key.isEmpty,
                  !event.modifierFlags.intersection([.command, .control]).isEmpty else { return false }
            let handled = self.launcher.key(key, event.modifierFlags)
            return handled
        }
        self.editor = editor
        window.contentView = NSHostingView(rootView: IslandCanvas.Content(state: canvas, launcher: launcher, editor: editor, pushes: pushes, pages: pages))
        surface = window
        return window
    }

    private func move(animated: Bool) {
        guard let resting, let display, let surface else { return }
        let size = CGSize(width: min(PanelLayout.width, display.visibleFrame.width),
                          height: min(PanelLayout.height, resting.maxY - display.visibleFrame.minY))
        let full = launcher.features?.active == true || launcher.scriptOutput != nil || canvas.page != nil || !launcher.screen.compact || launcher.prompt != nil || launcher.error != nil
        let height = full ? size.height : PanelLayout.searchHeight
        if expanded {
            canvas.width = size.width
            canvas.height = height
        }
        let open = CGRect(x: resting.midX - size.width / 2, y: resting.maxY - height, width: size.width, height: height)
        let destination = expanded ? open : resting
        let time = CACurrentMediaTime()
        let current = transition?.frame(at: time) ?? surface.frame
        let movement = PanelTransition.forMovement(
            from: current, to: destination, at: time, expanded: expanded, animated: animated,
            showsAnimations: preferences.animations,
            reduceMotion: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        )
        if movement != nil, transition?.destination == destination { return }
        stopFrames()
        guard let movement else {
            setFrame(destination)
            if !expanded { finishClosing() }
            return
        }
        transition = movement
        let link = display.displayLink(target: self, selector: #selector(drawFrame))
        frames = link
        link.add(to: .main, forMode: .common)
    }

    @objc private func drawFrame() {
        guard let transition else { return }
        let time = CACurrentMediaTime()
        setFrame(transition.frame(at: time))
        if transition.finished(at: time) {
            stopFrames()
            if !expanded { finishClosing() }
        }
    }

    private func finishClosing() {
        canvas.showsLauncher = false
        canvas.page = nil
        if let resting { setFrame(resting) }
        updateCountdownVisibility()
    }

    private func setFrame(_ frame: CGRect) {
        let base = resting?.height ?? frame.height
        let progress = min(1, max(0, (frame.height - base) / (PanelLayout.searchHeight - base)))
        canvas.roundness = base / 2 + (RoleTokens.launcherRadius - base / 2) * progress
        surface?.setFrame(frame, display: true)
    }

    private func stopFrames() {
        frames?.invalidate()
        frames = nil
        transition = nil
    }
}
