import SwiftUI

struct LauncherView: View {
    let launcher: Launcher
    let editor: SearchEditor
    let pushes: PushBoard
    var waiting: Bool
    var showSearch: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            if waiting {
                waitingPage
            } else if let output = launcher.scriptOutput {
                VStack(spacing: 0) {
                    IslandPageHeader(title: output.title, back: launcher.closeScriptOutput)
                    if let text = output.text {
                        ScrollView {
                            Text(text).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading).padding(8)
                        }
                    } else {
                        ProgressView()
                    }
                }
                .onExitCommand(perform: launcher.closeScriptOutput)
            } else if let features = launcher.features, features.active {
                if features.form == nil {
                    searchBar
                    Divider()
                }
                TextItemsView(host: features)
            } else {
                searchBar
                if !launcher.screen.compact || launcher.prompt != nil || launcher.error != nil {
                    Divider()
                    content
                    Divider()
                    footer
                }
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.horizontal, 12)
    }

    private var searchBar: some View {
        let page = launcher.features?.page
        let query = page == nil ? launcher.screen.query : launcher.features?.query ?? ""
        return HStack(spacing: 10) {
            if page != nil {
                Button { launcher.features?.back() } label: { Image(systemName: "chevron.left") }
                    .buttonStyle(.borderless)
                    .help("Back")
            } else {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            }
            ZStack(alignment: .leading) {
                if query.isEmpty {
                    Text(page.map { "Search \($0.rawValue)" } ?? (launcher.screen.menu == nil ? "Search" : "Search actions"))
                        .foregroundStyle(.secondary)
                        .padding(.leading, 5)
                        .allowsHitTesting(false)
                }
                EditorView(editor: editor, query: query)
                    .frame(height: 25)
            }
        }
        .padding(.horizontal, 4)
        .frame(height: PanelLayout.searchHeight)
    }

    @ViewBuilder
    private var content: some View {
        if let prompt = launcher.prompt {
            VStack(alignment: .leading, spacing: 12) {
                Text(prompt.title).font(.headline)
                Text(prompt.message).foregroundStyle(.secondary)
                HStack {
                    Button("Cancel") { launcher.cancel() }
                    Button(prompt.button, role: .destructive) { launcher.confirm() }
                }
            }
            .padding()
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } else if let menu = launcher.screen.menu {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        if let header = menu.header { Text(header).font(.headline).padding(8) }
                        ForEach(Array(menu.items.enumerated()), id: \.offset) { index, item in
                            if item.divider { Divider() }
                            Button {
                                launcher.update("menu_row", ["row": index])
                            } label: {
                                HStack {
                                    Label(item.title, systemImage: item.symbol)
                                    Spacer()
                                    if let shortcut = item.shortcut { Keycap(title: shortcut) }
                                }
                                .padding(8)
                                .background(index == menu.selection ? InterfaceDesign.selection : .clear,
                                            in: RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius))
                            }
                            .buttonStyle(.plain)
                            .disabled(!item.enabled)
                            .id(index)
                        }
                    }
                    .padding(.vertical, 6)
                }
                .onChange(of: menu.selection) { _, value in scroll.scrollTo(value) }
            }
        } else {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        Color.clear.frame(height: 0).id("top")
                        ForEach(launcher.screen.rows) { row in
                            if let index = row.row {
                                Button {
                                    launcher.update("row", ["row": index])
                                } label: {
                                    LauncherRowView(row: row, selected: index == launcher.screen.selection)
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier(row.item.map(AccessibilityID.launcherRow) ?? "")
                                .id(index)
                                .contextMenu {
                                    Button("Actions") { launcher.update("actions", ["row": index]) }
                                }
                            } else {
                                Text(row.title).font(.caption).foregroundStyle(.secondary)
                                    .padding(.horizontal, 8).padding(.top, 6)
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
                .onChange(of: launcher.screen.selection) { _, value in scroll.scrollTo(value) }
                .onChange(of: launcher.screen.query) { _, _ in scroll.scrollTo("top") }
            }
            if let error = launcher.error {
                Text(error).font(.callout).padding(8)
            }
        }
    }

    private var footer: some View {
        HStack {
            Button("Settings") { launcher.showSettings(false) }
                .buttonStyle(.borderless)
            Spacer()
            if !launcher.screen.primary.isEmpty, launcher.prompt == nil {
                Button { launcher.update("primary") } label: {
                    HStack { Text(launcher.screen.primary); Keycap(title: "↵") }
                }
                .buttonStyle(.borderless)
            }
            if launcher.screen.has_actions, launcher.prompt == nil {
                Button { launcher.update("actions") } label: {
                    HStack { Text("Actions"); Keycap(title: "⌘ K") }
                }
                .buttonStyle(.borderless)
            }
        }
        .padding(.vertical, 8)
    }

    private var waitingPage: some View {
        VStack(alignment: .leading) {
            IslandPageHeader(title: "Waiting", back: showSearch)
            if pushes.entries.isEmpty {
                ContentUnavailableView("Nothing waiting", systemImage: "bell")
            } else {
                List(pushes.entries) { entry in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(entry.title)
                            if let source = entry.source { Text(source).foregroundStyle(.secondary) }
                            if let detail = entry.detail { Text(detail).foregroundStyle(.secondary) }
                            if let fraction = entry.fraction { ProgressView(value: fraction) }
                        }
                        Spacer()
                        if let url = entry.url { Link("Open", destination: url) }
                        Button("Dismiss") { pushes.dismiss(entry.id) }
                    }
                }
                .scrollContentBackground(.hidden)
            }
        }
        .onExitCommand(perform: showSearch)
    }
}

struct LauncherRowView: View {
    let row: LauncherRow
    var selected = false

    var body: some View {
        HStack(spacing: 8) {
            if let path = row.path {
                Image(nsImage: ApplicationIcons.shared.image(for: path)).resizable().aspectRatio(contentMode: .fit)
                    .frame(width: 28, height: 28)
            } else {
                Image(systemName: row.symbol ?? "bolt").frame(width: 28)
            }
            Text(row.title).lineLimit(1)
            if row.running == true {
                Image(systemName: "circle.fill").font(.system(size: 5)).accessibilityLabel("Running")
            }
            if let subtitle = row.subtitle {
                Text(subtitle).lineLimit(1).foregroundStyle(.secondary)
            }
            Spacer()
            if let type = row.type { Text(type).font(.caption).foregroundStyle(.secondary) }
            ForEach(Array((row.keycaps ?? []).enumerated()), id: \.offset) { _, title in Keycap(title: title) }
            if let slot = row.slot { Keycap(title: "⌘ \(slot)") }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(selected ? InterfaceDesign.selection : .clear, in: RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius))
        .contentShape(Rectangle())
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct Keycap: View {
    let title: String

    var body: some View {
        Text(title).font(.caption.monospaced())
            .padding(.horizontal, 4).padding(.vertical, 2)
            .background(InterfaceDesign.keycap, in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius))
    }
}

private struct EditorView: NSViewRepresentable {
    let editor: SearchEditor
    let query: String

    func makeNSView(context: Context) -> NSView {
        let host = NSView()
        editor.mount(in: host)
        return host
    }

    func makeCoordinator() -> SearchEditor { editor }

    func updateNSView(_ view: NSView, context: Context) {
        editor.reattach(to: view)
        editor.display(query)
    }

    static func dismantleNSView(_ view: NSView, coordinator: SearchEditor) {
        coordinator.unmount(from: view)
    }
}
