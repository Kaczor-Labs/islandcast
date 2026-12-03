import AppKit
import SwiftUI

/*
 Nested /* block comment */ with fake violations:
 Color.red
 Image(systemName: "sparkles")
 DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {}
 */
private let commentDoc = "Color.blue Image(systemName: \"wand.and.stars\")"
private let rawStr = #"""
Color(red: 1, green: 0, blue: 0)
.scaleEffect(1.2)
"""#

struct SlopView: View {
    @State private var active = false
    @State private var query = ""
    @State private var enabled = true

    var body: some View {
        ScrollView {
            VStack {
                ForEach(0..<10, id: \.self) { index in
                    HStack {
                        Image(systemName: "star.fill")
                        Image(systemName: "sparkles")
                        Circle().fill(Color.accentColor).frame(width: 8, height: 8)
                        Image(systemName: "bolt.fill")
                            .accessibilityHidden(true)
                            .padding(6)
                            .background(Color.accentColor, in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius))
                        Text("Row \(index)")
                            .font(.system(size: 14))
                    }
                    .onTapGesture { active.toggle() }
                }
            }
        }
        .ignoresSafeArea(.all)
        .background(Color(red: 14/255.0, green: 15/255.0, blue: 18/255.0))
        .shadow(color: .blue, radius: 12)
        .blur(radius: active ? 4 : 0)
        .animation(.easeIn(duration: RoleTokens.islandGrow), value: active)
        .scaleEffect(active ? 1.05 : 1.0)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: RoleTokens.launcherRadius))
        .background(.ultraThinMaterial)
        .overlay(Rectangle().fill(.thinMaterial))
        .overlay {
            Button("Run") {}
                .focusable()
                .focusEffectDisabled()
            Toggle("Flag", isOn: $enabled)
                .background(RoleTokens.launcherSurface)
                .clipShape(RoundedRectangle(cornerRadius: RoleTokens.launcherRowRadius))
            TimelineView(.animation) { _ in EmptyView() }
        }
        .onAppear {
            withAnimation(.bouncy) { active = true }
            DispatchQueue.main.asyncAfter(deadline: .now()) {}
        }
    }
}

struct SlopRep: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { NSView() }
    func updateNSView(_ nsView: NSView, context: Context) {}
}

struct SlopFocusHost: View {
    var body: some View {
        SlopRep().focusable()
    }
}

final class SlopPanel: NSPanel {
    func openBad(view: NSView) {
        autorecalculatesKeyViewLoop = true
        view.nextKeyView = nil
        view.window?.makeFirstResponder(view)
        view.becomeFirstResponder()
        makeKeyAndOrderFront(nil)
    }
}

func stopIdleChecks() {
    _ = Timer.publish(every: 1, on: .main, in: .common)
    _ = Animation.default.repeatForever()
}
