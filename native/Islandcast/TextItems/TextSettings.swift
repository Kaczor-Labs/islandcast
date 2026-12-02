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
        VStack(alignment: .leading) {
            switch state.page {
            case .clipboard:
                toggle("Enable Clipboard History", value: enabled, key: "enabled")
                toggle("Search text in images and PDFs", value: indexed, key: "indexed").disabled(!enabled)
            case .clipboardFiles:
                toggle("Clean Copied Links", value: cleanLinks, key: "clean_links")
            case .quicklinks:
                toggle("Enable Quicklinks", value: enabled, key: "enabled")
                HStack {
                    Button("Import Quicklinks…") { host.transferQuicklinks(importing: true) { message = $0 } }
                        .jump("Import quicklinks", state: state)
                    Button("Export Quicklinks…") { host.transferQuicklinks(importing: false) { message = $0 } }
                        .jump("Export quicklinks", state: state)
                }
            case .snippets:
                toggle("Enable Snippet Expansion", value: enabled, key: "enabled")
                HStack {
                    Text(folder ?? "Snippets Folder").lineLimit(1).truncationMode(.middle)
                    Spacer()
                    Button("Choose Folder…", action: chooseFolder)
                }.jump("Snippets Folder", state: state)
            default:
                EmptyView()
            }
            if let message { Text(message).foregroundStyle(.secondary) }
        }
        .task(id: state.page) { await update([:]) }
    }

    private func toggle(_ title: String, value: Bool, key: String) -> some View {
        Toggle(title, isOn: Binding(get: { value }, set: { value in
            Task { await update([key: value]) }
        }))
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
