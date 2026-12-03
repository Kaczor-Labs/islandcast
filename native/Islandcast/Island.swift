import AppKit

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private let core = NativeCore()
    private lazy var system = SystemAdapters(core: core)
    private lazy var preferences = Preferences()
    private lazy var launcher = Launcher(core: core, preferences: preferences)
    private lazy var clipboard = ClipboardMonitor(core: core)
    private lazy var pushes = PushBoard(core: core)
    private lazy var panel = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes, clipboard: clipboard)
    private lazy var hotKey = LauncherHotKey(core: core, preferences: preferences) { [weak self] in self?.panel.toggle() }
    private lazy var settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey)

    private var capture: CaptureHost?
    private var captureItem: NSStatusItem?

    private func startCapture() {
        let capture = CaptureHost(directory: URL.applicationSupportDirectory.appending(path: "Islandcast", directoryHint: .isDirectory))
        capture.onSharing = { [weak self] share in self?.panel.setCaptureSharing(share) }
        self.capture = capture
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        item.button?.title = "Capture"
        let menu = NSMenu()
        menu.autoenablesItems = false
        menu.delegate = capture
        item.menu = menu
        captureItem = item
        capture.prepare()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard core.open() else {
            writeError("Islandcast could not open its core")
            NSApp.terminate(nil)
            return
        }
        system.start()
        system.summonLauncher = { [weak self] in self?.panel.toggle() }
        system.reportProblem = { [weak self] message in self?.launcher.error = message }
        launcher.willOpen = { [weak self] in self?.system.launcherOpening() }
        launcher.runWindowAction = { [weak self] id in self?.system.runWindow(id) }
        launcher.runNoiseControl = { [weak self] id in self?.system.runNoiseControl(id) }
        launcher.runVolume = { [weak self] id, finish in self?.system.runVolume(id, finish: finish) ?? false }
        hotKey.onChange = { [weak self] chord, recording in self?.system.launcherShortcut(chord, recording: recording) }
        launcher.load()
        launcher.showSettings = { [weak self] about in
            guard let self else { return }
            self.panel.close()
            self.settings.show(about: about)
        }
        preferences.onChange = { [weak self] in
            guard let self else { return }
            self.launcher.load()
            self.panel.place()
            self.settings.update()
        }
        panel.place()
        hotKey.start()
        clipboard.start()
        pushes.start()
        startCapture()
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard core.handle != nil else { return }
        capture?.shutdown()
        pushes.stop()
        clipboard.stop()
        hotKey.stop()
        system.stop()
        core.close()
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        if core.handle != nil { system.refreshPermissions() }
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        if core.handle != nil { panel.place() }
    }
}
