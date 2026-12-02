import AppKit
import Combine

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private let core = NativeCore()
    private lazy var text = TextHost()
    private lazy var backup = BackupPageState(host: text)
    private var clipboardChanges: AnyCancellable?
    private lazy var preferences = Preferences()
    private lazy var launcher = Launcher(core: core, preferences: preferences)
    private lazy var clipboard = ClipboardMonitor()
    private lazy var pushes = PushBoard(core: core)
    private lazy var panel = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes, clipboard: clipboard)
    private lazy var hotKey = LauncherHotKey(core: core, preferences: preferences) { [weak self] in self?.panel.toggle() }
    private lazy var settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey, text: text, backup: backup)

    func applicationDidFinishLaunching(_ notification: Notification) {
        Task { [weak self] in await self?.start() }
    }

    private func start() async {
        let startup = await text.start()
        guard startup["ready"] as? Bool == true, core.open() else {
            writeError("Islandcast could not open its core")
            NSApp.terminate(nil)
            return
        }
        backup.startup(startup)
        launcher.features = text
        text.updateLauncher = { [weak self] in self?.launcher.update($0, $1) }
        text.numberLocale = { [weak self] in
            self?.preferences.values["calculatorNumberStyle"] as? String == "english"
                ? Locale(identifier: "en_US_POSIX") : .current
        }
        text.setClipboardMonitor = { [weak self] in self?.clipboard.setEnabled($0) }
        clipboard.baseline = { [weak self] in self?.text.clipboard.baseline($0) }
        clipboardChanges = clipboard.changes.sink { [weak self] in _ = self?.text.clipboard.capture($0) }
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
        await text.loadFeatures()
    }

    func requestArchivePassword(completion: @escaping (String?) -> Void) {
        text.requestSecret(title: "Archive Password", completion: completion)
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard core.handle != nil else { return }
        text.stop()
        clipboardChanges = nil
        pushes.stop()
        clipboard.stop()
        hotKey.stop()
        core.close()
    }

    func applicationDidChangeScreenParameters(_ notification: Notification) {
        if core.handle != nil { panel.place() }
    }
}
