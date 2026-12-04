import AppKit
import Observation

struct LauncherRow: Decodable, Identifiable {
    var id: String { item ?? "\(row ?? -1):\(title)" }
    let item: String?
    let row: Int?
    let title: String
    let subtitle: String?
    let type: String?
    let symbol: String?
    let path: String?
    let running: Bool?
    let keycaps: [String]?
    let slot: String?
    let alias: String?
    let visible: Bool?

    enum CodingKeys: String, CodingKey {
        case item = "id"
        case row, title, subtitle, type, symbol, path, running, keycaps, slot, alias, visible
    }
}

struct ActionPrompt: Decodable {
    let title: String
    let message: String
    let button: String
}

@MainActor
@Observable
final class Launcher {
    struct ScriptOutput {
        let title: String
        var text: String?
    }

    struct Menu: Decodable {
        struct Item: Decodable {
            let title: String
            let symbol: String
            let enabled: Bool
            let shortcut: String?
            let divider: Bool
        }
        let header: String?
        let items: [Item]
        let selection: Int
    }

    struct Screen: Decodable {
        var query = ""
        var compact = true
        var selection = 0
        var rows: [LauncherRow] = []
        var menu: Menu?
        var handled = false
        var has_actions = false
        var primary = ""
    }

    struct Items: Decodable {
        let enabled: Bool
        let items: [LauncherRow]
    }

    private struct Reply: Decodable {
        let query: String
        let compact: Bool
        let selection: Int
        let rows: [LauncherRow]
        let menu: Menu?
        let handled: Bool
        let has_actions: Bool
        let primary: String
        let effects: [Effect]
    }

    private struct Effect: Decodable {
        let kind: String
        let value: String?
        let force: Bool?
        let prompt: ActionPrompt?
        let ranking: String?
    }

    private struct Configuration: Decodable { let scopes: [String] }

    var features: TextHost?
    private let core: NativeCore
    private let preferences: Preferences
    private(set) var screen = Screen()
    private(set) var prompt: ActionPrompt?
    var error: String? { didSet { onScreenChange() } }
    var onScreenChange: () -> Void = {}
    private var pendingAction: (() -> Void)?
    private var lastClose: TimeInterval?
    private var resetNextOpen = false
    private(set) var scopes: [String] = []
    private var scan: Task<Void, Never>?
    private var catalogueRevision = 0
    private var quitTargets: [NSRunningApplication] = []
    private let actions = SystemActions()
    private let scripts: ScriptCommands
    private var scriptScan: Task<Void, Never>?
    private var scriptPreparation: Task<Void, Never>?
    private var scriptTask: Task<Void, Never>?
    private(set) var scriptOutput: ScriptOutput?
    var showScriptCard: (ScriptCommands.Presentation) -> Void = { _ in }
    var close: () -> Void = {}
    var runPageCommand: (String, String) -> Void = { _, _ in }
    var willOpen: () -> Void = {}
    var runWindowAction: (String) -> Void = { _ in }
    var runCaptureCommand: (String) -> Void = { _ in }
    // Taildrop also uses the `command:nc-` prefix, so Capture owns only these IDs.
    static let captureCommands: Set<String> = [
        "command:nc-screenshot-area", "command:nc-screenshot-display", "command:nc-edit-last-screenshot",
        "command:nc-record-area", "command:nc-record-window", "command:nc-record-screen",
        "command:nc-stop-recording", "command:nc-cancel-capture",
    ]
    var runNoiseControl: (String) -> String? = { _ in nil }
    var runVolume: (String, @escaping @MainActor @Sendable (String?) -> Void) -> Bool = { _, _ in false }
    var showSettings: (Bool) -> Void = { _ in }
    var runSystemAction: ((String, [NSRunningApplication], @escaping @MainActor @Sendable (String?) -> Void) -> Void)?

    init(core: NativeCore, preferences: Preferences, scripts: ScriptCommands = ScriptCommands()) {
        self.core = core
        self.preferences = preferences
        self.scripts = scripts
    }

    func load() {
        let configuration: Configuration? = core.update(request("load", [
            "settings": preferences.values, "ranking": preferences.ranking
        ]))
        if let configuration, scopes != configuration.scopes {
            let alreadyConfigured = !scopes.isEmpty
            scopes = configuration.scopes
            if alreadyConfigured { refreshApplications() }
        }
        _ = update("refresh")
        catalogueRevision &+= 1
    }

