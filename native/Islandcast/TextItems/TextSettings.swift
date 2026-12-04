import SwiftUI

struct TextSettings: View {
    let host: TextHost
    let state: SettingsState
    @State private var enabled = false
    @State private var indexed = false
    @State private var cleanLinks = false
    @State private var message: String?
    @State private var folder: String?

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spacing * 2) {
            switch state.page {
            case .clipboard:
                ModuleCard("History", padded: false) {
                    toggle("Enable Clipboard History", value: enabled, key: "enabled")
                    toggle("Search text in images and PDFs", value: indexed, key: "indexed").disabled(!enabled)
                }
                ModuleCard("Links", padded: false) {
                    toggle("Clean Copied Links", value: cleanLinks, key: "clean_links")
                }
            case .quicklinks:
                ModuleCard("Quicklinks", padded: false) {
                    toggle("Enable Quicklinks", value: enabled, key: "enabled")
                    transfer("Import quicklinks", button: "Import…", importing: true)
                    transfer("Export quicklinks", button: "Export…", importing: false)
                }
            case .snippets:
                ModuleCard("Snippets", padded: false) {
                    toggle("Enable Snippet Expansion", value: enabled, key: "enabled")
                    HStack(spacing: InterfaceDesign.spacing) {
                        Text(folder ?? "Snippets Folder").lineLimit(1).truncationMode(.middle)
                        Spacer(minLength: InterfaceDesign.spacing)
                        Button("Choose Folder…", action: chooseFolder)
                    }.jump("Snippets Folder", state: state)
                }
            default:
                EmptyView()
            }
            if let message { StatusNote(text: message) }
        }
        .task(id: state.page) { await update([:]) }
    }

    private func toggle(_ title: String, value: Bool, key: String) -> some View {
        Toggle(title, isOn: Binding(get: { value }, set: { value in
            Task { await update([key: value]) }
        }))
        .jump(title, state: state)
    }

    private func transfer(_ title: String, button: String, importing: Bool) -> some View {
        HStack(spacing: InterfaceDesign.spacing) {
            Text(title)
            Spacer(minLength: InterfaceDesign.spacing)
            Button(button) { host.transferQuicklinks(importing: importing) { message = $0 } }
                .accessibilityLabel(title)
        }
        .jump(title, state: state)
    }

    private func chooseFolder() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        Task {
            if await panel.begin() == .OK, let url = panel.url { await update(["folder": url.path]) }
        }
    }

    private func update(_ values: [String: Any]) async {
        let page = state.page
        let reply: [String: Any]
        switch page {
        case .quicklinks:
            reply = await host.items("quicklink_settings", values)
            if !values.isEmpty { await host.refreshCatalogue() }
        case .snippets:
            reply = await host.items("snippet_settings", values)
            if !values.isEmpty {
                await host.watchSnippets()
                await host.refreshCatalogue()
            }
        default:
            reply = await host.clipboardSettings(values)
        }
        guard page == state.page else { return }
        enabled = reply["enabled"] as? Bool ?? enabled
        indexed = reply["indexed"] as? Bool ?? indexed
        cleanLinks = reply["clean_links"] as? Bool ?? cleanLinks
        folder = reply["folder"] as? String
        message = reply["error"] as? String
    }
}
