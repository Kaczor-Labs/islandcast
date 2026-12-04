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
                    HairlineDivider()
                    if let text = output.text {
                        ScrollView {
                            ModuleCard {
                                Text(text)
                                    .font(.system(.callout, design: .monospaced))
                                    .textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .padding(.vertical, InterfaceDesign.spaceMD)
                        }
                    } else {
                        ProgressView()
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                }
                .onExitCommand(perform: launcher.closeScriptOutput)
            } else if let features = launcher.features, features.active {
                if features.form == nil {
                    searchBar
                    HairlineDivider()
                }
                TextItemsView(host: features)
            } else {
                searchBar
                if !launcher.screen.compact || launcher.prompt != nil || launcher.error != nil {
                    HairlineDivider()
                    content
                    HairlineDivider()
                    footer
                }
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .padding(.horizontal, InterfaceDesign.spaceMD)
    }

    private var searchBar: some View {
        let page = launcher.features?.page
        let query = page == nil ? launcher.screen.query : launcher.features?.query ?? ""
        return HStack(spacing: InterfaceDesign.spaceSM) {
            if page != nil {
                Button { launcher.features?.back() } label: {
                    Image(systemName: "chevron.left")
                        .font(.body.weight(.medium))
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Back")
                .help("Back")
            } else {
                Image(systemName: "magnifyingglass")
                    .font(.body.weight(.medium))
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            ZStack(alignment: .leading) {
                if query.isEmpty {
                    Text(page.map { "Search \($0.rawValue)" } ?? (launcher.screen.menu == nil ? "Search" : "Search actions"))
                        .font(.title3)
                        .foregroundStyle(.secondary)
                        .padding(.leading, InterfaceDesign.spaceXS)
                        .allowsHitTesting(false)
                }
                EditorView(editor: editor, query: query)
                    .frame(height: 28)
            }
            if !query.isEmpty || page != nil || launcher.screen.menu != nil {
                KeycapBadge(title: "ESC")
            }
        }
        .padding(.horizontal, InterfaceDesign.spaceXS)
        .frame(height: PanelLayout.searchHeight)
    }

    @ViewBuilder
    private var content: some View {
        if let prompt = launcher.prompt {
            VStack(alignment: .leading, spacing: InterfaceDesign.spaceMD) {
                ModuleCard {
                    VStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
                        Text(prompt.title).font(.headline)
                        Text(prompt.message).font(.callout).foregroundStyle(.secondary)
                        HairlineDivider()
                        HStack(spacing: InterfaceDesign.spaceSM) {
                            Spacer()
                            Button("Cancel") { launcher.cancel() }
                            Button(prompt.button, role: .destructive) { launcher.confirm() }
                        }
                    }
                }
            }
            .padding(.vertical, InterfaceDesign.spaceMD)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        } else if let menu = launcher.screen.menu {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
                        if let header = menu.header {
                            Text(header)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, InterfaceDesign.spaceSM)
                                .padding(.top, InterfaceDesign.spaceXS)
                        }
                        ForEach(Array(menu.items.enumerated()), id: \.offset) { index, item in
                            if item.divider { HairlineDivider() }
                            let selected = index == menu.selection
                            Button {
                                launcher.update("menu_row", ["row": index])
                            } label: {
                                HStack(spacing: InterfaceDesign.spaceSM) {
                                    Label(item.title, systemImage: item.symbol)
                                        .foregroundStyle(selected ? .primary : .secondary)
                                    Spacer()
                                    if let shortcut = item.shortcut { KeycapBadge(title: shortcut) }
                                }
                                .padding(.horizontal, InterfaceDesign.spaceMD)
                                .padding(.vertical, InterfaceDesign.spaceSM)
                                .background(selected ? InterfaceDesign.selection : .clear,
                                            in: RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius))
                                .overlay {
                                    if selected {
                                        RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                                            .strokeBorder(InterfaceDesign.selectionBorder, lineWidth: InterfaceDesign.hairlineWidth)
                                    }
                                }
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(!item.enabled)
                            .id(index)
                        }
                    }
                    .padding(.vertical, InterfaceDesign.spaceSM)
                }
                .onChange(of: menu.selection) { _, value in scroll.scrollTo(value) }
            }
        } else {
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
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
                                Text(row.title)
                                    .font(.caption.weight(.semibold))
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, InterfaceDesign.spaceSM)
                                    .padding(.top, InterfaceDesign.spaceSM)
                            }
                        }
                    }
                    .padding(.vertical, InterfaceDesign.spaceSM)
                }
                .onChange(of: launcher.screen.selection) { _, value in scroll.scrollTo(value) }
                .onChange(of: launcher.screen.query) { _, _ in scroll.scrollTo("top") }
            }
            if let error = launcher.error {
                HStack(spacing: InterfaceDesign.spaceSM) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(InterfaceDesign.statusDanger)
                        .accessibilityHidden(true)
                    Text(error)
                        .font(.callout)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(InterfaceDesign.spaceSM)
                .background(InterfaceDesign.cardSurface, in: RoundedRectangle(cornerRadius: InterfaceDesign.cardRadius))
                .overlay {
                    RoundedRectangle(cornerRadius: InterfaceDesign.cardRadius)
                        .strokeBorder(InterfaceDesign.statusDanger.opacity(0.40), lineWidth: InterfaceDesign.hairlineWidth)
                }
                .padding(.bottom, InterfaceDesign.spaceSM)
            }
        }
    }

    private var footer: some View {
        HStack(spacing: InterfaceDesign.spaceMD) {
            Button { launcher.showSettings(false) } label: {
                HStack(spacing: InterfaceDesign.spaceXS) {
                    Text("Settings")
                    KeycapBadge(title: "⌘ ,")
                }
            }
            .buttonStyle(.borderless)
            .font(.callout)
            .foregroundStyle(.secondary)
            Spacer()
            if !launcher.screen.primary.isEmpty, launcher.prompt == nil {
                Button { launcher.update("primary") } label: {
                    HStack(spacing: InterfaceDesign.spaceXS) {
                        Text(launcher.screen.primary)
                        KeycapBadge(title: "↵")
                    }
                }
                .buttonStyle(.borderless)
                .font(.callout.weight(.medium))
            }
            if launcher.screen.has_actions, launcher.prompt == nil {
                Button { launcher.update("actions") } label: {
                    HStack(spacing: InterfaceDesign.spaceXS) {
                        Text("Actions")
                        KeycapBadge(title: "⌘ K")
                    }
                }
                .buttonStyle(.borderless)
                .font(.callout)
                .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, InterfaceDesign.spaceSM)
    }

    private var waitingPage: some View {
        VStack(alignment: .leading, spacing: 0) {
            IslandPageHeader(title: "Waiting", back: showSearch)
            HairlineDivider()
            if pushes.entries.isEmpty {
                ContentUnavailableView("Nothing waiting", systemImage: "bell")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                List(pushes.entries) { entry in
                    HStack(alignment: .top, spacing: InterfaceDesign.spaceMD) {
                        VStack(alignment: .leading, spacing: InterfaceDesign.spaceXS) {
                            Text(entry.title).font(.body.weight(.medium))
                            if let source = entry.source {
                                Text(source).font(.caption).foregroundStyle(.secondary)
                            }
                            if let detail = entry.detail {
                                Text(detail).font(.callout).foregroundStyle(.secondary)
                            }
                            if let fraction = entry.fraction {
                                ProgressMeter(value: fraction, label: entry.title)
                                    .padding(.top, InterfaceDesign.spaceXS)
                            }
                        }
                        Spacer()
                        HStack(spacing: InterfaceDesign.spaceSM) {
                            if let url = entry.url { Link("Open", destination: url) }
                            Button("Dismiss") { pushes.dismiss(entry.id) }
                        }
                    }
                    .padding(InterfaceDesign.spaceMD)
                    .background(InterfaceDesign.cardSurface, in: RoundedRectangle(cornerRadius: InterfaceDesign.cardRadius))
                    .overlay {
                        RoundedRectangle(cornerRadius: InterfaceDesign.cardRadius)
                            .strokeBorder(InterfaceDesign.hairline, lineWidth: InterfaceDesign.hairlineWidth)
                    }
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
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
        HStack(spacing: InterfaceDesign.spaceSM) {
            if let path = row.path {
                Image(nsImage: ApplicationIcons.shared.image(for: path))
                    .resizable()
                    .aspectRatio(contentMode: .fit)
                    .frame(width: 24, height: 24)
                    .frame(width: 28, height: 28)
            } else {
                Image(systemName: row.symbol ?? "bolt")
                    .font(.body)
                    .foregroundStyle(selected ? .primary : .secondary)
                    .frame(width: 28, height: 28)
                    .accessibilityHidden(true)
            }
            Text(row.title)
                .font(.body.weight(selected ? .medium : .regular))
                .lineLimit(1)
            if row.running == true {
                StatusChip(text: "Running")
            }
            if let subtitle = row.subtitle {
                Text(subtitle)
                    .font(.callout)
                    .lineLimit(1)
                    .foregroundStyle(.secondary)
            }
            Spacer()
            if let type = row.type {
                StatusChip(text: type)
            }
            ForEach(Array((row.keycaps ?? []).enumerated()), id: \.offset) { _, title in KeycapBadge(title: title) }
            if let slot = row.slot { KeycapBadge(title: "⌘ \(slot)") }
        }
        .padding(.horizontal, InterfaceDesign.spaceMD)
        .padding(.vertical, InterfaceDesign.spaceSM)
        .background(selected ? InterfaceDesign.selection : .clear,
                    in: RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius))
        .overlay {
            if selected {
                RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                    .strokeBorder(InterfaceDesign.selectionBorder, lineWidth: InterfaceDesign.hairlineWidth)
            }
        }
        .contentShape(Rectangle())
        .accessibilityAddTraits(selected ? .isSelected : [])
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
