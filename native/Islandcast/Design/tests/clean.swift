import AppKit
import SwiftUI

/*
 Outer comment
 /* Inner comment with fake Color.red and Image(systemName: "wand.and.stars") */
 .scaleEffect(1.5)
 DispatchQueue.main.asyncAfter(deadline: .now()) {}
 */
private let safeDoc = "Image(systemName: \"sparkles\") Color.red .becomeFirstResponder()"
private let safeMulti = """
.ignoresSafeArea(.all)
withAnimation(.easeIn) {}
"""

struct CleanView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focused: Bool
    @State private var expanded = false
    @State private var choice = 0
    let onSelect: () -> Void

    var body: some View {
        ZStack {
            InterfaceSurface(fill: RoleTokens.launcherSurface, roundness: RoleTokens.launcherRadius)
                .ignoresSafeArea(.all)
            VStack {
                if #available(macOS 26, *) {
                    Color.clear
                        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: RoleTokens.launcherRadius))
                }
                ScrollView {
                    LazyVStack {
                        ForEach(0..<4, id: \.self) { index in
                            HStack {
                                Image(systemName: "bolt.fill")
                                    .accessibilityHidden(true)
                                Text("Item \(index)")
                                    .font(.callout)
                            }
                            .onTapGesture { onSelect() }
                            .accessibilityAddTraits(.isButton)
                        }
                    }
                }
                Button(action: onSelect) {
                    Image(systemName: "chevron.left")
                }
                .accessibilityLabel("Back")
                .buttonStyle(.plain)
                .focusEffectDisabled()
                .overlay {
                    if focused {
                        RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius)
                            .strokeBorder(InterfaceDesign.outline)
                    }
                }
                Label("Calendar", systemImage: "calendar")
                Label { Text("Sync") } icon: { Image(systemName: "arrow.triangle.2.circlepath") }
                Picker("Mode", selection: $choice) {
                    ForEach([0, 1], id: \.self) { Text("\($0)").tag($0) }
                }
                Toggle("Show animation", isOn: $expanded)
                    .backgroundStyle(.quaternary)
                    .padding(4)
                Text("Preview")
                    .shadow(color: .black.opacity(0.3), radius: RoleTokens.launcherRadius)
            }
            .onChange(of: expanded) { _, value in
                if reduceMotion {
                    expanded = value
                } else {
                    withAnimation(.easeOut(duration: RoleTokens.islandGrow)) { expanded = value }
                }
            }
        }
    }
}

final class CleanPanel: NSPanel {
    init() {
        super.init(
            contentRect: .zero,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        becomesKeyOnlyIfNeeded = true
    }

    func showClean() {
        makeKeyAndOrderFront(nil)
    }
}
