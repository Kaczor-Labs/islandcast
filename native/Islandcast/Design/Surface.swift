import Foundation
import SwiftUI

// White is the one accent. Colour is kept for a status the data names, through `StatusTone`.
enum InterfaceDesign {
    static let highlightHold: TimeInterval = 2
    static let spacing: CGFloat = 8
    static let radius = RoleTokens.launcherRowRadius
    static let hairlineWidth: CGFloat = 1
    static let rowIcon: CGFloat = 24
    static let controlHeight: CGFloat = 24
    static let fieldHeight: CGFloat = 32
    static let meterHeight: CGFloat = 4
    static let switchSize = CGSize(width: 32, height: 18)
    static let dot: CGFloat = 6
    static let panelTint = 0.82
    static let accent = Color.white
    static let accentInk = Color.black
    static let selection = Color.white.opacity(0.12)
    static let highlight = Color.white.opacity(0.16)
    static let keycap = Color.white.opacity(0.10)
    static let card = Color.white.opacity(0.04)
    static let control = Color.white.opacity(0.08)
    static let pressed = Color.white.opacity(0.16)
    static let hairline = Color.white.opacity(0.10)
    static let focus = Color.white.opacity(0.55)
    static let knob = Color.white.opacity(0.62)
    static let outline = Color.primary.opacity(0.46)
    static let editorInk = NSColor.labelColor
    static let editorCaret = NSColor.white
    static let editorSelection = NSColor.white.withAlphaComponent(0.24)
    static var editorFont: NSFont { .preferredFont(forTextStyle: .title3) }
    static var editorLineHeight: CGFloat {
        let font = editorFont
        return ceil(font.ascender - font.descender + font.leading)
    }
}

enum StatusTone: Equatable {
    case neutral, success, warning, danger

    var color: Color {
        switch self {
        case .neutral: .primary
        case .success: .green
        case .warning: .orange
        case .danger: .red
        }
    }
}

// The island's outline moves as a critically damped spring: it never overshoots, and it is at rest
// when its window ends. `settled` is the spring's phase a thousandth short of the target, so a window
// of the grow token is the spring SwiftUI calls `duration: 0.12, bounce: 0`.
enum PanelMotion {
    static let settled = 9.23

    static func progress(_ fraction: Double) -> Double {
        guard fraction > 0 else { return 0 }
        guard fraction < 1 else { return 1 }
        func travelled(_ phase: Double) -> Double { 1 - (1 + phase) * exp(-phase) }
        return travelled(settled * fraction) / travelled(settled)
    }
}

// The editor a window lends its text fields. A field sets the system accent on its caret and selection
// each time it takes the editor, so the editor keeps its own white ones whatever it is handed.
final class MonochromeFieldEditor: NSTextView {
    static func make() -> MonochromeFieldEditor {
        let editor = MonochromeFieldEditor(frame: .zero)
        editor.isFieldEditor = true
        editor.insertionPointColor = InterfaceDesign.editorCaret
        editor.selectedTextAttributes = [:]
        return editor
    }

    override var insertionPointColor: NSColor? {
        get { super.insertionPointColor }
        set { super.insertionPointColor = newValue == InterfaceDesign.editorCaret ? newValue : InterfaceDesign.editorCaret }
    }

    override var selectedTextAttributes: [NSAttributedString.Key: Any] {
        get { super.selectedTextAttributes }
        set { super.selectedTextAttributes = newValue.merging([.backgroundColor: InterfaceDesign.editorSelection]) { $1 } }
    }
}

// Glass is a window's own surface only: the island's outline, and the capture editor and trimmer windows.
// Nothing inside a surface is glass. Without glass the surface is solid and a hairline marks its edge.
struct InterfaceSurface: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    let fill: Color
    var roundness: CGFloat
    var tint: Double = 0
    var interactive = false

    private var solid: Bool {
        if #available(macOS 26, *) { return reduceTransparency || contrast == .increased }
        return true
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: roundness)
        Group {
            if #available(macOS 26, *), !solid {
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
            if solid {
                shape.strokeBorder(contrast == .increased ? InterfaceDesign.outline : InterfaceDesign.hairline,
                                   lineWidth: InterfaceDesign.hairlineWidth)
            }
        }
    }
}
