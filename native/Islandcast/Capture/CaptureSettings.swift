// Ported from the reference app, Screenshots/UI/ScreenshotsSettingsView.swift and
// ColorPicker/UI/ColorPickerSettingsView.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. Via Islandcast's former crates/ui/src/settings/capture.rs.

import SwiftUI

struct CaptureSettingsView: View {
    let model: CaptureSettings
    let preferences: Preferences
    let state: SettingsState

    static func toggleID(_ key: String) -> String { AccessibilityID.settingsToggle("capture.\(key)") }
    private static let swatch: CGFloat = 14
    static let inset: CGFloat = 6
    static let icon: CGFloat = 20
    static let recorder: CGFloat = 132
    static func recorderID(_ command: String) -> String { "settings.capture.shortcut.\(command)" }

    var body: some View {
        if let capture = model.state {
            let values = capture.preferences
            group("Capture") {
                toggle("Screenshots", "screenshots", values.screenshots,
                       "Capture an area, window or display, or copy its text.").jump("Screenshots", state: state)
                toggle("Screen Recording", "recordingEnabled", values.recordingEnabled,
                       "Record an area, window or screen, then trim it.").jump("Screen Recording", state: state)
                toggle("Color Picker", "colorPicker", values.colorPicker,
                       "Copy a color from anywhere on the screen.").jump("Color Picker", state: state)
                // One setting with the Island page: it lives in settings.json and the capture store follows.
                Toggle("Show in screenshots and videos", isOn: Binding(get: { preferences.showsInCaptures }, set: {
                    preferences.save(["islandShowsInCaptures": $0])
                }))
                .accessibilityIdentifier(Self.toggleID("sharing"))
                .padding(Self.inset)
            }
            group("Screenshots") {
                toggle("Edit after capture", "editAfterCapture", values.editAfterCapture,
                       "Open each new screenshot in the editor before it is copied or saved.").padding(Self.inset)
                row("Screenshot destination") {
                    Picker("Screenshot destination", selection: choice("destination", values.destination.rawValue)) {
                        Text("Clipboard").tag("clipboard")
                        Text("File").tag("file")
                        Text("Clipboard and file").tag("both")
                    }
                }
                if values.destination != .clipboard || values.editAfterCapture {
                    folder("Screenshot folder", "screenshotFolder", values.screenshotFolder, fallback: "Downloads")
                }
            }
            .disabled(!values.screenshots)
            group("Screen Recording") {
                toggle("Record system audio", "systemAudio", values.systemAudio, "Sound from other apps.")
                    .padding(Self.inset)
                toggle("Record microphone", "microphone", values.microphone,
                       "Asks for Microphone access the first time.").padding(Self.inset)
                row("Video codec", "HEVC files are smaller; H.264 plays everywhere.") {
                    Picker("Video codec", selection: Binding(get: { values.hevc }, set: { model.set("hevc", $0) })) {
                        Text("H.264").tag(false)
                        Text("HEVC").tag(true)
                    }
                }
                row("File format") {
                    Picker("File format", selection: choice("container", values.container)) {
                        Text("MOV").tag("mov")
                        Text("MP4").tag("mp4")
                    }
                }
                folder("Recording folder", "recordingFolder", values.recordingFolder, fallback: "Desktop")
            }
            .disabled(!values.recordingEnabled)
            group("Color Picker") {
                row("Color format") {
                    Picker("Color format", selection: choice("colorFormat", values.colorFormat)) {
                        Text("#RRGGBB").tag("hex")
                        Text("rgb()").tag("rgb")
                        Text("hsl()").tag("hsl")
                        Text("SwiftUI Color()").tag("swiftui")
                    }
                }
                if !capture.recent.isEmpty {
                    Text("Recent picks").foregroundStyle(.secondary).padding(Self.inset)
                }
                ForEach(capture.recent, id: \.hex) { color in
                    HStack {
                        Circle().fill(color.swatch)
                            .frame(width: Self.swatch, height: Self.swatch)
                            .accessibilityHidden(true)
                        Text(color.text).monospacedDigit()
                        Spacer()
                        Button("Copy") { model.copy(color) }.accessibilityLabel("Copy \(color.text)")
                    }
                    .padding(Self.inset)
                }
            }
            .disabled(!values.colorPicker)
            let commands = capture.commands.filter(\.enabled)
            if !commands.isEmpty {
                group("Commands") {
                    ForEach(commands) { CaptureCommandRow(command: $0, model: model) }
                }
            }
            if let error = model.error { Text(error).font(.callout) }
        } else if let error = model.error {
            Text(error).font(.callout)
        }
    }

