import SwiftUI

struct TextItemsView: View {
    @Bindable var host: TextHost
    @FocusState private var fieldFocus: String?

    var body: some View {
        VStack(alignment: .leading, spacing: RoleTokens.rowVerticalPadding) {
            if let form = host.form {
                fields(form)
            } else if let page = host.page {
                if page == .clipboard || page == .files {
                    Picker("Filter", selection: Binding(get: { page }, set: { host.show($0, query: host.query) })) {
                        Text("All").tag(TextHost.Page.clipboard)
                        Text("Files").tag(TextHost.Page.files)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(maxWidth: 220)
                }
                switch page {
                case .emoji: emoji
                case .calculator: rows(page)
                case .clipboard, .files, .quicklinks, .snippets:
                    HStack(spacing: 0) {
                        rows(page).frame(width: 300)
                        Divider()
                        detail(page)
                    }
                }
            } else {
                Spacer()
            }
            if let notice = host.notice {
                Text(notice).font(.callout).foregroundStyle(.secondary)
                    .padding(.horizontal, RoleTokens.cardPadding)
            }
        }
        .padding(.vertical, RoleTokens.rowVerticalPadding)
        .tint(InterfaceDesign.outline)
    }

    // MARK: Forms

    private func fields(_ form: TextHost.Form) -> some View {
        VStack(alignment: .leading, spacing: RoleTokens.cardPadding) {
            if form != .secret { Text(title(form)).font(.headline) }
            VStack(alignment: .leading, spacing: RoleTokens.rowVerticalPadding) {
                ForEach(host.fields) { field in
                    let value = Binding(get: { host.values[field.name, default: ""] },
                                        set: { host.values[field.name] = $0 })
                    if form == .secret {
                        SecureField(field.name, text: value).focused($fieldFocus, equals: field.name)
                    } else if form == .snippet && field.name == "Text" {
                        Text("Text").font(.callout).foregroundStyle(.secondary)
                        TextEditor(text: value)
                            .font(.body.monospaced())
                            .scrollContentBackground(.hidden)
                            .focused($fieldFocus, equals: field.name)
                            .frame(minHeight: 120)
                    } else if field.options.isEmpty {
                        TextField(field.name, text: value).focused($fieldFocus, equals: field.name)
                    } else {
                        Picker(field.name, selection: value) {
                            if !field.options.contains(value.wrappedValue) { Text("Choose").tag("") }
                            ForEach(field.options, id: \.self) { Text($0).tag($0) }
                        }
                    }
                }
            }
            .textFieldStyle(.roundedBorder)
            .padding(RoleTokens.cardPadding)
            .background { LauncherCard() }
            Spacer(minLength: 0)
            HStack(spacing: RoleTokens.cardPadding) {
                Text("Esc to cancel · ↵ to \(form == .snippet || form == .quicklink ? "save" : "continue")")
                    .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                Spacer()
                Button("Cancel") { host.dismissForm() }.keyboardShortcut(.cancelAction)
                Button(form == .snippet || form == .quicklink ? "Save" : "Continue") { host.submitForm() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(host.submitting)
            }
        }
        .padding(.vertical, RoleTokens.rowVerticalPadding)
        .onAppear { fieldFocus = host.fields.first?.name }
        .onChange(of: host.form) { _, _ in fieldFocus = host.fields.first?.name }
    }

    private func title(_ form: TextHost.Form) -> String {
        switch form {
        case .arguments: "Arguments"
        case .quicklink: "Quicklink"
        case .snippet: "Snippet"
        case .secret: "Password"
        }
    }

    // MARK: Lists

    private func rows(_ page: TextHost.Page) -> some View {
        ScrollViewReader { scroll in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if host.rows.isEmpty {
                        Text("No results").foregroundStyle(.secondary)
                            .padding(.horizontal, RoleTokens.cardPadding).padding(.vertical, RoleTokens.rowVerticalPadding)
                    }
                    ForEach(Array(host.rows.enumerated()), id: \.offset) { index, row in
                        if let section = row.section, index == 0 || host.rows[index - 1].section != section {
                            Text(section).font(.caption).foregroundStyle(.secondary)
                                .padding(.horizontal, RoleTokens.cardPadding).padding(.top, RoleTokens.rowVerticalPadding)
                        }
                        Button {
                            host.run(row)
                        } label: {
                            HStack(spacing: 8) {
                                if let glyph = row.glyph { Text(glyph).font(.title3).frame(width: 24) }
                                Text(row.title).lineLimit(1)
                                    .font(page == .calculator ? .body.monospacedDigit() : .body)
                                Spacer()
                                if let subtitle = row.subtitle {
                                    Text(subtitle).lineLimit(1).foregroundStyle(.secondary).monospacedDigit()
                                }
                            }
                            .padding(.horizontal, RoleTokens.cardPadding)
                            .padding(.vertical, RoleTokens.rowVerticalPadding)
                            .background { SelectionFill(selected: index == host.selection) }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(index == host.selection ? .isSelected : [])
                        .contextMenu { actions(page, row) }
                        .id(index)
                    }
                }
                .padding(.trailing, RoleTokens.rowVerticalPadding)
            }
            .onChange(of: host.selection) { _, value in scroll.scrollTo(value) }
            .onChange(of: host.query) { _, _ in scroll.scrollTo(0) }
        }
    }

    @ViewBuilder private func detail(_ page: TextHost.Page) -> some View {
        let row = host.rows.indices.contains(host.selection) ? host.rows[host.selection] : nil
        VStack(alignment: .leading, spacing: RoleTokens.cardPadding) {
            if let row {
                HStack(spacing: 8) {
                    if let badge = badge(page, row) {
                        Text(badge).font(.caption.weight(.semibold))
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(InterfaceDesign.keycap,
                                        in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius, style: .continuous))
                    }
                    if let subtitle = row.subtitle {
                        Text(subtitle).font(.caption).foregroundStyle(.secondary).lineLimit(1).monospacedDigit()
                    }
                }
                ScrollView {
                    Text(row.text ?? row.title)
                        .font(page == .snippets ? .callout.monospaced() : .body)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                        .padding(RoleTokens.cardPadding)
                }
                .background { LauncherCard() }
                HStack(spacing: RoleTokens.cardPadding) {
                    if let text = row.text {
                        Text("\(text.count) characters").font(.caption).foregroundStyle(.secondary).monospacedDigit()
                    }
                    Spacer()
                    if page == .quicklinks {
                        Button("Copy Link") { host.run(row, action: "copy") }
                    } else {
                        Button("Copy") { host.run(row, action: "copy") }
                    }
                    Button { host.run(row) } label: {
                        HStack(spacing: 6) { Text(page == .quicklinks ? "Open" : "Paste"); Keycap(title: "↵") }
                    }
                }
                .font(.callout)
            } else {
                Text("Nothing selected").foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(RoleTokens.cardPadding)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(RoleTokens.launcherSurface)
    }

    private func badge(_ page: TextHost.Page, _ row: TextHost.Row) -> String? {
        switch (page, row.category) {
        case (_, "image"?): "OCR Text"
        case (_, "file"?): "File"
        case (.quicklinks, _): "Link"
        case (.snippets, _): "Snippet"
        default: nil
        }
    }

    // MARK: Emoji

    private var emoji: some View {
        let columns = Array(repeating: GridItem(.flexible(), spacing: 6), count: TextHost.emojiColumns)
        return ScrollViewReader { scroll in
            ScrollView {
                if host.rows.isEmpty {
                    Text("No results").foregroundStyle(.secondary).padding(RoleTokens.cardPadding)
                }
                LazyVGrid(columns: columns, alignment: .leading, spacing: 6) {
                    ForEach(Array(host.rows.enumerated()), id: \.offset) { index, row in
                        let selected = index == host.selection
                        Button {
                            host.run(row)
                        } label: {
                            Text(row.glyph ?? row.title).font(.largeTitle)
                                .frame(maxWidth: .infinity, minHeight: 64)
                                .background { EmojiRing(selected: selected) }
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .help(row.title)
                        .accessibilityLabel(row.title)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .contextMenu { actions(.emoji, row) }
                        .id(index)
                    }
                }
                .padding(RoleTokens.rowVerticalPadding)
            }
            .onChange(of: host.selection) { _, value in scroll.scrollTo(value) }
            .onChange(of: host.query) { _, _ in scroll.scrollTo(0) }
        }
    }

    @ViewBuilder private func actions(_ page: TextHost.Page, _ row: TextHost.Row) -> some View {
        switch page {
        case .clipboard, .files, .emoji:
            Button("Paste") { host.run(row, action: "paste") }
            Button("Copy") { host.run(row, action: "copy") }
            Button("Paste and Keep Open") { host.run(row, action: "keep_open") }
            if page != .emoji {
                Button("Paste as Plain Text") { host.run(row, action: "plain") }
                if page == .files {
                    Button("Open File") { host.run(row, action: "open") }
                    Button("Reveal in Finder") { host.run(row, action: "reveal") }
                    Button("Copy Path") { host.run(row, action: "copy_path") }
                }
            }
        case .quicklinks:
            Button("Open") { host.run(row) }
            Button("Copy Link") { host.run(row, action: "copy") }
        case .snippets:
            Button("Paste") { host.run(row, action: "paste") }
            Button("Copy") { host.run(row, action: "copy") }
            Button("Edit") { host.run(row, action: "edit") }
        case .calculator:
            Button("Copy Result") { host.run(row) }
        }
    }
}

private struct EmojiRing: View {
    var selected: Bool

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius, style: .continuous)
        if selected {
            shape.fill(InterfaceDesign.selection).overlay(shape.strokeBorder(InterfaceDesign.outline, lineWidth: 2))
        } else {
            shape.fill(InterfaceDesign.cardFill)
        }
    }
}
