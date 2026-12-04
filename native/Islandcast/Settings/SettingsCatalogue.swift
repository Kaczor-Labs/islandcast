import SwiftUI

struct SettingsCatalogue: View {
    @Bindable var state: SettingsState
    let preferences: Preferences

    var body: some View {
        let category = state.page.category
        let title = "Enable \(state.page.rawValue)"
        let items = state.launcher.items(category, query: state.filter)
        Section {
            Toggle(title, isOn: Binding(get: { items.enabled }, set: {
                state.launcher.update("category", ["category": category, "enabled": $0])
            })).jump(title, state: state)
            TextField("Filter", text: $state.filter).disabled(!items.enabled)
        } header: {
            Text(state.page.rawValue)
        }
        Section {
            ForEach(items.items) { row in
                SettingsItem(row: row, launcher: state.launcher)
                    .jump(row.title, state: state)
            }
            .disabled(!items.enabled)
        } header: {
            Text("Items").monospacedDigit()
        } footer: {
            Text("\(items.items.count) items").monospacedDigit()
        }
        if state.page == .applications {
            Section {
                ForEach(state.launcher.scopes, id: \.self) { path in
                    HStack {
                        Text(path).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Button {
                            preferences.save(["launcherSearchScopes": state.launcher.scopes.filter { $0 != path }])
                        } label: {
                            Image(systemName: "minus.circle").accessibilityLabel("Remove \(path)")
                        }
                        .buttonStyle(.borderless)
                        .help("Remove search scope")
                    }
                }
                HStack {
                    Spacer()
                    Button("Add Scope…", action: addScope)
                    Button("Restore Defaults") { preferences.save(["launcherSearchScopes": NSNull()]) }
                }
            } header: {
                Text("Search scopes").jump("Search Scopes", state: state)
            }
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
        HStack {
            LauncherRowView(row: row)
            TextField("Alias", text: $alias)
                .labelsHidden()
                .textFieldStyle(.roundedBorder)
                .frame(maxWidth: 120)
                .focused($focused)
                .onSubmit(save)
                .onChange(of: focused) { _, active in if !active { save() } }
                .onExitCommand { alias = lastSave; focused = false }
            Toggle("Show in launcher", isOn: Binding(get: { row.visible ?? true }, set: {
                launcher.update("visible", ["id": row.id, "visible": $0])
            }))
            .labelsHidden()
            .toggleStyle(.checkbox)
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
