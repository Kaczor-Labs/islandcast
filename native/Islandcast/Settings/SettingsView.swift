import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @Bindable var state: SettingsState
    let preferences: Preferences
    let pages: IslandPages
    let text: TextHost
    let backup: BackupPageState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.openURL) private var openURL
    @FocusState private var searchFocused: Bool
    @State private var login = SMAppService.mainApp.status == .enabled
    @State private var loginError: String?
    @State private var confirmRankingReset = false

    var body: some View {
        HStack(spacing: 0) {
            sidebar
                .frame(width: 232)
                .background {
                    ZStack(alignment: .trailing) {
                        RoleTokens.islandSurface
                        Hairline(vertical: true)
                    }
                    .ignoresSafeArea()
                }
            VStack(spacing: 0) {
                HStack(spacing: InterfaceDesign.spacing) {
                    Button(action: state.goBack) { Image(systemName: "chevron.left") }
                        .help("Back").accessibilityLabel("Back").disabled(!state.canGoBack)
                    Button(action: state.goForward) { Image(systemName: "chevron.right") }
                        .help("Forward").accessibilityLabel("Forward").disabled(!state.canGoForward)
                    Text(state.page.rawValue).font(.headline)
                    Spacer()
                }
                .padding(.horizontal, InterfaceDesign.spacing * 3)
                .frame(height: PanelLayout.searchHeight)
                Hairline()
                ScrollViewReader { scroll in
                    ScrollView {
                        VStack(alignment: .leading, spacing: InterfaceDesign.spacing * 2) {
                            switch state.page {
                            case .general: general
                            case .island: island
                            case .applications, .actions: catalogue
                            case .smallTools: smallTools
                            case .clipboard, .quicklinks, .snippets: TextSettings(host: text, state: state)
                            case .backup: BackupPage(backup: backup, state: state)
                            case .about: about
                            }
                            if let warning = preferences.warning { StatusNote(text: warning) }
                        }
                        .frame(maxWidth: 680)
                        .padding(InterfaceDesign.spacing * 3)
                        .frame(maxWidth: .infinity)
                    }
                    .task(id: state.jump) {
                        guard let jump = state.jump else { return }
                        await Task.yield()
                        guard !Task.isCancelled else { return }
                        scroll.scrollTo(jump.target, anchor: .center)
                        state.light(jump, fade: preferences.animations && !reduceMotion)
                    }
                }
            }
        }
        .background(RoleTokens.settingsSurface)
        .monochromeControls()
        .onChange(of: state.focusRevision) { _, _ in searchFocused = true }
    }

    private var sidebar: some View {
        VStack(spacing: 0) {
            HStack(spacing: InterfaceDesign.spacing) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                TextField("Search Settings", text: $state.query, prompt: .placeholder("Search Settings"))
                    .textFieldStyle(.plain)
                    .fieldInk(empty: state.query.isEmpty)
                    .focused($searchFocused)
                    .onSubmit {
                        state.chooseSearchResult()
                        searchFocused = false
                    }
                    .onMoveCommand { direction in
                        if direction == .down { state.step(1) }
                        if direction == .up { state.step(-1) }
                    }
                    .onExitCommand { state.query = "" }
            }
            .inputSurface(focused: searchFocused)
            .padding(.horizontal, InterfaceDesign.spacing)
            .frame(height: PanelLayout.searchHeight)

            if state.query.isEmpty {
                List {
                    Section {
                        pageButton(.general)
                        pageButton(.island)
                    } header: {
                        SectionLabel("General")
                    }
                    Section {
                        pageButton(.applications)
                        pageButton(.actions)
                        pageButton(.quicklinks)
                    } header: {
                        SectionLabel("Launcher")
                    }
                    Section {
                        pageButton(.clipboard)
                        pageButton(.snippets)
                        pageButton(.smallTools)
                    } header: {
                        SectionLabel("Features")
                    }
                    Section {
                        pageButton(.backup)
                        pageButton(.about)
                    } header: {
                        SectionLabel("Advanced")
                    }
                }
                .listStyle(.sidebar)
                .scrollContentBackground(.hidden)
            } else {
                ScrollViewReader { scroll in
                    List {
                        ForEach(Array(state.results.enumerated()), id: \.element.id) { index, result in
                            Button {
                                state.open(result)
                                searchFocused = false
                            } label: {
                                VStack(alignment: .leading) {
                                    Text(result.title)
                                    Text(result.breadcrumb).font(.caption).foregroundStyle(.secondary)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .listRowBackground(rowBackground(index == state.searchIndex))
                            .id(index)
                        }
                    }
                    .listStyle(.sidebar)
                    .scrollContentBackground(.hidden)
                    .onChange(of: state.searchIndex) { _, index in scroll.scrollTo(index) }
                }
            }
        }
    }

    private func rowBackground(_ selected: Bool) -> some View {
        RoundedRectangle(cornerRadius: InterfaceDesign.radius)
            .fill(selected ? InterfaceDesign.selection : Color.clear)
            .padding(.horizontal, InterfaceDesign.spacing)
    }

    private func pageButton(_ page: SettingsPage) -> some View {
        Button {
            state.open(page)
            searchFocused = false
        } label: {
            Label {
                Text(page.rawValue)
            } icon: {
                Image(systemName: page.icon).foregroundStyle(state.page == page ? Color.primary : Color.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(AccessibilityID.settingsSidebar(page))
        .accessibilityAddTraits(state.page == page ? .isSelected : [])
        .listRowBackground(rowBackground(state.page == page))
    }

    private var general: some View {
        Group {
            ModuleCard("Global Shortcuts", padded: false) {
                row("Show Launcher") {
                    Button(state.hotKey.recording ? "Press shortcut" : shortcutTitle, action: state.hotKey.begin)
                }
                if let error = state.hotKey.error { StatusNote(text: error).settingsRow() }
            }
            ModuleCard("General", padded: false) {
                Toggle("Launch at login", isOn: Binding(get: { login }, set: setLogin)).jump("Launch at login", state: state)
                if let loginError { StatusNote(text: loginError).settingsRow() }
                OptionMenu("Pop to Root Search", selection: setting("popToRootTimeout", fallback: 0),
                           options: popDelays)
                    .jump("Pop to Root Search", state: state)
                OptionMenu("Escape Key Behavior",
                           selection: setting("escapeKeyBehavior", fallback: "navigateBackOrClose"), options: [
                               MenuOption("navigateBackOrClose", "Navigate back or close window"),
                               MenuOption("closeAndPopToRoot", "Close window and pop to root")
                           ])
                    .jump("Escape Key Behavior", state: state)
            }
            ModuleCard("Appearance", padded: false) {
                toggle("Show animations", "animationsEnabled", fallback: true).jump("Show animations", state: state)
            }
            ModuleCard("Calculator", padded: false) {
                OptionMenu("Number format", selection: setting("calculatorNumberStyle", fallback: "system"),
                           options: [MenuOption("system", "System"), MenuOption("english", "English")])
                    .jump("Number format", state: state)
            }
            ModuleCard("Search", padded: false) {
                toggle("Show suggestions", "launcherShowsSuggestions", fallback: true).jump("Show suggestions", state: state)
                OptionMenu("Search sensitivity", selection: setting("rootSearchSensitivity", fallback: "medium"),
                           options: [MenuOption("low", "Low"), MenuOption("medium", "Medium"), MenuOption("high", "High")])
                    .jump("Search sensitivity", state: state)
                row("Reset Ranking") {
                    if confirmRankingReset {
                        Text("Reset learned ranking?").foregroundStyle(.secondary)
                        Button("Cancel") { confirmRankingReset = false }
                        Button("Reset Ranking", role: .destructive) {
                            state.resetRanking()
                            confirmRankingReset = false
                        }
                    } else {
                        Button("Reset…") { confirmRankingReset = true }
                    }
                }
            }
        }
    }

    private var popDelays: [MenuOption<Int>] {
        [MenuOption(0, "Immediately")] + [5, 15, 30, 60, 90].map { MenuOption($0, "After \($0) seconds") }
    }

    private var shortcutTitle: String {
        state.hotKey.keycaps.isEmpty ? "Record shortcut" : state.hotKey.keycaps.joined(separator: " ")
    }

    private var island: some View {
        Group {
            ModuleCard("Island", padded: false) {
                toggle("Show in screenshots and videos", "islandShowsInCaptures", fallback: true).jump("Show in screenshots and videos", state: state)
            }
            ModuleCard("Appearance", padded: false) {
                OptionMenu("Display placement", selection: appearance("displays", fallback: "externalOnly"), options: [
                    MenuOption("externalOnly", "External displays only"),
                    MenuOption("externalElseBuiltIn", "External, else built-in"),
                    MenuOption("primaryDisplay", "Primary display")
                ]).jump("Display placement", state: state)
                OptionMenu("Resting pill size", selection: appearance("size", fallback: "compact"), options: [
                    MenuOption("compact", "Compact"), MenuOption("standard", "Standard"), MenuOption("wide", "Wide")
                ]).jump("Resting pill size", state: state)
                OptionMenu("Resting pill opacity", selection: appearance("opacity", fallback: "balanced"), options: [
                    MenuOption("subtle", "Subtle"), MenuOption("balanced", "Balanced"), MenuOption("solid", "Solid")
                ]).jump("Resting pill opacity", state: state)
                row("Reset to Defaults") {
                    Button("Reset") { preferences.save(["islandAppearance": [:]]) }
                }
            }
            IslandPagesSettings(pages: pages, preferences: preferences, state: state)
        }
    }

    private var smallTools: some View {
        ModuleCard("Timer", padded: false) {
            toggle("Island Timer", "islandTimerEnabled", fallback: true).jump("Island Timer", state: state)
        }
    }

    private var catalogue: some View {
        SettingsCatalogue(state: state, preferences: preferences)
    }

    private var about: some View {
        Group {
            ModuleCard {
                HStack(spacing: InterfaceDesign.spacing * 2) {
                    Image(nsImage: NSApplication.shared.applicationIconImage).resizable()
                        .frame(width: InterfaceDesign.rowIcon * 2, height: InterfaceDesign.rowIcon * 2)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 0) {
                        Text("Islandcast").font(.title2.weight(.semibold))
                        if let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String {
                            Text("Version \(version)").foregroundStyle(.secondary)
                        }
                    }
                }
            }
            ModuleCard("Links", padded: false) {
                HStack(spacing: InterfaceDesign.spacing) {
                    Text("Source code")
                    Spacer(minLength: InterfaceDesign.spacing)
                    if let source = URL(string: "https://github.com/Kaczor-Labs/islandcast") {
                        Button("Open", systemImage: "arrow.up.right") { openURL(source) }
                    }
                }
                .settingsRow()
            }
            .jumpCard("Links", state: state)
        }
    }

    private func row<Control: View>(_ title: String, @ViewBuilder _ control: () -> Control) -> some View {
        HStack(spacing: InterfaceDesign.spacing) {
            Text(title)
            Spacer(minLength: InterfaceDesign.spacing)
            control()
        }
        .jump(title, state: state)
    }

    private func setLogin(_ enabled: Bool) {
        do {
            if enabled { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            loginError = SMAppService.mainApp.status == .requiresApproval ? "Approve Islandcast in Login Items." : nil
        } catch {
            loginError = error.localizedDescription
        }
        login = SMAppService.mainApp.status == .enabled
    }

    private func setting<T>(_ key: String, fallback: T) -> Binding<T> {
        Binding(get: { preferences.values[key] as? T ?? fallback }, set: { preferences.save([key: $0]) })
    }

    private func toggle(_ title: String, _ key: String, fallback: Bool) -> some View {
        Toggle(title, isOn: setting(key, fallback: fallback)).accessibilityIdentifier(AccessibilityID.settingsToggle(key))
    }

    private func appearance(_ key: String, fallback: String) -> Binding<String> {
        Binding(get: { preferences.appearance[key] as? String ?? fallback }, set: { preferences.setAppearance(key, $0) })
    }
}

extension View {
    // One row of a settings card: the same inset and height whatever control it holds.
    func settingsRow() -> some View {
        padding(InterfaceDesign.spacing)
            .frame(minHeight: InterfaceDesign.controlHeight + 2 * InterfaceDesign.spacing)
    }

    func jump(_ title: String, state: SettingsState) -> some View {
        settingsRow()
            .background(state.highlight == title ? InterfaceDesign.highlight : Color.clear,
                        in: RoundedRectangle(cornerRadius: RoleTokens.settingsHighlightRadius))
            .id(title)
    }

    // A whole card as a search target: its edge lights up, and it keeps the place of every other card.
    func jumpCard(_ title: String, state: SettingsState) -> some View {
        overlay {
            if state.highlight == title {
                RoundedRectangle(cornerRadius: InterfaceDesign.radius)
                    .strokeBorder(InterfaceDesign.focus, lineWidth: InterfaceDesign.hairlineWidth)
            }
        }
        .id(title)
    }
}

struct IslandPagesSettings: View {
    let pages: IslandPages
    let preferences: Preferences
    let state: SettingsState
    @State private var city = ""
    @State private var symbols = ""

    var body: some View {
        Group {
            ModuleCard("Pages", padded: false) {
                toggle("System Monitor", "systemMonitorEnabled", fallback: false).jump("System Monitor", state: state)
                toggle("Music Player in Island", "musicPlayerEnabled", fallback: false).jump("Music Player in Island", state: state)
                Toggle("Island Alarms", isOn: Binding(get: { pages.alarms.enabled }, set: {
                    pages.alarmSettings(enabled: $0, sound: pages.alarms.reply?.sound ?? true)
                })).jump("Island Alarms", state: state)
                Toggle("Play a sound", isOn: Binding(get: { pages.alarms.reply?.sound ?? true }, set: {
                    pages.alarmSettings(enabled: pages.alarms.enabled, sound: $0)
                })).settingsRow()
                Toggle("Day in the Island", isOn: Binding(get: { pages.day.enabled }, set: pages.day.setEnabled))
                    .jump("Day in the Island", state: state)
            }
            ModuleCard("Day", padded: false) {
                HStack(spacing: InterfaceDesign.spacing) {
                    InputField("City", text: $city).onSubmit { pages.day.searchCity(city) }
                    Button("Find City") { pages.day.searchCity(city) }.controlSize(.large)
                }.jump("City", state: state)
                if let error = pages.day.cityError { StatusNote(text: error).settingsRow() }
                HStack(spacing: InterfaceDesign.spacing) {
                    InputField("Market symbols", text: $symbols).onSubmit { pages.day.saveSymbols(symbols) }
                    Button("Save Symbols") { pages.day.saveSymbols(symbols) }.controlSize(.large)
                }.jump("Symbols", state: state)
                HStack(spacing: InterfaceDesign.spacing) {
                    Text("Calendar Access")
                    Spacer(minLength: InterfaceDesign.spacing)
                    Button("Grant Access…") { pages.day.grantCalendarAccess() }
                }.jump("Calendar Access", state: state)
            }
            .onAppear {
                city = pages.day.reply?.city ?? ""
                symbols = pages.day.reply?.symbols ?? ""
            }
            .onChange(of: pages.day.reply?.city) { _, value in city = value ?? "" }
            ModuleCard("System Notices", padded: false) {
                Toggle("Low battery", isOn: notice("batteryEnabled", fallback: true)).jump("Low battery", state: state)
                OptionMenu("Battery threshold", selection: notice("batteryPercent", fallback: 15),
                           options: [5, 10, 15, 20, 25, 30].map { MenuOption($0, "\($0)%") })
                    .settingsRow()
                Toggle("Low disk space", isOn: notice("diskEnabled", fallback: true)).jump("Low disk space", state: state)
                OptionMenu("Free disk space threshold", selection: notice("diskFloorGb", fallback: 20),
                           options: [5, 10, 20, 30, 50, 100].map { MenuOption($0, "\($0) GB") })
                    .settingsRow()
            }
        }
    }

    private func setting(_ key: String, fallback: Bool) -> Binding<Bool> {
        Binding(get: { preferences.values[key] as? Bool ?? fallback }, set: { preferences.save([key: $0]) })
    }

    private func toggle(_ title: String, _ key: String, fallback: Bool) -> some View {
        Toggle(title, isOn: setting(key, fallback: fallback)).accessibilityIdentifier(AccessibilityID.settingsToggle(key))
    }

    private func notice<T>(_ key: String, fallback: T) -> Binding<T> {
        Binding(get: { (preferences.values["systemNotices"] as? [String: Any])?[key] as? T ?? fallback }, set: {
            var values = preferences.values["systemNotices"] as? [String: Any] ?? [:]
            values[key] = $0
            preferences.save(["systemNotices": values])
        })
    }
}
