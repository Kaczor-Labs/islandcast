import SwiftUI

struct LauncherView: View {
    let launcher: Launcher
    let editor: SearchEditor
    let pushes: PushBoard
    var waiting: Bool
    var showSearch: () -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(spacing: 0) {
            if waiting {
                waitingPage
            } else if let output = launcher.scriptOutput {
                VStack(spacing: 0) {
                    IslandPageHeader(title: output.title, back: launcher.closeScriptOutput)
                    Hairline()
                    if let text = output.text {
                        ScrollView {
                            Text(text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(InterfaceDesign.spacing * 2)
                        }
                    } else {
                        ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
                .onExitCommand(perform: launcher.closeScriptOutput)
            } else if let features = launcher.features, features.active {
                if features.form == nil {
                    searchBar
                    Hairline()
                }
                TextItemsView(host: features)
            } else {
                searchBar
                if !launcher.screen.compact || launcher.prompt != nil || launcher.error != nil {
                    Hairline()
                    content
                    Hairline()
                    footer
                }
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private var searchBar: some View {
        let page = launcher.features?.page
        let query = page == nil ? launcher.screen.query : launcher.features?.query ?? ""
        return HStack(spacing: InterfaceDesign.spacing) {
            if page != nil {
                Button { launcher.features?.back() } label: { Image(systemName: "chevron.left") }
                    .help("Back")
                    .accessibilityLabel("Back")
            } else {
                Image(systemName: "magnifyingglass").font(.title3).foregroundStyle(.secondary)
                    .frame(width: InterfaceDesign.rowIcon)
                    .accessibilityHidden(true)
            }
            ZStack(alignment: .leading) {
                if query.isEmpty {
                    Text(page.map { "Search \($0.rawValue)" } ?? (launcher.screen.menu == nil ? "Search" : "Search actions"))
                        .font(.title3)
                        .foregroundStyle(.secondary)
                        .allowsHitTesting(false)
                }
                EditorView(editor: editor, query: query)
                    .frame(height: InterfaceDesign.editorLineHeight)
            }
            // The compact launcher has no footer, so what ends a capture or a recording stays in reach here.
            if page == nil, let command = launcher.captureCommands.first(where: \.urgent) {
                Button(command.title, systemImage: "stop.circle") { launcher.runCapture(command) }
            }
        }
        .padding(.horizontal, InterfaceDesign.spacing * 2)
        .frame(height: PanelLayout.searchHeight)
    }

    @ViewBuilder
    private var content: some View {
        if let prompt = launcher.prompt {
            VStack(alignment: .leading, spacing: InterfaceDesign.spacing) {
                Text(prompt.title).font(.headline)
                Text(prompt.message).foregroundStyle(.secondary)
                HStack(spacing: InterfaceDesign.spacing) {
                    Button("Cancel") { launcher.cancel() }
                    Button(prompt.button, role: .destructive) { launcher.confirm() }
                }
                .padding(.top, InterfaceDesign.spacing)
            }
            .padding(InterfaceDesign.spacing * 2)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } else if let menu = launcher.screen.menu {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        if let header = menu.header { SectionLabel(header).padding(InterfaceDesign.spacing) }
                        ForEach(Array(menu.items.enumerated()), id: \.offset) { index, item in
                            if item.divider { Hairline().padding(.vertical, InterfaceDesign.spacing) }
                            Button {
                                launcher.update("menu_row", ["row": index])
                            } label: {
                                HStack(spacing: InterfaceDesign.spacing) {
                                    Label(item.title, systemImage: item.symbol)
                                    Spacer(minLength: InterfaceDesign.spacing)
                                    if let shortcut = item.shortcut { Keycap(title: shortcut) }
                                }
                                .launcherRow(selected: index == menu.selection)
                            }
                            .buttonStyle(.plain)
                            .disabled(!item.enabled)
                            .id(index)
                        }
                    }
                    .padding(InterfaceDesign.spacing)
                }
                .onChange(of: menu.selection) { _, value in scroll.scrollTo(value) }
            }
        } else {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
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
                                SectionLabel(row.title)
                                    .padding(InterfaceDesign.spacing)
                            }
                        }
                    }
                    .padding(InterfaceDesign.spacing)
                }
                .onChange(of: launcher.screen.selection) { _, value in scroll.scrollTo(value) }
                .onChange(of: launcher.screen.query) { _, _ in scroll.scrollTo("top") }
            }
            if let error = launcher.error {
                StatusNote(text: error)
                    .padding(InterfaceDesign.spacing * 2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var footer: some View {
        HStack(spacing: InterfaceDesign.spacing * 2) {
            Button { launcher.showSettings(false) } label: { Label("Settings", systemImage: "gearshape") }
                .buttonStyle(.borderless)
            if !launcher.captureCommands.isEmpty {
                Menu {
                    ForEach(launcher.captureCommands) { command in
                        if command.separated { Divider() }
                        Button {
                            launcher.runCapture(command)
                        } label: {
                            if command.checked {
                                Label(command.title, systemImage: "checkmark")
                            } else {
                                Text(command.title)
                            }
                        }
                        .disabled(!command.enabled)
                    }
                } label: {
                    Label("Capture", systemImage: "camera.viewfinder")
                }
                .menuStyle(.button)
                .buttonStyle(.borderless)
                .fixedSize()
            }
            Spacer(minLength: InterfaceDesign.spacing)
            if !launcher.screen.primary.isEmpty, launcher.prompt == nil {
                Button { launcher.update("primary") } label: {
                    HStack(spacing: InterfaceDesign.spacing) { Text(launcher.screen.primary); Keycap(title: "↵") }
                }
                .buttonStyle(.borderless)
            }
            if launcher.screen.has_actions, launcher.prompt == nil {
                Button { launcher.update("actions") } label: {
                    HStack(spacing: InterfaceDesign.spacing) { Text("Actions"); Keycap(title: "⌘ K") }
                }
                .buttonStyle(.borderless)
            }
        }
        .font(.callout)
        .padding(.horizontal, InterfaceDesign.spacing * 2)
        .frame(height: InterfaceDesign.rowIcon + 2 * InterfaceDesign.spacing)
    }

    private var waitingPage: some View {
        VStack(alignment: .leading, spacing: 0) {
            IslandPageHeader(title: "Waiting", back: showSearch)
            Hairline()
            if pushes.entries.isEmpty {
                ContentUnavailableView("Nothing waiting", systemImage: "bell")
            } else {
                List(pushes.entries) { entry in
                    HStack(spacing: InterfaceDesign.spacing) {
                        VStack(alignment: .leading, spacing: InterfaceDesign.spacing / 2) {
                            Text(entry.title)
                            if let source = entry.source { Text(source).font(.callout).foregroundStyle(.secondary) }
                            if let detail = entry.detail { Text(detail).font(.callout).foregroundStyle(.secondary) }
                            if let fraction = entry.fraction {
                                MeterBar(fraction: fraction).accessibilityLabel("Progress")
                            }
                        }
                        Spacer(minLength: InterfaceDesign.spacing)
                        if let url = entry.url { Button("Open") { openURL(url) } }
                        Button("Dismiss") { pushes.dismiss(entry.id) }
                            .accessibilityIdentifier(AccessibilityID.control("waiting.dismiss.\(entry.id)"))
                    }
                    .padding(.vertical, InterfaceDesign.spacing / 2)
                    .listRowSeparatorTint(InterfaceDesign.hairline)
                }
                .scrollContentBackground(.hidden)
            }
        }
        .onExitCommand(perform: showSearch)
    }
}

extension View {
    // The shape every list row in the island shares; the selected row is lit in white.
    func launcherRow(selected: Bool, inset: Bool = true) -> some View {
        padding(inset ? InterfaceDesign.spacing : 0)
            .frame(minHeight: InterfaceDesign.rowIcon + (inset ? 2 * InterfaceDesign.spacing : 0))
            .background(selected ? InterfaceDesign.selection : Color.clear,
                        in: RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius))
            .contentShape(Rectangle())
            .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct LauncherRowView: View {
    let row: LauncherRow
    var selected = false
    var inset = true

    var body: some View {
        HStack(spacing: InterfaceDesign.spacing) {
            if let path = row.path {
                Image(nsImage: ApplicationIcons.shared.image(for: path)).resizable().aspectRatio(contentMode: .fit)
                    .frame(width: InterfaceDesign.rowIcon, height: InterfaceDesign.rowIcon)
                    .accessibilityHidden(true)
            } else {
                Image(systemName: row.symbol ?? "bolt")
                    .foregroundStyle(.secondary)
                    .frame(width: InterfaceDesign.rowIcon, height: InterfaceDesign.rowIcon)
                    .accessibilityHidden(true)
            }
            Text(row.title).lineLimit(1)
            if row.running == true { StatusDot(label: "Running") }
            if let subtitle = row.subtitle {
                Text(subtitle).lineLimit(1).foregroundStyle(.secondary)
            }
            Spacer(minLength: InterfaceDesign.spacing)
            if let type = row.type { Text(type).font(.caption).foregroundStyle(.secondary) }
            ForEach(Array((row.keycaps ?? []).enumerated()), id: \.offset) { _, title in Keycap(title: title) }
            if let slot = row.slot { Keycap(title: "⌘ \(slot)") }
        }
        .launcherRow(selected: selected, inset: inset)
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
