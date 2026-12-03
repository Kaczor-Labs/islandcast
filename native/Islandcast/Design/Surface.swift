import SwiftUI

enum InterfaceDesign {
    static let grow: TimeInterval = 0.18
    static let shrink: TimeInterval = 0.12
    static let highlightHold: TimeInterval = 2
    static let selection = Color(nsColor: .selectedContentBackgroundColor)
    static let highlight = Color.accentColor.opacity(0.25)
    static let keycap = Color.primary.opacity(0.10)
    static let outline = Color.primary.opacity(0.46)
    static let editorInk = NSColor.labelColor
    static let editorCaret = NSColor.controlAccentColor
}

struct InterfaceSurface: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    let fill: Color
    var roundness: CGFloat
    var tint: Double = 0
    var interactive = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: roundness)
        Group {
            if #available(macOS 26, *), !reduceTransparency, contrast != .increased {
                if interactive {
                    Color.clear.glassEffect(.regular.tint(fill.opacity(tint)).interactive(), in: shape)
                } else {
                    Color.clear.glassEffect(.regular.tint(fill.opacity(tint)), in: shape)
                }
            } else {
                shape.fill(fill)
            }
        }
        .overlay {
            if contrast == .increased {
                shape.strokeBorder(InterfaceDesign.outline)
            }
        }
    }
}
