import Observation
import SwiftUI

enum SettingsPage: String, CaseIterable {
    case general = "General"
    case island = "Island"
    case applications = "Applications"
    case actions = "System Actions"
    case smallTools = "Small Tools"
    case clipboard = "Clipboard"
    case quicklinks = "Quicklinks"
    case snippets = "Snippets"
    case backup = "Backup"
    case about = "About"

    var icon: String {
        switch self {
        case .general: "gearshape"
        case .island: "capsule"
        case .applications: "square.grid.2x2"
        case .actions: "bolt"
        case .smallTools: "wrench.and.screwdriver"
        case .clipboard: "list.clipboard"
        case .quicklinks: "link"
        case .snippets: "curlybraces"
        case .backup: "externaldrive"
        case .about: "info.circle"
        }
    }

    /// The core search index still names the legacy GPUI tab; native Settings folds it into Clipboard.
    static let legacyClipboardFiles = "Clipboard & Files"

    init?(searchPage: String) {
        self.init(rawValue: searchPage == Self.legacyClipboardFiles ? Self.clipboard.rawValue : searchPage)
    }

    var category: String { self == .applications ? "applications" : "system_actions" }

    var targets: Set<String> {
        switch self {
        case .general: ["Show Launcher", "Launch at login", "Pop to Root Search", "Escape Key Behavior",
                        "Show animations", "Number format", "Show suggestions", "Search sensitivity", "Reset Ranking"]
        case .island: ["Show in screenshots and videos", "Display placement", "Resting pill size",
                       "Resting pill opacity", "Reset to Defaults", "System Monitor", "Music Player in Island",
                       "Day in the Island", "City", "Symbols", "Calendar Access", "Island Alarms", "Low battery", "Low disk space"]
        case .applications: ["Enable Applications", "Search Scopes"]
        case .actions: ["Enable System Actions"]
        case .smallTools: ["Island Timer"]
        case .clipboard: ["Enable Clipboard History", "Search text in images and PDFs", "Clean Copied Links"]
        case .quicklinks: ["Enable Quicklinks", "Import quicklinks", "Export quicklinks"]
        case .snippets: ["Enable Snippet Expansion", "Snippets Folder"]
        case .backup: ["Export Backup", "Backup File", "Restore Backup"]
        case .about: ["Links"]
        }
    }
}

@MainActor
@Observable
final class SettingsState {
    struct Result: Decodable, Identifiable {
        let id: String
        let page: String
        let title: String
        let breadcrumb: String
        let target: String?

        var native: Result {
            guard page == SettingsPage.legacyClipboardFiles else { return self }
            return Result(id: id, page: SettingsPage.clipboard.rawValue, title: title,
                          breadcrumb: breadcrumb.replacingOccurrences(of: SettingsPage.legacyClipboardFiles,
                                                                      with: SettingsPage.clipboard.rawValue),
                          target: target)
        }
    }

    struct Jump: Equatable {
        let target: String
        let revision: Int
    }

    private let core: NativeCore
    let launcher: Launcher
    let hotKey: LauncherHotKey
    private(set) var page: SettingsPage
    private(set) var results: [Result] = []
    private(set) var searchIndex = 0
    private(set) var jump: Jump?
    private(set) var focusRevision = 0
    private(set) var highlight: String?
    private var highlightTask: Task<Void, Never>?
    private var revision = 0
    private var back: [SettingsPage] = []
    private var forward: [SettingsPage] = []
    var filter = ""

    var query = "" {
        didSet {
            let hits: [Result]? = core.update(["kind": "settings_search", "query": query])
            let availableActions = Set(launcher.items(SettingsPage.actions.category, query: "").items.map(\.title))
            results = Self.normalizeResults(hits ?? [], availableActions: availableActions)
            searchIndex = 0
        }
    }

    static func normalizeResults(_ hits: [Result], availableActions: Set<String>) -> [Result] {
        hits.filter { !($0.page == SettingsPage.legacyClipboardFiles && $0.target == nil) }
            .map(\.native)
            .filter { hit in
                guard let page = SettingsPage(rawValue: hit.page) else { return false }
                guard let target = hit.target else { return true }
                return page.targets.contains(target)
                    || (page == .actions && availableActions.contains(target))
            }
    }

    init(core: NativeCore, launcher: Launcher, hotKey: LauncherHotKey, page: SettingsPage) {
        self.core = core
        self.launcher = launcher
        self.hotKey = hotKey
        self.page = page
    }

    var canGoBack: Bool { !back.isEmpty }
    var canGoForward: Bool { !forward.isEmpty }

    func resetRanking() { launcher.update("reset_ranking") }

    func focusSearch() { focusRevision += 1 }

    func step(_ delta: Int) {
        guard !results.isEmpty else { return }
        searchIndex = min(results.count - 1, max(0, searchIndex + delta))
    }

    func chooseSearchResult() {
        if results.indices.contains(searchIndex) { open(results[searchIndex]) }
    }

    func open(_ result: Result) {
        guard let page = SettingsPage(searchPage: result.page) else { return }
        open(page)
        if let target = result.target {
            revision += 1
            jump = Jump(target: target, revision: revision)
        }
    }

    func open(_ page: SettingsPage) {
        if page != self.page {
            back.append(self.page)
            forward.removeAll()
        }
        navigate(page)
    }

    func goBack() {
        guard let previous = back.popLast() else { return }
        forward.append(page)
        navigate(previous)
    }

    func goForward() {
        guard let next = forward.popLast() else { return }
        back.append(page)
        navigate(next)
    }

    private func navigate(_ page: SettingsPage) {
        hotKey.cancel()
        cancelHighlight()
        query = ""
        filter = ""
        self.page = page
    }

    func light(_ jump: Jump, fade: Bool) {
        highlightTask?.cancel()
        highlight = jump.target
        highlightTask = Task { [weak self] in
            do { try await Task.sleep(for: .seconds(InterfaceDesign.highlightHold)) } catch { return }
            if fade {
                // disable-next-line reduce-motion-guard -- caller SettingsView guards fade with preferences.animations && !reduceMotion
                withAnimation(.easeOut(duration: RoleTokens.settingsHighlightFade)) { self?.highlight = nil }
            } else {
                self?.highlight = nil
            }
        }
    }

    func cancelHighlight() {
        highlightTask?.cancel()
        highlightTask = nil
        highlight = nil
        jump = nil
    }
}
