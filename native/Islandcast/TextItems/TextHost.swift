import AppKit
import Carbon
import Observation
import UniformTypeIdentifiers

@MainActor
@Observable
final class TextHost {
    enum Page: String {
        case clipboard = "Clipboard History"
        case files = "File History"
        case emoji = "Emoji & Symbols"
        case quicklinks = "Quicklinks"
        case snippets = "Snippets"
        case calculator = "Calculator History"
    }

    struct Row: Identifiable {
        let id: String
        let title: String
        let subtitle: String?
        let glyph: String?
        let section: String?
        let text: String?
        let category: String?
        let symbol: String?
        let storedID: Any

        init?(_ value: [String: Any]) {
            guard let storedID = value["id"], let title = value["title"] as? String else { return nil }
            self.storedID = storedID
            id = String(describing: storedID)
            self.title = title
            subtitle = value["subtitle"] as? String
            glyph = value["glyph"] as? String
            section = value["section"] as? String
            text = value["text"] as? String
            category = value["category"] as? String
            symbol = value["symbol"] as? String
        }
    }

    struct Field: Decodable, Identifiable {
        var id: String { name }
        let name: String
        let options: [String]
        let default_value: String?
    }

    enum Form: Equatable {
        case arguments, quicklink, snippet, secret
    }

    @MainActor
    struct PasteEnvironment {
        var frontmost: () -> pid_t? = { NSWorkspace.shared.frontmostApplication?.processIdentifier }
        var changeCount: () -> Int = { NSPasteboard.general.changeCount }
        var secureInput: () -> Bool = { IsSecureEventInputEnabled() }
        var sleep: (Duration) async -> Void = { try? await Task.sleep(for: $0) }
        var write: ([String: Any], Int) -> Int? = { HostPasteboard.write($0, ifVersion: $1) }
        var text: () -> String? = { HostPasteboard.text() }
    }

    private let pasteEnvironment: PasteEnvironment
    private let itemsRequest: (@MainActor (String, [String: Any]) async -> [String: Any])?
    let storage: TextStorage
    private let board: NSPasteboard
    @ObservationIgnored private(set) lazy var clipboard = ClipboardHistory(board: board) { [weak self] in await self?.request($0) ?? [:] }
    private var target: PasteTarget?
    private var targetRevision = 0
    private var searchRevision = 0
    private var actionRevision = 0
    private var reading: Task<Void, Never>?
    private var paste: Task<Void, Never>?
    private var submit: (([String: String]) -> Void)?
    private var cancelForm: (() -> Void)?
    private(set) var page: Page?
    private(set) var rows: [Row] = []
    private(set) var query = ""
    private(set) var selection = 0
    private(set) var form: Form?
    private(set) var fields: [Field] = []
    private(set) var submitting = false
    var values: [String: String] = [:]
    var notice: String?
    var onChange: () -> Void = {}
    var closeForPaste: () -> Void = {}
    var closeLauncher: () -> Void = {}
    var focusSearch: () -> Void = {}
    var showLauncher: () -> Void = {}
    var setClipboardMonitor: (Bool, Bool) -> Void = { _, _ in }
    var updateLauncher: (String, [String: Any]) -> Void = { _, _ in }
    var numberLocale: () -> Locale = { .current }
    private var snippetCopy = false
    private var keywordMonitor: Any?
    private var snippetWatcher: (any DispatchSourceFileSystemObject)?
    private var snippetReload: Task<Void, Never>?
    private var keywordTarget: PasteTarget?
    private var keywordPromptRevision: Int?
    var keywordPrompt: Bool { keywordPromptRevision != nil }
    private var secretPending = false
    private var pendingPastePID: pid_t?
    private var opensForKeyword = false
    private var workspaceObserver: NSObjectProtocol?

    init(pasteEnvironment: PasteEnvironment = .init(),
         itemsRequest: (@MainActor (String, [String: Any]) async -> [String: Any])? = nil,
         storage: TextStorage = TextStorage(), board: NSPasteboard = .general) {
        self.pasteEnvironment = pasteEnvironment
        self.storage = storage
        self.board = board
        self.itemsRequest = itemsRequest
        clipboard.onChange = { [weak self] in self?.refreshClipboard() }
        clipboard.onError = { [weak self] error in self?.report(error) }
    }

