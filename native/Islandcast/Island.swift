import AppKit
import CIslandcast

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private var speech: OpaquePointer?
    private let core = NativeCore()
    private lazy var system = SystemAdapters(core: core)
    private lazy var preferences = Preferences()
    private lazy var launcher = Launcher(core: core, preferences: preferences)
    private lazy var clipboard = ClipboardMonitor(core: core)
    private lazy var pushes = PushBoard(core: core)
    private lazy var pages = IslandPages(core: core, preferences: preferences, launcher: launcher)
    private lazy var panel = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes, clipboard: clipboard, pages: pages)
    private lazy var hotKey = LauncherHotKey(core: core, preferences: preferences) { [weak self] in self?.panel.toggle() }
    private lazy var settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey, pages: pages)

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
        let dataRoot = homePath("Library/Application Support/Islandcast") ?? []
        if let modelRoot = homePath("Library/Caches/Islandcast/Speech") {
            let status = dataRoot.withUnsafeBufferPointer { data in
                modelRoot.withUnsafeBufferPointer { model in
                    ic_speech_open(data.baseAddress, UInt32(data.count),
                                   model.baseAddress, UInt32(model.count), &speech)
                }
            }
            if status != IC_OK { writeError("Islandcast could not open speech services") }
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
        panel.connectPages()
        launcher.showSettings = { [weak self] about in
            guard let self else { return }
            self.panel.close()
            self.settings.show(about: about)
        }
        preferences.onChange = { [weak self] in
            guard let self else { return }
            self.launcher.load()
            self.pages.configure()
            self.panel.preferencesChanged()
            self.settings.update()
        }
        panel.place()
        hotKey.start()
        clipboard.start()
        pushes.start()
        pages.start()
        startCapture()
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard core.handle != nil else { return }
        pages.stop()
        capture?.shutdown()
        pushes.stop()
        clipboard.stop()
        hotKey.stop()
        system.stop()
        if let speech {
            _ = ic_speech_close(speech)
            self.speech = nil
        }
        core.close()
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        if core.handle != nil { system.refreshPermissions() }
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        if core.handle != nil { panel.place() }
    }
}
