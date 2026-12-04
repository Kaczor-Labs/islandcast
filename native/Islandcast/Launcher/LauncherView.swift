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
                            Text(text).font(.callout.monospaced()).textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(RoleTokens.cardPadding)
                        }
                        .background { LauncherCard() }
                        .padding(.bottom, RoleTokens.cardPadding)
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
        .padding(.horizontal, RoleTokens.cardPadding)
        .tint(InterfaceDesign.outline)
    }

    private var searchBar: some View {
        let page = launcher.features?.page
        let query = page == nil ? launcher.screen.query : launcher.features?.query ?? ""
        return HStack(spacing: 10) {
            if page != nil {
                Button { launcher.features?.back() } label: {
                    Image(systemName: "chevron.left").accessibilityLabel("Back")
                }
                .buttonStyle(.borderless)
                .help("Back")
            } else {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary).accessibilityHidden(true)
            }
            ZStack(alignment: .leading) {
                if query.isEmpty {
                    Text(page.map { "Search \($0.rawValue)" } ?? (launcher.screen.menu == nil ? "Search" : "Search actions"))
                        .foregroundStyle(.secondary)
                        .padding(.leading, editor.textContainer?.lineFragmentPadding ?? 0)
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
            VStack(alignment: .leading, spacing: RoleTokens.cardPadding) {
                Text(prompt.title).font(.headline)
                Text(prompt.message).foregroundStyle(.secondary)
                HStack {
                    Spacer()
                    Button("Cancel") { launcher.cancel() }.keyboardShortcut(.cancelAction)
                    Button(prompt.button, role: .destructive) { launcher.confirm() }
                        .foregroundStyle(InterfaceDesign.destructive)
                }
            }
            .padding(RoleTokens.cardPadding)
            .background { LauncherCard() }
            .padding(.vertical, RoleTokens.cardPadding)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } else if let menu = launcher.screen.menu {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        if let header = menu.header {
                            Text(header).font(.caption).foregroundStyle(.secondary)
                                .padding(.horizontal, RoleTokens.cardPadding).padding(.vertical, 4)
                        }
                        ForEach(Array(menu.items.enumerated()), id: \.offset) { index, item in
                            if item.divider { Divider().padding(.vertical, 4) }
                            Button {
                                launcher.update("menu_row", ["row": index])
                            } label: {
                                HStack {
                                    Label(item.title, systemImage: item.symbol)
                                    Spacer()
                                    if let shortcut = item.shortcut { Keycap(title: shortcut) }
                                }
                                .padding(.horizontal, RoleTokens.cardPadding)
                                .padding(.vertical, RoleTokens.rowVerticalPadding)
                                .background { SelectionFill(selected: index == menu.selection) }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(!item.enabled)
                            .accessibilityAddTraits(index == menu.selection ? .isSelected : [])
                            .id(index)
                        }
                    }
                    .padding(6)
                }
                .background { LauncherCard() }
                .padding(.vertical, RoleTokens.rowVerticalPadding)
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
                                    .padding(.horizontal, RoleTokens.cardPadding).padding(.top, RoleTokens.rowVerticalPadding)
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
                .onChange(of: launcher.screen.selection) { _, value in scroll.scrollTo(value) }
                .onChange(of: launcher.screen.query) { _, _ in scroll.scrollTo("top") }
            }
            if let error = launcher.error {
                Label {
                    Text(error)
                } icon: {
                    Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(InterfaceDesign.warn)
                }
                .font(.callout)
                .padding(.horizontal, RoleTokens.cardPadding)
                .padding(.vertical, RoleTokens.rowVerticalPadding)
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
                    HStack(spacing: 6) { Text(launcher.screen.primary); Keycap(title: "↵") }
                }
                .buttonStyle(.borderless)
            }
            if launcher.screen.has_actions, launcher.prompt == nil {
                Button { launcher.update("actions") } label: {
                    HStack(spacing: 6) { Text("Actions"); Keycap(title: "⌘ K") }
                }
                .buttonStyle(.borderless)
            }
        }
        .font(.callout)
        .foregroundStyle(.secondary)
        .padding(.vertical, RoleTokens.rowVerticalPadding)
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
                            if let fraction = entry.fraction { ProgressView(value: fraction).tint(InterfaceDesign.progressFill) }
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
                    .frame(width: 24, height: 24)
                    .accessibilityHidden(true)
            } else {
                Image(systemName: row.symbol ?? "bolt").foregroundStyle(.secondary).frame(width: 24)
                    .accessibilityHidden(true)
            }
            Text(row.title).lineLimit(1)
            if row.running == true {
                Image(systemName: "circle.fill").font(.caption2).imageScale(.small).foregroundStyle(.secondary)
                    .accessibilityLabel("Running")
            }
            if let subtitle = row.subtitle {
                Text(subtitle).lineLimit(1).foregroundStyle(.secondary)
            }
            Spacer()
            if let type = row.type { Text(type).font(.caption).foregroundStyle(.secondary).monospacedDigit() }
            ForEach(Array((row.keycaps ?? []).enumerated()), id: \.offset) { _, title in Keycap(title: title) }
            if let slot = row.slot { Keycap(title: "⌘ \(slot)") }
        }
        .padding(.horizontal, RoleTokens.cardPadding)
        .padding(.vertical, RoleTokens.rowVerticalPadding)
        .background { SelectionFill(selected: selected) }
        .contentShape(Rectangle())
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct Keycap: View {
    let title: String

    var body: some View {
        Text(title).font(.caption.monospaced()).monospacedDigit()
            .padding(.horizontal, 4).padding(.vertical, 2)
            .background(InterfaceDesign.keycap,
                        in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius, style: .continuous))
    }
}

/// Monochrome selection: a white fill with a hairline outline, never the system accent.
struct SelectionFill: View {
    var selected: Bool

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius, style: .continuous)
        if selected {
            shape.fill(InterfaceDesign.selection).overlay(shape.strokeBorder(InterfaceDesign.selectionOutline))
        } else {
            Color.clear
        }
    }
}

/// Framed card for menus, prompts, output and forms inside the launcher.
struct LauncherCard: View {
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: RoleTokens.launcherRadius, style: .continuous)
        shape.fill(InterfaceDesign.cardFill).overlay(shape.strokeBorder(InterfaceDesign.cardOutline))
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
