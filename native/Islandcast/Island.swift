import AppKit
import CIslandcast

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private var speech: OpaquePointer?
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
        if let speech {
            _ = ic_speech_close(speech)
            self.speech = nil
        }
        core.close()
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        if core.handle != nil { panel.place() }
    }
}