    private func group<Content: View>(_ title: String, @ViewBuilder _ content: () -> Content) -> some View {
        GroupBox(title) {
            VStack(alignment: .leading, spacing: 0) { content() }
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func toggle(_ title: String, _ key: String, _ value: Bool, _ detail: String) -> some View {
        Toggle(isOn: Binding(get: { value }, set: { model.set(key, $0) })) {
            Text(title)
            Text(detail)
        }
        .accessibilityIdentifier(Self.toggleID(key))
    }

    private func choice(_ key: String, _ value: String) -> Binding<String> {
        Binding(get: { value }, set: { model.set(key, $0) })
    }

    private func row<Control: View>(_ title: String, _ detail: String? = nil,
                                    @ViewBuilder _ control: () -> Control) -> some View {
        HStack {
            VStack(alignment: .leading) {
                Text(title)
                if let detail {
                    Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                }
            }
            Spacer()
            control().labelsHidden().fixedSize()
        }
        .padding(Self.inset)
    }

    private func folder(_ title: String, _ key: String, _ path: String?, fallback: String) -> some View {
        row(title, path.map { ($0 as NSString).abbreviatingWithTildeInPath } ?? fallback) {
            Button("Choose…") { model.chooseFolder(key, current: path) }
        }
    }
}

private struct CaptureCommandRow: View {
    let command: CaptureState.Command
    let model: CaptureSettings
    @FocusState private var focused: Bool
    @State private var alias = ""
    @State private var lastSave = ""

    var body: some View {
        let listening = model.recording == command.id
        VStack(alignment: .leading) {
            HStack {
                Label { Text(command.title) } icon: {
                    Image(systemName: command.symbol).frame(width: CaptureSettingsView.icon)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                TextField("Alias", text: $alias)
                    .textFieldStyle(.roundedBorder)
                    .frame(maxWidth: 120)
                    .focused($focused)
                    .onSubmit(save)
                    .onChange(of: focused) { _, active in if !active { save() } }
                    .onExitCommand { alias = lastSave; focused = false }
                    .accessibilityLabel("Alias for \(command.title)")
                HStack {
                    Button(listening ? "Press shortcut" : command.keycaps?.joined(separator: " ") ?? "Record shortcut") {
                        model.record(listening ? nil : command.id)
                    }
                    .accessibilityLabel("Shortcut for \(command.title)")
                    .accessibilityIdentifier(CaptureSettingsView.recorderID(command.id))
                    if command.keycaps != nil, !listening {
                        Button {
                            model.apply(["op": "shortcut", "id": command.id, "keyCode": NSNull(), "modifiers": 0])
                        } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain)
                        .help("Clear shortcut")
                        .accessibilityLabel("Clear shortcut for \(command.title)")
                    }
                }
                .frame(width: CaptureSettingsView.recorder, alignment: .leading)
                Toggle("Show in launcher", isOn: Binding(get: { command.shown }, set: {
                    model.apply(["op": "shown", "id": command.id, "shown": $0])
                }))
                .toggleStyle(.checkbox)
                .accessibilityLabel("Show \(command.title) in launcher")
            }
            if model.rejected.contains(command.id) {
                Text("macOS did not take this shortcut. Record another one.").font(.callout)
            }
        }
        .padding(CaptureSettingsView.inset)
        .onAppear {
            alias = command.alias ?? ""
            lastSave = alias
        }
        .onDisappear { if listening { model.record(nil) } }
    }

    private func save() {
        guard alias != lastSave else { return }
        lastSave = alias
        model.apply(["op": "alias", "id": command.id, "alias": alias])
    }
}
