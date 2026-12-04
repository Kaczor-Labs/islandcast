import SwiftUI

enum StatusTone {
    case neutral
    case success
    case warning
    case danger

    var color: Color {
        switch self {
        case .neutral: InterfaceDesign.accent
        case .success: InterfaceDesign.statusSuccess
        case .warning: InterfaceDesign.statusWarning
        case .danger: InterfaceDesign.statusDanger
        }
    }
}

enum InterfaceDesign {
    static let highlightHold: TimeInterval = 2
    static let accent = Color.primary
    static let selection = Color.primary.opacity(0.14)
    static let selectionBorder = Color.primary.opacity(0.22)
    static let highlight = Color.primary.opacity(0.20)
    static let cardSurface = Color(red: 24 / 255.0, green: 25 / 255.0, blue: 30 / 255.0)
    static let chromeSurface = Color(red: 16 / 255.0, green: 17 / 255.0, blue: 21 / 255.0)
    static let hairline = Color.primary.opacity(0.10)
    static let hairlineStrong = Color.primary.opacity(0.18)
    static let keycap = Color.primary.opacity(0.08)
    static let keycapBorder = Color.primary.opacity(0.16)
    static let badgeFill = Color.primary.opacity(0.09)
    static let outline = Color.primary.opacity(0.46)
    static let editorInk = NSColor.labelColor
    static let editorCaret = NSColor.labelColor
    static let statusSuccess = Color(nsColor: .systemGreen)
    static let statusWarning = Color(nsColor: .systemOrange)
    static let statusDanger = Color(nsColor: .systemRed)

    static let spaceXS: CGFloat = 4
    static let spaceSM: CGFloat = 8
    static let spaceMD: CGFloat = 12
    static let spaceLG: CGFloat = 16
    static let spaceXL: CGFloat = 24
    static let cardRadius: CGFloat = RoleTokens.launcherRowRadius
    static let hairlineWidth: CGFloat = 1

    static let spring = Animation.spring(duration: RoleTokens.islandGrow, bounce: 0)
    static let microSpring = Animation.spring(duration: RoleTokens.islandShrink, bounce: 0)
}

struct InterfaceSurface: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast
    let fill: Color
    var roundness: CGFloat
    var tint: Double = 0
    var interactive = false
    var glass = true

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: roundness)
        Group {
            if glass, #available(macOS 26, *), !reduceTransparency, contrast != .increased {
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
                shape.strokeBorder(InterfaceDesign.outline, lineWidth: InterfaceDesign.hairlineWidth)
            } else if roundness > 0 {
                shape.strokeBorder(InterfaceDesign.hairline, lineWidth: InterfaceDesign.hairlineWidth)
            }
        }
    }
}

struct HairlineDivider: View {
    var vertical = false

    var body: some View {
        Rectangle()
            .fill(InterfaceDesign.hairline)
            .frame(width: vertical ? InterfaceDesign.hairlineWidth : nil,
                   height: vertical ? nil : InterfaceDesign.hairlineWidth)
    }
}

struct ModuleCard<Content: View>: View {
    let title: String?
    let content: Content

    init(_ title: String? = nil, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
            if let title, !title.isEmpty {
                Text(title)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, InterfaceDesign.spaceXS)
            }
            VStack(alignment: .leading, spacing: InterfaceDesign.spaceSM) {
                content
            }
            .padding(InterfaceDesign.spaceMD)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(InterfaceDesign.cardSurface, in: RoundedRectangle(cornerRadius: InterfaceDesign.cardRadius))
            .overlay {
                RoundedRectangle(cornerRadius: InterfaceDesign.cardRadius)
                    .strokeBorder(InterfaceDesign.hairline, lineWidth: InterfaceDesign.hairlineWidth)
            }
        }
    }
}

struct KeycapBadge: View {
    let title: String

    var body: some View {
        Text(title)
            .font(.caption2.weight(.medium).monospaced())
            .foregroundStyle(.secondary)
            .padding(.horizontal, InterfaceDesign.spaceXS)
            .padding(.vertical, 2)
            .background(InterfaceDesign.keycap, in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius))
            .overlay {
                RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius)
                    .strokeBorder(InterfaceDesign.keycapBorder, lineWidth: InterfaceDesign.hairlineWidth)
            }
    }
}

struct StatusChip: View {
    let text: String
    var symbol: String? = nil
    var tone: StatusTone = .neutral

    var body: some View {
        HStack(spacing: InterfaceDesign.spaceXS) {
            if let symbol {
                Image(systemName: symbol)
                    .foregroundStyle(tone.color)
                    .accessibilityHidden(true)
            }
            Text(text)
                .foregroundStyle(tone == .neutral ? AnyShapeStyle(.secondary) : AnyShapeStyle(tone.color))
        }
        .font(.caption2.weight(.medium))
        .padding(.horizontal, InterfaceDesign.spaceSM)
        .padding(.vertical, 2)
        .background(InterfaceDesign.badgeFill, in: Capsule())
        .overlay {
            Capsule()
                .strokeBorder(tone == .neutral ? InterfaceDesign.hairline : tone.color.opacity(0.35),
                              lineWidth: InterfaceDesign.hairlineWidth)
        }
    }
}

struct ProgressMeter: View {
    let value: Double
    var tone: StatusTone = .neutral
    var label: String? = nil

    var body: some View {
        let clamped = min(1, max(0, value))
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(InterfaceDesign.hairline)
                Capsule()
                    .fill(tone.color)
                    .frame(width: max(0, geometry.size.width * clamped))
            }
        }
        .frame(height: InterfaceDesign.spaceXS)
        .accessibilityElement()
        .accessibilityLabel(label ?? "Progress")
        .accessibilityValue("\(Int((clamped * 100).rounded()))%")
    }
}
