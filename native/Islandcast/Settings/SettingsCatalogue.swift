import SwiftUI

struct SettingsCatalogue: View {
    @Bindable var state: SettingsState
    let preferences: Preferences

    var body: some View {
        let category = state.page.category
        let title = "Enable \(state.page.rawValue)"
        let items = state.launcher.items(category, query: state.filter)
        ModuleCard(state.page.rawValue, padded: false) {
            Toggle(title, isOn: Binding(get: { items.enabled }, set: {
                state.launcher.update("category", ["category": category, "enabled": $0])
            })).jump(title, state: state)
            InputField("Filter", text: $state.filter).disabled(!items.enabled)
                .padding(InterfaceDesign.spacing)
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(items.items) { row in
                    SettingsItem(row: row, launcher: state.launcher)
                        .jump(row.title, state: state)
                }
            }
            .disabled(!items.enabled)
        }
        if state.page == .applications {
            ModuleCard("Search Scopes", padded: false) {
                ForEach(state.launcher.scopes, id: \.self) { path in
                    HStack(spacing: InterfaceDesign.spacing) {
                        Text(path).lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: InterfaceDesign.spacing)
                        Button {
                            preferences.save(["launcherSearchScopes": state.launcher.scopes.filter { $0 != path }])
                        } label: { Image(systemName: "minus") }
                        .help("Remove search scope")
                        .accessibilityLabel("Remove search scope")
                    }
                    .settingsRow()
                }
                HStack(spacing: InterfaceDesign.spacing) {
                    Button("Add Scope…", action: addScope)
                    Button("Restore Defaults") { preferences.save(["launcherSearchScopes": NSNull()]) }
                }
                .settingsRow()
            }
            .jumpCard("Search Scopes", state: state)
            .disabled(!items.enabled)
        }
    }

    private func addScope() {
        let open = NSOpenPanel()
        open.canChooseDirectories = true
        open.canChooseFiles = true
        open.treatsFilePackagesAsDirectories = false
        open.allowsMultipleSelection = true
        open.begin { response in
            guard response == .OK else { return }
            let paths = open.urls.filter { $0.hasDirectoryPath || $0.pathExtension.lowercased() == "app" }
                .map { ($0.path as NSString).abbreviatingWithTildeInPath }
            var seen = Set<String>()
            preferences.save(["launcherSearchScopes": (state.launcher.scopes + paths).filter { seen.insert($0).inserted }])
        }
    }
}

private struct SettingsItem: View {
    let row: LauncherRow
    let launcher: Launcher
    @FocusState private var focused: Bool
    @State private var alias = ""
    @State private var lastSave = ""

    var body: some View {
        HStack(spacing: InterfaceDesign.spacing) {
            LauncherRowView(row: row, inset: false)
            TextField("Alias", text: $alias, prompt: .placeholder("Alias"))
                .textFieldStyle(.plain)
                .fieldInk(empty: alias.isEmpty)
                .frame(maxWidth: 120)
                .focused($focused)
                .onSubmit(save)
                .onChange(of: focused) { _, active in if !active { save() } }
                .onExitCommand { alias = lastSave; focused = false }
                .inputSurface(focused: focused)
            Toggle("Show in launcher", isOn: Binding(get: { row.visible ?? true }, set: {
                launcher.update("visible", ["id": row.id, "visible": $0])
            }))
            .toggleStyle(.islandCheckbox)
            .help("Show in launcher")
            .accessibilityLabel("Show \(row.title) in launcher")
        }
        .onAppear {
            alias = row.alias ?? ""
            lastSave = alias
        }
    }

    private func save() {
        guard alias != lastSave else { return }
        lastSave = alias
        launcher.update("alias", ["id": row.id, "alias": alias])
    }
}