    func opened() {
        willOpen()
        error = nil
        let timeout = preferences.values["popToRootTimeout"] as? Double ?? 0
        let now = ProcessInfo.processInfo.systemUptime
        let reset = resetNextOpen || (lastClose.map { now - $0 >= timeout } ?? true)
        resetNextOpen = false
        let locale = preferences.values["calculatorNumberStyle"] as? String == "english"
            ? Locale(identifier: "en_US_POSIX") : .current
        refreshScriptCatalogue()
        _ = update("open", [
            "reset": reset, "decimal": locale.decimalSeparator ?? ".", "grouping": locale.groupingSeparator ?? ",",
            "time_zone": TimeZone.current.identifier, "region": locale.currency?.identifier as Any? ?? NSNull()
        ])
    }

    func closed() {
        scriptScan?.cancel()
        scriptPreparation?.cancel()
        if scriptOutput != nil { closeScriptOutput() }
        features?.closed()
        cancel()
        lastClose = ProcessInfo.processInfo.systemUptime
    }

    @discardableResult
    func refreshApplications() -> Task<Void, Never> {
        if let scan { return scan }
        let roots = scopes
        let task = Task { [weak self] in
            let catalogue = await Task.detached(priority: .userInitiated) { ApplicationCatalogue.read(roots) }.value
            guard let self else { return }
            self.scan = nil
            guard self.scopes == roots else {
                self.refreshApplications()
                return
            }
            guard let data = try? JSONEncoder().encode(catalogue),
                  let bundles = (try? JSONSerialization.jsonObject(with: data)) as? [[String: Any]] else { return }
            var batch: [[String: Any]] = []
            var reset = true
            for bundle in bundles {
                batch.append(bundle)
                if batch.count == 20 {
                    _ = self.core.response(self.request("catalogue", ["bundles": batch, "reset": reset, "complete": false]))
                    batch.removeAll(keepingCapacity: true)
                    reset = false
                }
            }
            _ = self.core.response(self.request("catalogue", ["bundles": batch, "reset": reset, "complete": true]))
            _ = self.update("refresh")
            self.catalogueRevision &+= 1
        }
        scan = task
        return task
    }

    func items(_ category: String, query: String) -> Items {
        // The native view needs to observe changes to the Rust-owned catalogue.
        _ = catalogueRevision
        return core.update(request("items", ["category": category, "query": query])) ?? Items(enabled: true, items: [])
    }

    func query(_ text: String) {
        if features?.showsFeature == true { features?.search(text) }
        else { _ = update("query", ["query": text]) }
    }

    func key(_ key: String, _ flags: NSEvent.ModifierFlags = []) -> Bool {
        if prompt != nil {
            if key == "escape" { cancel() }
            return true
        }
        if key == ",", flags.intersection(.deviceIndependentFlagsMask) == .command {
            showSettings(false)
            return true
        }
        if scriptOutput != nil {
            if key == "escape" { closeScriptOutput() }
            return true
        }
        if features?.key(key, flags: flags) == true { return true }
        if features?.showsFeature == true { return false }
        if key == "escape" && error != nil {
            error = nil
            return true
        }
        return update("key", [
            "key": key, "command": flags.contains(.command), "shift": flags.contains(.shift),
            "option": flags.contains(.option), "control": flags.contains(.control)
        ])
    }

    @discardableResult
    func update(_ event: String, _ values: [String: Any] = [:]) -> Bool {
        guard let data = core.response(request(event, values)),
              let reply = try? JSONDecoder().decode(Reply.self, from: data) else { return false }
        screen = Screen(query: reply.query, compact: reply.compact, selection: reply.selection, rows: reply.rows,
                        menu: reply.menu, handled: reply.handled, has_actions: reply.has_actions, primary: reply.primary)
        let raw = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        let arguments = raw?["effects"] as? [[String: Any]] ?? []
        for (index, effect) in reply.effects.enumerated() {
            apply(effect, raw: arguments.indices.contains(index) ? arguments[index] : [:])
        }
        if event == "category" || event == "alias" || event == "visible" || reply.effects.contains(where: { $0.kind == "save" }) {
            catalogueRevision &+= 1
        }
        onScreenChange()
        return reply.handled
    }

