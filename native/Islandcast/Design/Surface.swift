import SwiftUI

enum InterfaceDesign {
    static let highlightHold: TimeInterval = 2
    static let selection = Color.white.opacity(0.18)
    static let selectionOutline = Color.white.opacity(0.16)
    static let cardFill = Color.white.opacity(0.065)
    static let cardOutline = Color.white.opacity(0.10)
    static let highlight = Color.white.opacity(0.16)
    static let keycap = Color.white.opacity(0.10)
    static let outline = Color.white.opacity(0.46)
    static let progressTrack = Color.white.opacity(0.14)
    static let progressFill = Color.white.opacity(0.90)
    static let good = Color.green
    static let warn = Color.orange
    static let danger = Color.red
    static let destructive = Color.red
    static let editorInk = NSColor.labelColor
    static let editorCaret = NSColor.labelColor
}

struct InterfaceSurface: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    let fill: Color
    var roundness: CGFloat
    var tint: Double = 0
    var interactive = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: roundness, style: .continuous)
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

/// Hardware-notch silhouette: concave top ears flare into the menu bar, convex bottom corners hang below.
struct NotchShape: Shape {
    nonisolated static let earRadius: CGFloat = 6
    var topCornerRadius: CGFloat = NotchShape.earRadius
    var bottomCornerRadius: CGFloat = RoleTokens.islandOuterRadius

    var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { AnimatablePair(topCornerRadius, bottomCornerRadius) }
        set {
            topCornerRadius = newValue.first
            bottomCornerRadius = newValue.second
        }
    }

    func path(in rect: CGRect) -> Path {
        let top = max(0, min(topCornerRadius, rect.width / 4, rect.height / 2))
        let bottom = max(0, min(bottomCornerRadius, rect.height - top, (rect.width - 2 * top) / 2))
        var path = Path()
        path.move(to: CGPoint(x: rect.minX, y: rect.minY))
        path.addQuadCurve(to: CGPoint(x: rect.minX + top, y: rect.minY + top),
                          control: CGPoint(x: rect.minX + top, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.minX + top, y: rect.maxY - bottom))
        path.addQuadCurve(to: CGPoint(x: rect.minX + top + bottom, y: rect.maxY),
                          control: CGPoint(x: rect.minX + top, y: rect.maxY))
        path.addLine(to: CGPoint(x: rect.maxX - top - bottom, y: rect.maxY))
        path.addQuadCurve(to: CGPoint(x: rect.maxX - top, y: rect.maxY - bottom),
                          control: CGPoint(x: rect.maxX - top, y: rect.maxY))
        path.addLine(to: CGPoint(x: rect.maxX - top, y: rect.minY + top))
        path.addQuadCurve(to: CGPoint(x: rect.maxX, y: rect.minY),
                          control: CGPoint(x: rect.maxX - top, y: rect.minY))
        path.closeSubpath()
        return path
    }
}

/// Variant A module card inside the black island.
struct IslandCard<Content: View>: View {
    @Environment(\.colorSchemeContrast) private var contrast
    private let content: Content

    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: RoleTokens.cardRadius, style: .continuous)
        content
            .padding(RoleTokens.cardPadding)
            .background(shape.fill(InterfaceDesign.cardFill))
            .overlay(shape.strokeBorder(contrast == .increased ? InterfaceDesign.outline : InterfaceDesign.cardOutline))
    }
}
