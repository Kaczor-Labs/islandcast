// Ported from the reference app, Screenshots/UI/CaptureEditor{Toolbar,Canvas}.swift,
// via Islandcast's crates/ui/src/capture/editor.rs at the public cutover baseline c151138.
// AGPL-3.0-or-later.

import SwiftUI

struct CaptureEditorView: View {
    @ObservedObject var editor: CaptureEditor
    @State private var gestureStarted = false
    @FocusState private var textFocused: Bool

    private let tools = [
        ("Select", "cursorarrow"), ("Arrow", "arrow.up.right"), ("Blur", "square.grid.3x3"),
        ("Crop", "crop"), ("Text", "textformat"), ("Rectangle", "rectangle"),
        ("Highlighter", "highlighter"), ("Ellipse", "circle")
    ]
    private let colors = ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Black", "White"]
    private let textSizes = [10, 12, 14, 16, 19, 24, 28, 36, 48, 64, 72, 96]

    var body: some View {
        GeometryReader { geometry in
            let viewport = canvas(geometry.size)
            VStack(spacing: CaptureTokens.spacing) {
                toolbar(viewport)
                image(viewport)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                if let error = editor.error { Text(error).font(.callout).foregroundStyle(.secondary) }
                HStack {
                    Button("Undo", systemImage: "arrow.uturn.backward") { editor.change("undo", viewport: viewport) }
                        .keyboardShortcut("z", modifiers: .command)
                        .disabled(!editor.state.undo)
                    Button("Redo", systemImage: "arrow.uturn.forward") { editor.change("redo", viewport: viewport) }
                        .keyboardShortcut("z", modifiers: [.command, .shift])
                        .disabled(!editor.state.redo)
                    if editor.state.crop != nil {
                        Button("Apply Crop") { editor.change("apply_crop", viewport: viewport) }
                            .keyboardShortcut(.return, modifiers: [])
                    }
                    Spacer()
                    Label("Drag PNG", systemImage: "arrow.up.forward.app")
                        .onDrag { editor.drag() }
                    Button("Copy") { editor.copy() }.keyboardShortcut("c", modifiers: .command)
                    Button("Save…") { editor.save() }.keyboardShortcut("s", modifiers: .command)
                }
                .disabled(editor.busy)
            }
            .padding(CaptureTokens.padding)
            .padding(.top, CaptureTokens.padding)
            .onAppear { editor.refresh(viewport) }
            .onChange(of: viewport) { _, value in editor.refresh(value) }
            .onExitCommand {
                if editor.state.text != nil { editor.change("commit_text", viewport: viewport) }
                else if editor.state.crop != nil { editor.change("tool", ["number": 1], viewport: viewport) }
                else if editor.state.selected { editor.change("deselect", viewport: viewport) }
                else { editor.requestClose() }
            }
            .onDeleteCommand {
                if !textFocused { editor.change("delete", viewport: viewport) }
            }
        }
        .background {
            InterfaceSurface(fill: CaptureTokens.editorSurface, roundness: CaptureTokens.editorRadius)
        }
        .clipShape(.rect(cornerRadius: CaptureTokens.editorRadius))
    }

    private func toolbar(_ viewport: CGSize) -> some View {
        HStack(spacing: CaptureTokens.spacing) {
            ForEach(tools.indices, id: \.self) { index in
                Button(tools[index].0, systemImage: tools[index].1) {
                    editor.change("tool", ["number": index + 1], viewport: viewport)
                }
                .labelStyle(.iconOnly)
                .help(tools[index].0)
                .accessibilityAddTraits(editor.state.tool == index + 1 ? .isSelected : [])
                .keyboardShortcut(KeyEquivalent(Character(String(index + 1))), modifiers: [])
                .buttonStyle(.bordered)
                .tint(editor.state.tool == index + 1 ? .accentColor : nil)
            }
            Spacer()
            Menu("Style") {
                Picker("Color", selection: $editor.color) {
                    ForEach(colors.indices, id: \.self) { Text(colors[$0]).tag($0) }
                }
                Picker("Stroke", selection: $editor.stroke) {
                    Text("Thin").tag(0)
                    Text("Medium").tag(1)
                    Text("Thick").tag(2)
                }
                Picker("Blur", selection: $editor.blur) {
                    Text("Pixelate").tag(0)
                    Text("Soft").tag(1)
                }
                Picker("Text Size", selection: $editor.textSize) {
                    ForEach(textSizes, id: \.self) { Text("\($0) pt").tag($0) }
                }
            }
            .fixedSize()
        }
        .disabled(editor.busy)
        .onChange(of: editor.color) { editor.style(viewport) }
        .onChange(of: editor.stroke) { editor.style(viewport) }
        .onChange(of: editor.blur) { editor.style(viewport) }
        .onChange(of: editor.textSize) { editor.style(viewport) }
    }

    private func image(_ viewport: CGSize) -> some View {
        let scale = min(viewport.width / Double(editor.state.width), viewport.height / Double(editor.state.height))
        let size = CGSize(width: Double(editor.state.width) * scale, height: Double(editor.state.height) * scale)
        return ZStack(alignment: .topLeading) {
            if let preview = editor.preview {
                Image(decorative: preview.image, scale: preview.scale)
                    .resizable()
                    .frame(width: size.width, height: size.height)
            }
            if let crop = editor.state.crop {
                let box = rect(crop, scale: scale)
                Rectangle().strokeBorder(.primary)
                    .frame(width: box.width, height: box.height)
                    .offset(x: box.minX, y: box.minY)
                    .allowsHitTesting(false)
            }
            if let text = editor.state.text {
                let box = rect(text.bounds, scale: scale)
                TextField("Text", text: Binding(get: { editor.state.text?.value ?? "" }, set: {
                    editor.change("text", ["value": $0])
                }))
                .textFieldStyle(.roundedBorder)
                .focused($textFocused)
                .frame(width: max(box.width, CaptureTokens.textFieldMinimum))
                .offset(x: box.minX, y: box.minY)
                .onAppear { textFocused = true }
                .onSubmit { editor.change("commit_text", viewport: viewport) }
            }
        }
        .frame(width: size.width, height: size.height)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 0)
                .onChanged { value in
                    guard !editor.busy, scale > 0 else { return }
                    if !gestureStarted {
                        gestureStarted = true
                        editor.change("down", point(value.startLocation, scale: scale))
                    }
                    editor.change("move", point(value.location, scale: scale), viewport: viewport)
                }
                .onEnded { value in
                    guard gestureStarted else { return }
                    gestureStarted = false
                    var fields = point(value.location, scale: scale)
                    fields["distance"] = hypot(value.translation.width, value.translation.height)
                    editor.change("up", fields, viewport: viewport)
                }
        )
    }

    private func point(_ point: CGPoint, scale: Double) -> [String: Double] {
        ["x": point.x / scale, "y": point.y / scale]
    }

    private func rect(_ values: [Double], scale: Double) -> CGRect {
        guard values.count == 4 else { return .zero }
        return CGRect(x: values[0] * scale, y: values[1] * scale, width: values[2] * scale, height: values[3] * scale)
    }

    private func canvas(_ size: CGSize) -> CGSize {
        CGSize(width: max(1, size.width - 2 * CaptureTokens.padding),
               height: max(1, size.height - CaptureTokens.editorChrome))
    }
}