    func confirm() {
        let action = pendingAction
        cancel()
        action?()
    }

    func cancel() {
        prompt = nil
        pendingAction = nil
        onScreenChange()
    }

    func showScriptOutput(title: String, text: String) {
        scriptOutput = ScriptOutput(title: title, text: text)
        onScreenChange()
    }

    func closeScriptOutput() {
        if scriptOutput?.text == nil {
            scriptTask?.cancel()
            scriptTask = nil
        }
        scriptOutput = nil
        onScreenChange()
    }

    private func refreshScriptCatalogue() {
        scriptScan?.cancel()
        scriptScan = Task { [weak self, scripts] in
            guard let commands = try? await scripts.scan(), !Task.isCancelled else { return }
            self?.update("script_catalogue", ["commands": commands])
        }
    }

    private func runScript(_ id: String) {
        guard let command = scripts.commands.first(where: { $0.id == id }) else { return }
        if command.arguments.isEmpty {
            prepareScript(id, arguments: [:], fromForm: false)
        } else {
            features?.scriptArguments(command.arguments, cancel: { [weak self] in
                self?.scriptPreparation?.cancel()
            }) { [weak self] arguments in
                self?.prepareScript(id, arguments: arguments, fromForm: true)
            }
        }
    }

    private func prepareScript(_ id: String, arguments: [String: String], fromForm: Bool) {
        scriptPreparation?.cancel()
        scriptPreparation = Task { [weak self, scripts] in
            do {
                let plan = try await scripts.prepare(id, arguments: arguments)
                guard !Task.isCancelled, let self else { return }
                if fromForm { features?.finishScriptArguments() }
                scriptPreparation = nil
                startScript(plan)
            } catch {
                guard !Task.isCancelled, let self else { return }
                if fromForm { features?.report(error.localizedDescription) }
                else { self.error = error.localizedDescription }
                scriptPreparation = nil
            }
        }
    }

    private func startScript(_ plan: ScriptCommands.Plan) {
        scriptTask?.cancel()
        let fullOutput = plan.mode == "full_output"
        if fullOutput {
            scriptOutput = ScriptOutput(title: plan.title)
            onScreenChange()
        } else {
            close()
        }
        scriptTask = Task { [weak self, scripts] in
            do {
                let output = try await scripts.run(plan)
                let result = try await scripts.present(plan, output: output)
                try Task.checkCancellation()
                switch result.kind {
                case "page":
                    self?.showScriptOutput(title: result.title ?? plan.title, text: result.text ?? "")
                case "card":
                    self?.showScriptCard(result)
                default: break
                }
            } catch {
                guard !Task.isCancelled else { return }
                if fullOutput {
                    self?.showScriptOutput(title: plan.title, text: error.localizedDescription)
                } else {
                    self?.showScriptCard(.failure(plan.title, detail: error.localizedDescription))
                }
            }
            self?.scriptTask = nil
        }
    }

    private func request(_ event: String, _ payload: [String: Any]) -> [String: Any] {
        let running = NSWorkspace.shared.runningApplications
        if event == "row" || event == "primary" || event == "key" || event == "menu_row" {
            let selfPID = ProcessInfo.processInfo.processIdentifier
            quitTargets = running.filter { $0.activationPolicy == .regular && $0.processIdentifier != selfPID }
        }
        var values = payload
        values["kind"] = "launcher"
        values["event"] = event
        values["now"] = Date.now.timeIntervalSince1970
        values["running"] = running.compactMap { $0.bundleURL?.resolvingSymlinksInPath().path }
        values["finder_warns"] = UserDefaults(suiteName: "com.apple.finder")?.object(forKey: "WarnOnEmptyTrash") as? Bool ?? true
        values["quit_targets"] = quitTargets.count
        return values
    }

