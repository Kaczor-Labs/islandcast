import AppKit
import CIslandcast
import Combine

@MainActor
final class Island: NSObject, NSApplicationDelegate {
    private var speech: OpaquePointer?
    private let core = NativeCore()
    private lazy var text = TextHost()
    private lazy var backup = BackupPageState(host: text)
    private var clipboardChanges: AnyCancellable?
    private lazy var system = SystemAdapters(core: core)
    private lazy var preferences = Preferences()
    private lazy var launcher = Launcher(core: core, preferences: preferences)
    private lazy var clipboard = ClipboardMonitor()
    private lazy var pushes = PushBoard(core: core)
    private lazy var pages = IslandPages(core: core, preferences: preferences, launcher: launcher)
    private lazy var panel = PanelController(core: core, preferences: preferences, launcher: launcher, pushes: pushes, clipboard: clipboard, pages: pages)
    private lazy var hotKey = LauncherHotKey(core: core, preferences: preferences) { [weak self] in self?.panel.toggle() }
    private lazy var capture = CaptureHost(directory: URL.applicationSupportDirectory.appending(path: "Islandcast", directoryHint: .isDirectory))
    private lazy var captureShortcuts = CaptureShortcuts { [weak self] id in self?.runCapture(id) }
    private lazy var settings = SettingsController(core: core, preferences: preferences, launcher: launcher, hotKey: hotKey, pages: pages, text: text, backup: backup, capture: capture.settings)

    private var captureItem: NSStatusItem?
    private var captureStarted = false

    // The selector opens after the launcher is put away.
    private func runCapture(_ id: String) {
        panel.close(animated: false)
        capture.run(id: id)
    }

    private func startCapture() {
        capture.onSharing = { [weak self] share in self?.panel.setCaptureSharing(share) }
        capture.onNotice = { [weak self] notice in
            guard let self, !panel.showNotice(notice), notice.failure else { return }
            // No pill on this display arrangement: a failure still has to reach the person.
            let alert = NSAlert()
            alert.messageText = notice.text
            alert.addButton(withTitle: "OK")
            if notice.action != nil { alert.addButton(withTitle: "Open Settings") }
            if alert.runModal() == .alertSecondButtonReturn { notice.action?() }
        }
        capture.endProgress = { [weak self] in self?.panel.endProgress() }
        capture.showSettings = { [weak self] in
            self?.panel.close()
            self?.settings.show(about: false, page: .capture)
        }
        capture.onState = { [weak self] state in
            guard let self else { return }
            // At start an older Capture-only opt-out wins; afterwards the store follows the one switch.
            let first = !captureStarted
            captureStarted = true
            if first, preferences.showsInCaptures, !state.preferences.captureSharesHost {
                preferences.save(["islandShowsInCaptures": false])
            } else {
                capture.setSharing(preferences.showsInCaptures)
            }
            launcher.refreshCapture()
            capture.settings.rejected = captureShortcuts.register(state.commands)
        }
        capture.settings.decide = { [weak self] event in self?.hotKey.decide(event) }
        capture.settings.onRecording = { [weak self] listening in
            guard let self else { return }
            captureShortcuts.suspend(listening)
            if listening { hotKey.suspend() } else { hotKey.resume() }
        }
        launcher.runCapture = { [weak self] id in self?.runCapture(id) }
        captureShortcuts.start()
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
        text.setClipboardMonitor = { [weak self] in self?.clipboard.setEnabled($0, fallback: $1) }
        clipboard.baseline = { [weak self] in self?.text.clipboard.baseline($0) }
        clipboardChanges = clipboard.changes.sink { [weak self] in _ = self?.text.clipboard.capture($0) }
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
            if self.captureStarted { self.capture.setSharing(self.preferences.showsInCaptures) }
        }
        panel.place()
        hotKey.start()
        clipboard.start()
        pushes.start()
        pages.start()
        startCapture()
        let historyEnabled = await Task.detached { NativeCore.readClipboardPreference() }.value
        clipboard.setEnabled(historyEnabled)
        await text.loadFeatures()
    }

    func requestArchivePassword(completion: @escaping (String?) -> Void) {
        text.requestSecret(title: "Archive Password", completion: completion)
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        capture.terminationDecision(reply: { sender.reply(toApplicationShouldTerminate: true) })
    }

    func applicationWillTerminate(_ notification: Notification) {
        guard core.handle != nil else { return }
        text.stop()
        clipboardChanges = nil
        pages.stop()
        capture.shutdown()
        captureShortcuts.stop()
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
