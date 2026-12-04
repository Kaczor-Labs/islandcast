import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @Bindable var state: SettingsState
    let preferences: Preferences
    let pages: IslandPages
    let text: TextHost
    let backup: BackupPageState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var searchFocused: Bool
    @State private var login = SMAppService.mainApp.status == .enabled
    @State private var loginError: String?
    @State private var confirmRankingReset = false

    var body: some View {
        HStack(spacing: 0) {
            sidebar
                .frame(width: 232)
                .background(InterfaceDesign.chromeSurface)
            HairlineDivider(vertical: true)
            VStack(spacing: 0) {
                HStack(spacing: InterfaceDesign.spaceSM) {
                    Button(action: state.goBack) {
                        Image(systemName: "chevron.left")
                            .accessibilityHidden(true)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Back")
                    .help("Back")
                    .disabled(!state.canGoBack)
                    Button(action: state.goForward) {
                        Image(systemName: "chevron.right")
                            .accessibilityHidden(true)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Forward")
                    .help("Forward")
                    .disabled(!state.canGoForward)
                    Image(systemName: state.page.icon)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                    Text(state.page.rawValue).font(.headline)
                    Spacer()
                }
                .padding(.horizontal, InterfaceDesign.spaceLG)
                .frame(height: PanelLayout.searchHeight)
                HairlineDivider()
                ScrollViewReader { scroll in
                    ScrollView {
                        VStack(alignment: .leading, spacing: InterfaceDesign.spaceLG) {
                            switch state.page {
                            case .general: general
                            case .island: island
                            case .applications, .actions: catalogue
                            case .smallTools: smallTools
                            case .clipboard, .quicklinks, .snippets: TextSettings(host: text, state: state)
                            case .backup: BackupPage(backup: backup, state: state)
                            case .about: about
                            }
                            if let warning = preferences.warning {
                                HStack(spacing: InterfaceDesign.spaceSM) {
                                    Image(systemName: "exclamationmark.triangle")
                                        .foregroundStyle(InterfaceDesign.statusWarning)
                                        .accessibilityHidden(true)
                                    Text(warning).font(.callout).foregroundStyle(.secondary)
                                }
                            }
                        }
                        .frame(maxWidth: 680)
                        .padding(InterfaceDesign.spaceXL)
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
        .background {
            InterfaceSurface(fill: RoleTokens.settingsSurface, roundness: 0, glass: false)
        }
        .tint(InterfaceDesign.accent)
        .onChange(of: state.focusRevision) { _, _ in searchFocused = true }
    }

    private var sidebar: some View {
        VStack(spacing: 0) {
            TextField("Search Settings", text: $state.query)
                .textFieldStyle(.roundedBorder)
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
                .padding(InterfaceDesign.spaceMD)

            if state.query.isEmpty {
                List {
                    Section("General") {
                        pageButton(.general)
                        pageButton(.island)
                    }
                    Section("Launcher") {
                        pageButton(.applications)
                        pageButton(.actions)
                        pageButton(.quicklinks)
                    }
                    Section("Features") {
                        pageButton(.clipboard)
                        pageButton(.snippets)
                        pageButton(.smallTools)
                    }
                    Section("Advanced") {
                        pageButton(.backup)
                        pageButton(.about)
                    }
                }
                .listStyle(.sidebar)
                .scrollContentBackground(.hidden)
            } else {
                ScrollViewReader { scroll in
                    List {
                        ForEach(Array(state.results.enumerated()), id: \.element.id) { index, result in
                            let selected = index == state.searchIndex
                            Button {
                                state.open(result)
                                searchFocused = false
                            } label: {
                                VStack(alignment: .leading, spacing: InterfaceDesign.spaceXS) {
                                    Text(result.title)
                                        .font(.body.weight(selected ? .medium : .regular))
                                    Text(result.displayBreadcrumb)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.vertical, InterfaceDesign.spaceXS)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .listRowBackground(
                                RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                                    .fill(selected ? InterfaceDesign.selection : .clear)
                                    .overlay {
                                        if selected {
                                            RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                                                .strokeBorder(InterfaceDesign.selectionBorder, lineWidth: InterfaceDesign.hairlineWidth)
                                        }
                                    }
                            )
                            .id(index)
                        }
                    }
                    .scrollContentBackground(.hidden)
                    .onChange(of: state.searchIndex) { _, index in scroll.scrollTo(index) }
                }
            }
        }
    }

    private func pageButton(_ page: SettingsPage) -> some View {
        let selected = state.page == page
        return Button {
            state.open(page)
            searchFocused = false
        } label: {
            Label(page.rawValue, systemImage: page.icon)
                .font(.body.weight(selected ? .medium : .regular))
                .foregroundStyle(selected ? .primary : .secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(AccessibilityID.settingsSidebar(page))
        .listRowBackground(
            RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                .fill(selected ? InterfaceDesign.selection : .clear)
                .overlay {
                    if selected {
                        RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                            .strokeBorder(InterfaceDesign.selectionBorder, lineWidth: InterfaceDesign.hairlineWidth)
                    }
                }
        )
    }

    private var general: some View {
        Group {
            ModuleCard("Global shortcuts") {
                row("Show Launcher") {
                    Button(state.hotKey.recording ? "Press shortcut" : shortcutTitle, action: state.hotKey.begin)
                }
                if let error = state.hotKey.error {
                    Text(error).font(.callout).foregroundStyle(.secondary)
                }
            }
            ModuleCard("General") {
                Toggle("Launch at login", isOn: Binding(get: { login }, set: setLogin)).jump("Launch at login", state: state)
                if let loginError { Text(loginError).font(.callout).foregroundStyle(.secondary) }
                HairlineDivider()
                Picker("Pop to Root Search", selection: setting("popToRootTimeout", fallback: 0)) {
                    Text("Immediately").tag(0)
                    ForEach([5, 15, 30, 60, 90], id: \.self) { Text("After \($0) seconds").tag($0) }
                }.jump("Pop to Root Search", state: state)
                HairlineDivider()
                Picker("Escape Key Behavior", selection: setting("escapeKeyBehavior", fallback: "navigateBackOrClose")) {
                    Text("Navigate back or close window").tag("navigateBackOrClose")
                    Text("Close window and pop to root").tag("closeAndPopToRoot")
                }.jump("Escape Key Behavior", state: state)
            }
            ModuleCard("Appearance") {
                toggle("Show animations", "animationsEnabled", fallback: true).jump("Show animations", state: state)
            }
            ModuleCard("Calculator") {
                Picker("Number format", selection: setting("calculatorNumberStyle", fallback: "system")) {
                    Text("System").tag("system")
                    Text("English").tag("english")
                }.jump("Number format", state: state)
            }
            ModuleCard("Search") {
                toggle("Show suggestions", "launcherShowsSuggestions", fallback: true).jump("Show suggestions", state: state)
                HairlineDivider()
                Picker("Search sensitivity", selection: setting("rootSearchSensitivity", fallback: "medium")) {
                    Text("Low").tag("low")
                    Text("Medium").tag("medium")
                    Text("High").tag("high")
                }.jump("Search sensitivity", state: state)
                HairlineDivider()
                HStack {
                    Text("Learned ranking")
                    Spacer()
                    Button("Reset Ranking") { confirmRankingReset = true }
                }
                .jump("Reset Ranking", state: state)
                .confirmationDialog("Reset learned ranking?", isPresented: $confirmRankingReset) {
                    Button("Reset Ranking", role: .destructive) { state.resetRanking() }
                }
            }
        }
    }

    private var shortcutTitle: String {
        state.hotKey.keycaps.isEmpty ? "Record shortcut" : state.hotKey.keycaps.joined(separator: " ")
    }

    private var island: some View {
        Group {
            ModuleCard("Island") {
                toggle("Show in screenshots and videos", "islandShowsInCaptures", fallback: true).jump("Show in screenshots and videos", state: state)
            }
            ModuleCard("Appearance") {
                Picker("Display placement", selection: appearance("displays", fallback: "externalOnly")) {
                    Text("External displays only").tag("externalOnly")
                    Text("External, else built-in").tag("externalElseBuiltIn")
                    Text("Primary display").tag("primaryDisplay")
                }.jump("Display placement", state: state)
                HairlineDivider()
                Picker("Resting pill size", selection: appearance("size", fallback: "compact")) {
                    Text("Compact").tag("compact")
                    Text("Standard").tag("standard")
                    Text("Wide").tag("wide")
                }.jump("Resting pill size", state: state)
                HairlineDivider()
                Picker("Resting pill opacity", selection: appearance("opacity", fallback: "balanced")) {
                    Text("Subtle").tag("subtle")
                    Text("Balanced").tag("balanced")
                    Text("Solid").tag("solid")
                }.jump("Resting pill opacity", state: state)
                HairlineDivider()
                HStack {
                    Spacer()
                    Button("Reset to Defaults") { preferences.save(["islandAppearance": [:]]) }
                }
                .jump("Reset to Defaults", state: state)
            }
            IslandPagesSettings(pages: pages, preferences: preferences, state: state)
        }
    }

    private var smallTools: some View {
        ModuleCard("Timer") {
            toggle("Island Timer", "islandTimerEnabled", fallback: true).jump("Island Timer", state: state)
        }
    }

    private var catalogue: some View {
        SettingsCatalogue(state: state, preferences: preferences)
    }

    private var about: some View {
        ModuleCard("About") {
            VStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
                HStack(alignment: .firstTextBaseline, spacing: InterfaceDesign.spaceSM) {
                    Text("Islandcast").font(.title2.weight(.semibold))
                    if let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String {
                        StatusChip(text: version)
                    }
                }
                HairlineDivider()
                Link("Source code", destination: URL(string: "https://github.com/Kaczor-Labs/islandcast")!)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .jump("Links", state: state)
    }

    private func row<Control: View>(_ title: String, @ViewBuilder _ control: () -> Control) -> some View {
        HStack {
            Text(title)
            Spacer()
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
    func jump(_ title: String, state: SettingsState) -> some View {
        let lit = state.highlight == title
        return padding(InterfaceDesign.spaceSM)
            .background(lit ? InterfaceDesign.highlight : .clear,
                        in: RoundedRectangle(cornerRadius: RoleTokens.settingsHighlightRadius))
            .overlay {
                if lit {
                    RoundedRectangle(cornerRadius: RoleTokens.settingsHighlightRadius)
                        .strokeBorder(InterfaceDesign.selectionBorder, lineWidth: InterfaceDesign.hairlineWidth)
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
            ModuleCard("Pages") {
                toggle("System Monitor", "systemMonitorEnabled", fallback: false).jump("System Monitor", state: state)
                HairlineDivider()
                toggle("Music Player in Island", "musicPlayerEnabled", fallback: false).jump("Music Player in Island", state: state)
                HairlineDivider()
                Toggle("Island Alarms", isOn: Binding(get: { pages.alarms.enabled }, set: {
                    pages.alarmSettings(enabled: $0, sound: pages.alarms.reply?.sound ?? true)
                })).jump("Island Alarms", state: state)
                Toggle("Play a sound", isOn: Binding(get: { pages.alarms.reply?.sound ?? true }, set: {
                    pages.alarmSettings(enabled: pages.alarms.enabled, sound: $0)
                }))
                .disabled(!pages.alarms.enabled)
                HairlineDivider()
                Toggle("Day in the Island", isOn: Binding(get: { pages.day.enabled }, set: pages.day.setEnabled))
                    .jump("Day in the Island", state: state)
            }
            ModuleCard("Day") {
                HStack(spacing: InterfaceDesign.spaceSM) {
                    TextField("City", text: $city)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { pages.day.searchCity(city) }
                    Button("Find city") { pages.day.searchCity(city) }
                }.jump("City", state: state)
                if let error = pages.day.cityError { Text(error).font(.callout).foregroundStyle(.secondary) }
                HairlineDivider()
                HStack(spacing: InterfaceDesign.spaceSM) {
                    TextField("Market symbols", text: $symbols)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { pages.day.saveSymbols(symbols) }
                    Button("Save symbols") { pages.day.saveSymbols(symbols) }
                }.jump("Symbols", state: state)
                HairlineDivider()
                HStack {
                    Text("Calendar access")
                    Spacer()
                    Button("Grant access…") { pages.day.grantCalendarAccess() }
                }.jump("Calendar Access", state: state)
            }
            .onAppear {
                city = pages.day.reply?.city ?? ""
                symbols = pages.day.reply?.symbols ?? ""
            }
            .onChange(of: pages.day.reply?.city) { _, value in city = value ?? "" }
            ModuleCard("System notices") {
                Toggle("Low battery", isOn: notice("batteryEnabled", fallback: true)).jump("Low battery", state: state)
                Picker("Battery threshold", selection: notice("batteryPercent", fallback: 15)) {
                    ForEach([5, 10, 15, 20, 25, 30], id: \.self) { Text("\($0)%").tag($0) }
                }
                HairlineDivider()
                Toggle("Low disk space", isOn: notice("diskEnabled", fallback: true)).jump("Low disk space", state: state)
                Picker("Free disk space threshold", selection: notice("diskFloorGb", fallback: 20)) {
                    ForEach([5, 10, 20, 30, 50, 100], id: \.self) { Text("\($0) GB").tag($0) }
                }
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