    func request(_ input: [String: Any], worker: Bool = false) async -> [String: Any] {
        guard let data = NativeCore.encode(input) else { return ["error": "The request is invalid."] }
        let reply = if worker { await TextWorker.run(data, limit: 300) } else { await storage.request(data) }
        return reply.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any] ?? [:]
    }

    func start() async -> [String: Any] {
        await request(["kind": "backup", "event": "startup"])
    }

    func loadFeatures() async {
        _ = await clipboardSettings()
        clipboard.healCheckpoint()
        await refreshCatalogue()
        await watchSnippets()
        workspaceObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { [weak self] notification in
            let pid = (notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)?.processIdentifier
            Task { @MainActor in
                guard let self else { return }
                if let pending = self.pendingPastePID, pending != pid {
                    self.paste?.cancel()
                    self.pendingPastePID = nil
                }
                self.keywordTarget = nil
                await self.resetKeyword()
            }
        }
    }

    func stop() {
        paste?.cancel()
        clipboard.stopRecognition()
        snippetReload?.cancel()
        snippetWatcher?.cancel()
        keywordMonitor.map(NSEvent.removeMonitor)
        workspaceObserver.map(NSWorkspace.shared.notificationCenter.removeObserver)
        Task { await storage.stop() }
    }

    func remember(_ application: NSRunningApplication?, window: NSWindow?) {
        targetRevision += 1
        pendingPastePID = nil
        target = application.map { PasteTarget($0, window: window) }
    }

    var active: Bool { page != nil || form != nil || notice != nil }
    var showsFeature: Bool { page != nil || form != nil }

    func closed() {
        reading?.cancel()
        searchRevision += 1
        actionRevision += 1
        let cancellation = cancelForm
        clearForm()
        cancellation?()
        page = nil
        rows = []
        query = ""
        selection = 0
        notice = nil
    }

    func show(_ page: Page, query: String = "") {
        self.page = page
        self.query = query
        rows = []
        selection = 0
        notice = nil
        search(query)
        focusSearch()
        onChange()
    }

    func back() {
        if form != nil { dismissForm(); return }
        searchRevision += 1
        reading?.cancel()
        page = nil
        rows = []
        query = ""
        notice = nil
        focusSearch()
        onChange()
    }

    func search(_ query: String) {
        guard let page, form == nil else { return }
        let changed = self.query != query
        self.query = query
        if changed { selection = 0 }
        reading?.cancel()
        searchRevision += 1
        let revision = searchRevision
        reading = Task { [weak self] in
            guard let self else { return }
            let reply: [String: Any]
            switch page {
            case .clipboard, .files:
                reply = await clipboard.send("search", ["query": query, "files": page == .files])
            case .emoji:
                reply = await request(["kind": "emoji", "event": "search", "query": query,
                                       "languages": Locale.preferredLanguages])
            case .quicklinks, .snippets:
                reply = await items(page == .quicklinks ? "quicklinks" : "snippets", ["query": query])
            case .calculator:
                let locale = numberLocale()
                reply = await request(["kind": "launcher", "event": "calculator_history", "query": query,
                                       "now": Date().timeIntervalSince1970, "decimal": locale.decimalSeparator ?? ".",
                                       "grouping": locale.groupingSeparator ?? ","])
            }
            guard !Task.isCancelled, searchRevision == revision, self.page == page else { return }
            if let error = reply["error"] as? String { report(error) }
            rows = (reply["rows"] as? [[String: Any]] ?? []).compactMap(Row.init)
            selection = min(selection, max(0, rows.count - 1))
            snippetCopy = reply["copy_by_default"] as? Bool == true
        }
    }

    func key(_ key: String, flags: NSEvent.ModifierFlags) -> Bool {
        if form != nil {
            if key == "escape" { dismissForm(); return true }
            return false
        }
        guard let page else {
            if key == "escape", notice != nil { notice = nil; onChange(); return true }
            return false
        }
        switch key {
        case "escape":
            if notice != nil { notice = nil } else if query.isEmpty { back() } else { search("") }
        case "up": move(page == .emoji ? -Self.emojiColumns : -1)
        case "down": move(page == .emoji ? Self.emojiColumns : 1)
        case "left" where page == .emoji: move(-1)
        case "right" where page == .emoji: move(1)
        case "return":
            if rows.indices.contains(selection) {
                run(rows[selection], action: Self.returnAction(for: page, flags: flags))
            }
        default: return false
        }
        return true
    }

    static let emojiColumns = 6

    private func move(_ delta: Int) {
        selection = min(max(0, rows.count - 1), max(0, selection + delta))
    }

    nonisolated static func returnAction(for page: Page, flags: NSEvent.ModifierFlags) -> String? {
        if flags.contains(.command) {
            return flags.contains(.control) && (page == .clipboard || page == .files) ? "plain" : "copy"
        }
        return flags.contains(.option) ? "keep_open" : nil
    }

    func run(_ row: Row, action: String? = nil) {
        guard let page else { return }
        let captured = target
        actionRevision += 1
        let revision = actionRevision
        Task {
            switch page {
            case .emoji:
                let version = NSPasteboard.general.changeCount
                let reply = await request(["kind": "emoji", "event": "deliver", "glyph": row.id,
                                           "languages": Locale.preferredLanguages, "now": ClipboardHistory.now,
                                           "action": action ?? "paste"])
                guard revision == actionRevision else { return }
                if let text = reply["text"] as? String {
                    deliver(["text": text, "internal": true], reply: reply, version: version, to: captured?.destination)
                } else if let error = reply["error"] as? String { report(error) }
            case .clipboard, .files:
                let version = NSPasteboard.general.changeCount
                guard let board = HostPasteboard.snapshot(version: version) else { return }
                var input: [String: Any] = ["id": row.storedID, "board": board.packet]
                input["action"] = action
                input["target"] = captured?.pid
                let reply = await clipboard.send("reuse", input)
                guard revision == actionRevision else { return }
                if let path = reply["open"] as? String {
                    closeLauncher()
                    NSWorkspace.shared.open(URL(fileURLWithPath: path))
                } else if let path = reply["reveal"] as? String {
                    closeLauncher()
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                } else if let error = reply["error"] as? String {
                    report(error)
                } else if let write = reply["write"] as? [String: Any] {
                    deliver(write, reply: reply, version: version, to: captured?.destination)
                }
            case .calculator:
                if let text = row.text {
                    deliver(["text": text], reply: ["close": true],
                            version: NSPasteboard.general.changeCount, to: captured?.destination)
                }
            case .quicklinks:
                if action == "copy", let text = row.subtitle {
                    deliver(["text": text], reply: ["close": true], version: NSPasteboard.general.changeCount, to: captured?.destination)
                } else {
                    startTextAction(id: row.id, quicklink: true, copy: false, target: captured)
                }
            case .snippets:
                if action == "edit" { editSnippet(row.id) }
                else { startTextAction(id: row.id, quicklink: false, copy: action == "copy" || (action == nil && snippetCopy), target: captured) }
            }
        }
    }

    func command(_ id: String) -> Bool {
        switch id {
        case "command:clipboard-history": show(.clipboard)
        case "command:search-emoji": show(.emoji)
        case "command:search-quicklinks": show(.quicklinks)
        case "command:search-snippets": show(.snippets)
        case "downloads-extras:calculator-history": show(.calculator)
        case "downloads-extras:clean-url": cleanURL()
        case "command:create-quicklink": editQuicklink()
        case "command:create-snippet": editSnippet()
        case "command:import-quicklinks": transferQuicklinks(importing: true)
        case "command:export-quicklinks": transferQuicklinks(importing: false)
        default: return false
        }
        return true
    }

    func rootItem(_ id: String, action: String) {
        let parts = id.split(separator: ":", maxSplits: 1)
        guard parts.count == 2 else { return }
        let quicklink = parts[0] == "quicklink"
        let nativeID = String(parts[1])
        if action == "edit", !quicklink { editSnippet(nativeID); return }
        if action == "copy", quicklink {
            Task {
                let reply = await items("quicklinks", ["query": ""])
                if let row = (reply["rows"] as? [[String: Any]])?.first(where: { $0["id"] as? String == nativeID }),
                   let template = row["subtitle"] as? String {
                    deliver(["text": template], reply: ["close": true], version: NSPasteboard.general.changeCount, to: target?.destination)
                }
            }
            return
        }
        startTextAction(id: nativeID, quicklink: quicklink, copy: action == "copy", target: target, rootID: id)
    }

    func report(_ message: String) {
        submitting = false
        notice = message
        onChange()
    }

    func clipboardSettings(_ values: [String: Any] = [:]) async -> [String: Any] {
        let reply = await clipboard.send("settings", values)
        if reply["error"] != nil || reply.isEmpty { return reply }
        if !values.isEmpty { clipboard.baseline(NSPasteboard.general.changeCount) }
        let historyEnabled = reply["enabled"] as? Bool == true
        setClipboardMonitor(historyEnabled || reply["clean_links"] as? Bool == true, historyEnabled)
        clipboard.schedule(reply)
        return reply
    }

    func recordCalculation(_ row: [String: Any]) {
        Task {
            let reply = await request(["kind": "launcher", "event": "calculator_accept", "row": row,
                                       "now": Date().timeIntervalSince1970])
            if let error = reply["error"] as? String { report(error) }
        }
    }

    func items(_ event: String, _ values: [String: Any] = [:]) async -> [String: Any] {
        if let itemsRequest { return await itemsRequest(event, values) }
        var input = values
        input["kind"] = "text_items"
        input["event"] = event
        return await request(input)
    }

    func refreshCatalogue() async {
        let reply = await items("root_catalogue")
        if let quicklinks = reply["quicklinks"] as? [[String: Any]], let snippets = reply["snippets"] as? [[String: Any]] {
            let count = max(quicklinks.count, snippets.count)
            for start in stride(from: 0, to: max(count, 1), by: 20) {
                let end = start + 20
                updateLauncher("text_catalogue", [
                    "quicklinks": Array(quicklinks.dropFirst(start).prefix(20)),
                    "snippets": Array(snippets.dropFirst(start).prefix(20)),
                    "reset": start == 0, "complete": end >= count
                ])
            }
        }
    }

    func scriptArguments(_ fields: [Field], cancel: @escaping () -> Void,
                         run: @escaping ([String: String]) -> Void) {
        present(.arguments, fields: fields, cancel: cancel, submit: run)
    }

    func finishScriptArguments() {
        clearForm()
        notice = nil
        focusSearch()
        onChange()
    }

    func submitForm() {
        guard !submitting, let submit else { return }
        submitting = true
        submit(values)
    }

    func dismissForm() {
        actionRevision += 1
        let cancellation = cancelForm
        clearForm()
        cancellation?()
        focusSearch()
        onChange()
    }

    func requestSecret(title: String, completion: @escaping (String?) -> Void) {
        guard !secretPending else { completion(nil); return }
        secretPending = true
        showLauncher()
        actionRevision += 1
        let revision = actionRevision
        Task {
            await clipboard.beginSecret()
            guard revision == actionRevision else {
                await clipboard.finishSecret(nil)
                secretPending = false
                completion(nil)
                return
            }
            let finish: (String?) -> Void = { [weak host = self] secret in
                guard let host else { return }
                host.clearForm()
                Task {
                    await host.clipboard.finishSecret(secret)
                    host.secretPending = false
                    completion(secret)
                }
                host.focusSearch()
                host.onChange()
            }
            present(.secret, fields: [Field(name: title, options: [], default_value: nil)],
                    cancel: { finish(nil) }) { finish($0[title]) }
        }
    }

    func editQuicklink() {
        present(.quicklink, fields: ["Name", "Link"].map { Field(name: $0, options: [], default_value: nil) }) { [weak self] values in
            guard let self else { return }
            Task {
                let reply = await self.items("quicklink_save", ["name": values["Name"] ?? "", "link": values["Link"] ?? ""])
                if let error = reply["error"] as? String { self.report(error); return }
                self.clearForm()
                await self.refreshCatalogue()
                self.show(.quicklinks)
            }
        }
    }

    func editSnippet(_ id: String? = nil) {
        Task {
            let previous = if let id { await items("snippet_edit", ["id": id]) } else { [:] as [String: Any] }
            if let error = previous["error"] as? String { report(error); return }
            let fields = [("Name", "name"), ("Keyword", "keyword"), ("Text", "body")].map {
                Field(name: $0.0, options: [], default_value: previous[$0.1] as? String)
            }
            present(.snippet, fields: fields) { [weak host = self] values in
                guard let host else { return }
                Task {
                    var input: [String: Any] = ["name": values["Name"] ?? "", "body": values["Text"] ?? ""]
                    input["keyword"] = values["Keyword"]
                    input["revision"] = previous["revision"]
                    let reply = await host.items("snippet_save", input)
                    if let error = reply["error"] as? String { host.report(error); return }
                    host.clearForm()
                    await host.refreshCatalogue()
                    await host.watchSnippets()
                    host.show(.snippets)
                }
            }
        }
    }

    func transferQuicklinks(importing: Bool, completion: ((String) -> Void)? = nil) {
        let panel: NSSavePanel = importing ? NSOpenPanel() : NSSavePanel()
        panel.allowedContentTypes = [.json]
        if !importing { panel.nameFieldStringValue = "Quicklinks.json" }
        panel.begin { [weak self, weak panel] result in
            guard result == .OK, let self, let url = panel?.url else { return }
            Task { @MainActor in
                let reply = await self.items(importing ? "quicklink_import" : "quicklink_export", ["path": url.path])
                let message: String
                if let error = reply["error"] as? String {
                    message = error
                } else if importing, let count = reply["imported"] as? Int {
                    let duplicates = reply["duplicates"] as? Int ?? 0
                    let invalid = (reply["invalid"] as? [[String: Any]])?.count ?? 0
                    message = "Imported \(count). Skipped \(duplicates) duplicates and \(invalid) invalid rows."
                    await self.refreshCatalogue()
                    if self.page == .quicklinks { self.search(self.query) }
                } else {
                    message = reply["exported"] as? Bool == true ? "Quicklinks exported." : "Could not transfer quicklinks."
                }
                if let completion { completion(message) } else { self.report(message) }
            }
        }
    }

    private func cleanURL() {
        let version = NSPasteboard.general.changeCount
        let text = HostPasteboard.text()
        Task {
            let reply = await request(["kind": "url_cleaner", "text": text ?? ""])
            if let cleaned = reply["text"] as? String {
                if HostPasteboard.write(["text": cleaned, "internal": true], ifVersion: version) != nil {
                    report("Cleaned URL copied.")
                } else { report("The clipboard changed.") }
            } else if let message = reply["notice"] as? String { report(message) }
        }
    }

    @discardableResult
    func deliver(_ value: [String: Any], reply: [String: Any], version: Int,
                 to destination: PasteDestination?) -> Task<Void, Never>? {
        let delay = reply["delay_ms"] as? Int
        if delay != nil {
            guard let destination, canPaste(to: destination) else {
                report("The paste target changed or is secure.")
                return nil
            }
        }
        guard let written = pasteEnvironment.write(value, version) else {
            report("The clipboard changed or the item could not be copied.")
            return nil
        }
        let revision = targetRevision
        if reply["close"] as? Bool == true {
            if delay != nil { closeForPaste() } else { closeLauncher() }
        }
        guard let delay, let destination, targetRevision == revision else { return nil }
        paste?.cancel()
        pendingPastePID = destination.pid
        let sleep = pasteEnvironment.sleep
        let delivery = Task { [weak self] in
            await sleep(.milliseconds(delay))
            guard !Task.isCancelled, let self, targetRevision == revision else { return }
            pendingPastePID = nil
            guard canPaste(to: destination), pasteEnvironment.changeCount() == written else { return }
            destination.post()
        }
        paste = delivery
        return delivery
    }

    private func canPaste(to destination: PasteDestination) -> Bool {
        !pasteEnvironment.secureInput() && !destination.isTerminated() && pasteEnvironment.frontmost() == destination.pid
    }

    private func refreshClipboard() {
        if page == .clipboard || page == .files { search(query) }
    }

    private func present(_ form: Form, fields: [Field], initial: [String: String] = [:],
                         cancel: (() -> Void)? = nil, submit: @escaping ([String: String]) -> Void) {
        self.form = form
        submitting = false
        self.fields = fields
        values = Dictionary(uniqueKeysWithValues: fields.map { ($0.name, initial[$0.name] ?? $0.default_value ?? "") })
        self.submit = submit
        cancelForm = cancel
        notice = nil
        onChange()
    }

    private func clearForm() {
        form = nil
        submitting = false
        fields = []
        values = [:]
        submit = nil
        cancelForm = nil
    }

    @discardableResult
    func startTextAction(id: String, quicklink: Bool, copy: Bool, target: PasteTarget?,
                         rootID: String? = nil, trigger: String? = nil) -> Task<Void, Never> {
        actionRevision += 1
        let revision = actionRevision
        let clock = TextClock()
        let version = pasteEnvironment.changeCount()
        var context: [String: Any] = ["id": id, "home": NSHomeDirectory()]
        context["clipboard"] = pasteEnvironment.text()
        if !quicklink { context["selection"] = target?.selectedText }
        if trigger != nil { keywordPromptRevision = revision }
        return Task {
            let history = await items("placeholder_history")
            guard revision == actionRevision else {
                finishKeyword(for: revision)
                return
            }
            context["history_ticket"] = history["ticket"]
            await expand(quicklink: quicklink, copy: copy, to: target, rootID: rootID, trigger: trigger,
                         context: context, clock: clock, version: version, revision: revision)
        }
    }

    private func expand(quicklink: Bool, copy: Bool, to target: PasteTarget?, rootID: String?, trigger: String?,
                        context: [String: Any], clock: TextClock, version: Int, revision: Int) async {
        let event = quicklink ? "quicklink_open" : "snippet_expand"
        var context = context
        var reply = await items(event, context)
        if reply["selection_required"] as? Bool == true {
            context["selection_tried"] = true
            context["selection"] = target?.selectedText
            reply = await items(event, context)
        }
        if let dates = reply["date_requests"] as? [[String: Any]], let count = reply["uuid_count"] as? Int,
           count <= 2_000 {
            context["dates"] = dates.map(clock.format)
            context["uuids"] = (0..<count).map { _ in UUID().uuidString }
            reply = await items(event, context)
        }
        guard revision == actionRevision else {
            finishKeyword(for: revision)
            return
        }
        if let fields = reply["fields"], let data = try? JSONSerialization.data(withJSONObject: fields),
           let fields = try? JSONDecoder().decode([Field].self, from: data), !fields.isEmpty {
            if trigger != nil, page == nil {
                opensForKeyword = true
                showLauncher()
                opensForKeyword = false
            }
            present(.arguments, fields: fields, initial: context["arguments"] as? [String: String] ?? [:], cancel: { [weak self] in
                self?.finishKeyword(for: revision)
                if trigger != nil { self?.closeLauncher() }
            }) { [weak self] values in
                guard let self else { return }
                Task {
                    var next = context
                    next["arguments"] = values
                    await self.expand(quicklink: quicklink, copy: copy, to: target, rootID: rootID, trigger: trigger,
                                      context: next, clock: clock, version: version, revision: revision)
                }
            }
            return
        }
        if let error = reply["error"] as? String { report(error); finishKeyword(for: revision); return }
        if quicklink {
            if let route = reply["route"] as? String,
               let url = URL(string: route), let command = url.host, self.command("command:" + command) {
                if let rootID { updateLauncher("quicklink_opened", ["id": rootID]) }
                clearForm()
                return
            }
            let url = (reply["file"] as? String).map { URL(fileURLWithPath: $0) }
                ?? (reply["url"] as? String).flatMap(URL.init(string:))
            guard let url else { report("Could not open this quicklink."); return }
            if let handler = reply["handler"] as? String {
                guard let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: handler) else {
                    present(.arguments, fields: []) { [weak host = self] _ in
                        guard let host else { return }
                        Task {
                            var next = context
                            next["default_handler"] = true
                            await host.expand(quicklink: true, copy: false, to: target, rootID: rootID, trigger: nil,
                                              context: next, clock: clock, version: version, revision: revision)
                        }
                    }
                    report("The configured application is missing. Open with the default application?")
                    return
                }
                NSWorkspace.shared.open([url], withApplicationAt: app, configuration: .init()) { _, _ in }
            } else if !NSWorkspace.shared.open(url) {
                report("Could not open this quicklink.")
                return
            }
            if let rootID { updateLauncher("quicklink_opened", ["id": rootID]) }
            clearForm()
            closeLauncher()
        } else if let text = reply["text"] as? String {
            clearForm()
            if copy {
                deliver(["text": text], reply: ["close": true], version: version, to: target?.destination)
            } else {
                await replaceSnippet(text, cursor: reply["cursor"], trigger: trigger, target: target, revision: revision)
            }
        }
        finishKeyword(for: revision)
    }

    private func replaceSnippet(_ text: String, cursor: Any?, trigger: String?, target: PasteTarget?, revision: Int) async {
        guard let target else { report("Click into a text field first."); return }
        for attempt in 0...8 {
            guard revision == actionRevision, let field = target.snapshot() else {
                report("The text field changed or is secure.")
                return
            }
            var input: [String: Any] = ["text": text, "field": field.value,
                                        "start": field.range.location, "end": NSMaxRange(field.range)]
            input["cursor"] = cursor
            input["trigger"] = trigger
            let result = await items("snippet_plan", input)
            guard revision == actionRevision else { return }
            if result["wait"] as? Bool == true, attempt < 8 {
                try? await Task.sleep(for: .milliseconds(5))
                continue
            }
            guard let start = result["start"] as? Int, let end = result["end"] as? Int,
                  let caret = result["caret"] as? Int, let value = result["value"] as? String,
                  target.replace(before: field, start: start, end: end, text: text, value: value, caret: caret) else {
                report(result["error"] as? String ?? "Could not safely insert the snippet.")
                return
            }
            closeForPaste()
            return
        }
    }

    static func openSnippetFolder(_ folder: String) -> Int32 {
        open(folder, O_EVTONLY | O_CLOEXEC)
    }

    func watchSnippets() async {
        let reply = await items("snippet_keywords")
        snippetWatcher?.cancel()
        snippetWatcher = nil
        if let keywordMonitor { NSEvent.removeMonitor(keywordMonitor) }
        keywordMonitor = nil
        guard reply["enabled"] as? Bool == true else { return }
        if let folder = reply["folder"] as? String {
            let descriptor = Self.openSnippetFolder(folder)
            if descriptor >= 0 {
                let watcher = DispatchSource.makeFileSystemObjectSource(fileDescriptor: descriptor,
                    eventMask: [.write, .rename, .delete, .extend], queue: .main)
                watcher.setEventHandler { [weak self] in
                    Task { @MainActor in
                        guard let self else { return }
                        self.snippetReload?.cancel()
                        self.snippetReload = Task {
                            try? await Task.sleep(for: .milliseconds(150))
                            guard !Task.isCancelled else { return }
                            await self.watchSnippets()
                            await self.refreshCatalogue()
                        }
                    }
                }
                watcher.setCancelHandler { close(descriptor) }
                watcher.resume()
                snippetWatcher = watcher
            }
        }
        guard AXIsProcessTrusted() else { return }
        keywordMonitor = NSEvent.addGlobalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown]) { [weak self] event in
            MainActor.assumeIsolated { self?.keyword(event) }
        }
    }

    private func keyword(_ event: NSEvent) {
        guard !keywordPrompt, event.cgEvent?.getIntegerValueField(.eventSourceUserData) != PasteTarget.eventTag else { return }
        guard !pasteEnvironment.secureInput(),
              let app = NSWorkspace.shared.frontmostApplication,
              app.processIdentifier != ProcessInfo.processInfo.processIdentifier else {
            Task { await resetKeyword() }
            return
        }
        let current = PasteTarget(app)
        guard current.hasSameEditableField else {
            Task { await resetKeyword() }
            return
        }
        let reset = keywordTarget?.field.map { old in current.field.map { !CFEqual(old, $0) } ?? true } ?? true
        keywordTarget = current
        var input: [String: Any] = ["now_ms": NativeCore.monotonicMilliseconds]
        if event.type != .keyDown || event.modifierFlags.contains(.command) || event.modifierFlags.contains(.control) {
            input["action"] = "reset"
        } else if event.keyCode == kVK_Delete {
            input["action"] = "delete"
        } else if let text = event.characters, !text.isEmpty,
                  text.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) && !(0xF700...0xF8FF).contains($0.value) }) {
            input["text"] = text
        } else {
            input["action"] = "reset"
        }
        Task {
            if reset { await resetKeyword() }
            let reply = await items("snippet_input", input)
            if let id = reply["id"] as? String, let trigger = reply["trigger"] as? String {
                guard current.hasSameEditableField else { finishKeyword(force: true); return }
                startTextAction(id: id, quicklink: false, copy: false, target: current, trigger: trigger)
            }
        }
    }

    private func resetKeyword() async {
        if !keywordPrompt {
            _ = await items("snippet_input", ["action": "reset", "now_ms": NativeCore.monotonicMilliseconds])
        }
    }

    private func finishKeyword(for revision: Int) {
        guard keywordPromptRevision == revision else { return }
        finishKeyword()
    }

    private func finishKeyword(force: Bool = false) {
        guard force || keywordPrompt else { return }
        keywordPromptRevision = nil
        Task { _ = await items("snippet_prompt_finished") }
    }

    var preservesActionOnOpen: Bool { opensForKeyword }
}