    private func apply(_ effect: Effect, raw: [String: Any]) {
        switch (effect.kind, effect.value) {
        case ("hide", _):
            close()
        case ("hide_and_reset", _):
            resetNextOpen = true
            close()
        case ("launch", let path?):
            close()
            actions.open(path)
        case ("reveal", let path?):
            close()
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
        case ("quit_app", let path?):
            actions.quit(path, force: effect.force == true)
        case ("restart_app", let path?):
            actions.restart(path)
        case ("calculator_accept", let text):
            if let text {
                _ = HostPasteboard.write(["text": text], ifVersion: NSPasteboard.general.changeCount)
            }
            if let record = raw["history"] as? [String: Any] { features?.recordCalculation(record) }
        case ("copy", let text?):
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        case ("command", "command:settings"):
            showSettings(false)
        case ("command", "command:about"):
            showSettings(true)
        case ("command", "command:quit"):
            NSApp.terminate(nil)
        case ("command", let id?) where id.hasPrefix("script-command:"):
            runScript(id)
        case ("command", let id?) where id.hasPrefix("window-command:") || id.hasPrefix("window-size:"):
            close()
            runWindowAction(id)
        case ("command", let id?) where id.hasPrefix("command:noise-control-"):
            if let message = runNoiseControl(id) { error = message } else { close() }
        case ("command", let id?) where Launcher.captureCommands.contains(id):
            close()
            runCaptureCommand(id)
        case ("command", let id?):
            if features?.command(id) != true { runPageCommand(id, screen.query) }
        case ("system", let id?):
            let targets = quitTargets
            let run = { [weak self] in
                guard let self else { return }
                let execute = self.runSystemAction ?? { self.actions.run($0, targets: $1, finish: $2) }
                let finish: @MainActor @Sendable (String?) -> Void = { [weak self] message in
                    if let message { self?.error = message } else { self?.close() }
                }
                if !self.runVolume(id, finish) { execute(id, targets, finish) }
            }
            if let question = effect.prompt {
                prompt = question
                pendingAction = run
            } else {
                run()
            }
        case ("save", _):
            if let changes = raw["settings"] as? [String: Any] {
                preferences.save(changes, ranking: effect.ranking, notify: false)
            }
        case ("text_item", let id?):
            features?.rootItem(id, action: raw["action"] as? String ?? "open")
        default:
            break
        }
    }
}

private struct ApplicationCatalogue: Encodable, Sendable {
    let path: String
    let bundle_id: String?
    let names: [String]
    let alternate_names: [String]
    let declared_name: String?
    let version: String?
    let installed_at: TimeInterval?

    static func read(_ roots: [String]) -> [Self] {
        let keys: [URLResourceKey] = [.isDirectoryKey, .addedToDirectoryDateKey]
        let manager = FileManager.default
        var visited = Set<String>()
        var found: [Self] = []
        func add(_ candidate: URL) {
            let url = candidate.resolvingSymlinksInPath()
            guard visited.insert(url.path).inserted, let bundle = Bundle(url: url) else { return }
            let info = bundle.infoDictionary ?? [:]
            let localized = bundle.localizedInfoDictionary ?? [:]
            found.append(Self(
                path: url.path, bundle_id: bundle.bundleIdentifier,
                names: [localized["CFBundleDisplayName"], localized["CFBundleName"], info["CFBundleDisplayName"]].compactMap { $0 as? String },
                alternate_names: info["CFBundleAlternateNames"] as? [String] ?? [],
                declared_name: info["CFBundleName"] as? String, version: info["CFBundleShortVersionString"] as? String,
                installed_at: (try? candidate.resourceValues(forKeys: [.addedToDirectoryDateKey]))?.addedToDirectoryDate?.timeIntervalSince1970
            ))
        }

        for path in roots {
            let root = URL(fileURLWithPath: (path as NSString).expandingTildeInPath)
            if root.pathExtension.lowercased() == "app" {
                add(root)
                continue
            }
            guard let entries = manager.enumerator(at: root, includingPropertiesForKeys: keys, options: [.skipsHiddenFiles, .skipsPackageDescendants]) else { continue }
            for case let entry as URL in entries where entry.pathExtension.lowercased() == "app" {
                add(entry)
            }
        }
        return found
    }
}

@MainActor
final class ApplicationIcons {
    static let shared = ApplicationIcons()
    private let cache = NSCache<NSString, NSImage>()
    private let load: (String) -> NSImage

    init(load: @escaping (String) -> NSImage = { NSWorkspace.shared.icon(forFile: $0) }) {
        self.load = load
        cache.countLimit = 128
    }

    func image(for path: String) -> NSImage {
        let key = path as NSString
        if let image = cache.object(forKey: key) { return image }
        let image = load(path)
        cache.setObject(image, forKey: key)
        return image
    }
}
