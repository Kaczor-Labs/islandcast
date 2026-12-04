import SwiftUI

struct TextItemsView: View {
    @Bindable var host: TextHost
    @FocusState private var fieldFocus: String?

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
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
                }
                rows(page)
            } else {
                Spacer()
            }
            if let notice = host.notice {
                Text(notice)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, InterfaceDesign.spaceSM)
            }
        }
        .padding(.vertical, InterfaceDesign.spaceSM)
    }

    private func fields(_ form: TextHost.Form) -> some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceMD) {
            ModuleCard(form == .secret ? nil : (form == .snippet ? "Snippet" : form == .quicklink ? "Quicklink" : "Arguments")) {
                ForEach(host.fields) { field in
                    let value = Binding(get: { host.values[field.name, default: ""] },
                                        set: { host.values[field.name] = $0 })
                    if form == .secret {
                        SecureField(field.name, text: value)
                            .textFieldStyle(.roundedBorder)
                            .focused($fieldFocus, equals: field.name)
                    } else if form == .snippet && field.name == "Text" {
                        Text("Text")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        TextEditor(text: value)
                            .frame(minHeight: 120)
                            .focused($fieldFocus, equals: field.name)
                    } else if field.options.isEmpty {
                        TextField(field.name, text: value)
                            .textFieldStyle(.roundedBorder)
                            .focused($fieldFocus, equals: field.name)
                    } else {
                        Picker(field.name, selection: value) {
                            if !field.options.contains(value.wrappedValue) { Text("Choose").tag("") }
                            ForEach(field.options, id: \.self) { Text($0).tag($0) }
                        }
                    }
                }
                HairlineDivider()
                HStack(spacing: InterfaceDesign.spaceSM) {
                    Spacer()
                    Button("Cancel") { host.dismissForm() }.keyboardShortcut(.cancelAction)
                    Button(form == .snippet || form == .quicklink ? "Save" : "Continue") { host.submitForm() }
                        .keyboardShortcut(.defaultAction)
                        .disabled(host.submitting)
                }
            }
            Spacer()
        }
        .padding(.vertical, InterfaceDesign.spaceSM)
        .onAppear { fieldFocus = host.fields.first?.name }
        .onChange(of: host.form) { _, _ in fieldFocus = host.fields.first?.name }
    }

    private func rows(_ page: TextHost.Page) -> some View {
        ScrollViewReader { scroll in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
                    if host.rows.isEmpty {
                        Text("No results")
                            .foregroundStyle(.secondary)
                            .padding(InterfaceDesign.spaceSM)
                    }
                    ForEach(Array(host.rows.enumerated()), id: \.offset) { index, row in
                        if let section = row.section, index == 0 || host.rows[index - 1].section != section {
                            Text(section)
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, InterfaceDesign.spaceSM)
                                .padding(.top, InterfaceDesign.spaceXS)
                        }
                        let selected = index == host.selection
                        Button {
                            host.run(row)
                        } label: {
                            HStack(spacing: InterfaceDesign.spaceSM) {
                                if let glyph = row.glyph {
                                    Text(glyph).font(.title2).frame(width: 32)
                                }
                                Text(row.title)
                                    .font(.body.weight(selected ? .medium : .regular))
                                    .lineLimit(1)
                                Spacer()
                                if let subtitle = row.subtitle {
                                    Text(subtitle)
                                        .font(.callout)
                                        .lineLimit(1)
                                        .foregroundStyle(.secondary)
                                }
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
                        .contextMenu { actions(page, row) }
                        .id(index)
                    }
                }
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
