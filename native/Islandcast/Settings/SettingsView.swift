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
            sidebar.frame(width: 232)
                .background { InterfaceSurface(fill: RoleTokens.settingsSurface, roundness: 0) }
            Divider()
            detail
        }
        .tint(InterfaceDesign.outline)
        .onChange(of: state.focusRevision) { _, _ in searchFocused = true }
    }

    private var detail: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button(action: state.goBack) { Image(systemName: "chevron.left").accessibilityLabel("Back") }
                    .help("Back").disabled(!state.canGoBack)
                Button(action: state.goForward) { Image(systemName: "chevron.right").accessibilityLabel("Forward") }
                    .help("Forward").disabled(!state.canGoForward)
                Text(state.page.rawValue).font(.headline)
                Spacer()
            }
            .buttonStyle(.borderless)
            .padding(.horizontal, 20)
            .padding(.vertical, RoleTokens.cardPadding)
            Divider()
            ScrollViewReader { scroll in
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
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
                            SettingsSection { Text(warning).font(.callout).foregroundStyle(InterfaceDesign.warn) }
                        }
                    }
                    .frame(maxWidth: 680)
                    .padding(24)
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
        .background(RoleTokens.settingsSurface)
    }

    private var sidebar: some View {
        VStack(spacing: 0) {
            HStack(spacing: RoleTokens.rowVerticalPadding) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
                TextField("Search Settings", text: $state.query)
                    .textFieldStyle(.plain)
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
            .padding(.horizontal, 8)
            .padding(.vertical, RoleTokens.rowVerticalPadding)
            .background {
                let shape = RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius, style: .continuous)
                shape.fill(InterfaceDesign.cardFill)
                    .overlay(shape.strokeBorder(searchFocused ? InterfaceDesign.outline : InterfaceDesign.cardOutline))
            }
            .padding(RoleTokens.cardPadding)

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
                            Button {
                                state.open(result)
                                searchFocused = false
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(result.title)
                                    Text(result.breadcrumb).font(.caption).foregroundStyle(.secondary)
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.vertical, 4)
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .listRowBackground(SelectionFill(selected: index == state.searchIndex).padding(.horizontal, 8))
                            .accessibilityAddTraits(index == state.searchIndex ? .isSelected : [])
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

    private func pageButton(_ page: SettingsPage) -> some View {
        Button {
            state.open(page)
            searchFocused = false
        } label: {
            Label(page.rawValue, systemImage: page.icon)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 2)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(AccessibilityID.settingsSidebar(page))
        .accessibilityAddTraits(state.page == page ? .isSelected : [])
        .listRowBackground(SelectionFill(selected: state.page == page).padding(.horizontal, 8))
    }

    private var general: some View {
        Group {
            SettingsSection("Global shortcuts") {
                row("Show Launcher") {
                    Button(state.hotKey.recording ? "Press shortcut" : shortcutTitle, action: state.hotKey.begin)
                }
                if let error = state.hotKey.error { Text(error).font(.callout).foregroundStyle(InterfaceDesign.warn) }
            }
            SettingsSection("General") {
                Toggle("Launch at login", isOn: Binding(get: { login }, set: setLogin)).jump("Launch at login", state: state)
                if let loginError { Text(loginError).font(.callout) }
                Picker("Pop to Root Search", selection: setting("popToRootTimeout", fallback: 0)) {
                    Text("Immediately").tag(0)
                    ForEach([5, 15, 30, 60, 90], id: \.self) { Text("After \($0) seconds").tag($0) }
                }.jump("Pop to Root Search", state: state)
                Picker("Escape Key Behavior", selection: setting("escapeKeyBehavior", fallback: "navigateBackOrClose")) {
                    Text("Navigate back or close window").tag("navigateBackOrClose")
                    Text("Close window and pop to root").tag("closeAndPopToRoot")
                }.jump("Escape Key Behavior", state: state)
            }
            SettingsSection("Appearance") {
                toggle("Show animations", "animationsEnabled", fallback: true).jump("Show animations", state: state)
            }
            SettingsSection("Calculator") {
                Picker("Number format", selection: setting("calculatorNumberStyle", fallback: "system")) {
                    Text("System").tag("system")
                    Text("English").tag("english")
                }.jump("Number format", state: state)
            }
            SettingsSection("Search") {
                toggle("Show suggestions", "launcherShowsSuggestions", fallback: true).jump("Show suggestions", state: state)
                Picker("Search sensitivity", selection: setting("rootSearchSensitivity", fallback: "medium")) {
                    Text("Low").tag("low")
                    Text("Medium").tag("medium")
                    Text("High").tag("high")
                }.jump("Search sensitivity", state: state)
            }
            SettingsSection("Ranking") {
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
            SettingsSection("Island") {
                toggle("Show in screenshots and videos", "islandShowsInCaptures", fallback: true).jump("Show in screenshots and videos", state: state)
            }
            SettingsSection("Appearance") {
                Picker("Display placement", selection: appearance("displays", fallback: "externalOnly")) {
                    Text("External displays only").tag("externalOnly")
                    Text("External, else built-in").tag("externalElseBuiltIn")
                    Text("Primary display").tag("primaryDisplay")
                }.jump("Display placement", state: state)
                Picker("Resting pill size", selection: appearance("size", fallback: "compact")) {
                    Text("Compact").tag("compact")
                    Text("Standard").tag("standard")
                    Text("Wide").tag("wide")
                }.jump("Resting pill size", state: state)
                Picker("Resting pill opacity", selection: appearance("opacity", fallback: "balanced")) {
                    Text("Subtle").tag("subtle")
                    Text("Balanced").tag("balanced")
                    Text("Solid").tag("solid")
                }.jump("Resting pill opacity", state: state)
                HStack {
                    Text("Appearance")
                    Spacer()
                    Button("Reset to Defaults") { preferences.save(["islandAppearance": [:]]) }
                }
                .jump("Reset to Defaults", state: state)
            }
            IslandPagesSettings(pages: pages, preferences: preferences, state: state)
        }
    }

    private var smallTools: some View {
        SettingsSection("Timer") {
            toggle("Island Timer", "islandTimerEnabled", fallback: true).jump("Island Timer", state: state)
        }
    }

    private var catalogue: some View {
        SettingsCatalogue(state: state, preferences: preferences)
    }

    private var about: some View {
        SettingsSection("Links") {
            HStack {
                Text("Islandcast").font(.title2)
                Spacer()
                if let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String {
                    Text(version).monospacedDigit()
                }
            }
            Link("Source code", destination: URL(string: "https://github.com/Kaczor-Labs/islandcast")!)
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

struct SettingsSection<Content: View>: View {
    private let title: String?
    private let footer: String?
    private let content: Content

    init(_ title: String? = nil, footer: String? = nil, @ViewBuilder content: () -> Content) {
        self.title = title
        self.footer = footer
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: RoleTokens.rowVerticalPadding) {
            if let title {
                Text(title).font(.headline)
            }
            IslandCard {
                VStack(alignment: .leading, spacing: RoleTokens.cardPadding) {
                    content
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let footer {
                Text(footer)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
        }
    }
}

extension View {
    func jump(_ title: String, state: SettingsState) -> some View {
        padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(state.highlight == title ? InterfaceDesign.highlight : .clear,
                        in: RoundedRectangle(cornerRadius: RoleTokens.settingsHighlightRadius, style: .continuous))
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
            SettingsSection("Pages") {
                toggle("System Monitor", "systemMonitorEnabled", fallback: false).jump("System Monitor", state: state)
                toggle("Music Player in Island", "musicPlayerEnabled", fallback: false).jump("Music Player in Island", state: state)
                Toggle("Island Alarms", isOn: Binding(get: { pages.alarms.enabled }, set: {
                    pages.alarmSettings(enabled: $0, sound: pages.alarms.reply?.sound ?? true)
                })).jump("Island Alarms", state: state)
                Toggle("Play a sound", isOn: Binding(get: { pages.alarms.reply?.sound ?? true }, set: {
                    pages.alarmSettings(enabled: pages.alarms.enabled, sound: $0)
                }))
                Toggle("Day in the Island", isOn: Binding(get: { pages.day.enabled }, set: pages.day.setEnabled))
                    .jump("Day in the Island", state: state)
            }
            SettingsSection("Day") {
                HStack {
                    TextField("City", text: $city).onSubmit { pages.day.searchCity(city) }
                    Button("Find City") { pages.day.searchCity(city) }
                }.jump("City", state: state)
                if let error = pages.day.cityError { Text(error).foregroundStyle(.secondary) }
                HStack {
                    TextField("Market symbols", text: $symbols).onSubmit { pages.day.saveSymbols(symbols) }
                    Button("Save Symbols") { pages.day.saveSymbols(symbols) }
                }.jump("Symbols", state: state)
                HStack {
                    Text("Calendar access")
                    Spacer()
                    Button("Grant Access…") { pages.day.grantCalendarAccess() }
                }
                .jump("Calendar Access", state: state)
            }
            SettingsSection("System notices") {
                Toggle("Low battery", isOn: notice("batteryEnabled", fallback: true)).jump("Low battery", state: state)
                Picker("Battery threshold", selection: notice("batteryPercent", fallback: 15)) {
                    ForEach([5, 10, 15, 20, 25, 30], id: \.self) { Text("\($0)%").tag($0) }
                }
                Toggle("Low disk space", isOn: notice("diskEnabled", fallback: true)).jump("Low disk space", state: state)
                Picker("Free disk space threshold", selection: notice("diskFloorGb", fallback: 20)) {
                    ForEach([5, 10, 20, 30, 50, 100], id: \.self) { Text("\($0) GB").tag($0) }
                }
            }
        }
        .onAppear {
            city = pages.day.reply?.city ?? ""
            symbols = pages.day.reply?.symbols ?? ""
        }
        .onChange(of: pages.day.reply?.city) { _, value in city = value ?? "" }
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
