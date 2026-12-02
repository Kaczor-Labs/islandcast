import AppKit

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private let core = NativeCore()
    private lazy var preferences = Preferences()
    private lazy var launcher = Launcher(core: core, preferences: preferences)
    private lazy var clipboard = ClipboardMonitor(core: core)
    private lazy var pushes = PushBoard(core: core)
    private lazy var panel = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes, clipboard: clipboard)
    private lazy var hotKey = LauncherHotKey(core: core, preferences: preferences) { [weak self] in self?.panel.toggle() }
    private lazy var settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey)

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard core.open() else {
            writeError("Islandcast could not open its core")
            NSApp.terminate(nil)
            return
        }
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
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard core.handle != nil else { return }
        pushes.stop()
        clipboard.stop()
        hotKey.stop()
        core.close()
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        if core.handle != nil { panel.place() }
    }
}
