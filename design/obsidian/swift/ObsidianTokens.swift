// Generated from tokens/tokens.json by scripts/build-tokens.py. Edit tokens.json, not this file.
// OBSIDIAN 3.2.0 (CHANGELOG.md).
import SwiftUI

public enum ObsidianTokens {
    public static let version = "3.2.0"

    public enum Finish: String, CaseIterable, Sendable {
        case graphite, liquid, noir

        public var tokens: FinishTokens {
            switch self {
            case .graphite: return FinishTokens(
                canvas: Color(.sRGB, red: 6 / 255.0, green: 7 / 255.0, blue: 9 / 255.0),
                card: Color(.sRGB, red: 16 / 255.0, green: 18 / 255.0, blue: 21 / 255.0),
                cardLow: Color(.sRGB, red: 23 / 255.0, green: 25 / 255.0, blue: 30 / 255.0),
                popover: Color(.sRGB, red: 27 / 255.0, green: 29 / 255.0, blue: 35 / 255.0),
                elevated: Color(.sRGB, red: 36 / 255.0, green: 38 / 255.0, blue: 44 / 255.0),
                border: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.08),
                borderStrong: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.14),
                borderSubtle: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.05),
                barTint: Color(.sRGB, red: 24 / 255.0, green: 25 / 255.0, blue: 28 / 255.0, opacity: 0.88),
                paneTint: Color(.sRGB, red: 32 / 255.0, green: 33 / 255.0, blue: 37 / 255.0, opacity: 0.88),
                sheetTint: Color(.sRGB, red: 40 / 255.0, green: 42 / 255.0, blue: 46 / 255.0, opacity: 0.92),
                barSolid: Color(.sRGB, red: 23 / 255.0, green: 25 / 255.0, blue: 30 / 255.0),
                paneSolid: Color(.sRGB, red: 27 / 255.0, green: 29 / 255.0, blue: 35 / 255.0),
                sheetSolid: Color(.sRGB, red: 27 / 255.0, green: 29 / 255.0, blue: 35 / 255.0),
                glassEdge: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.12),
                glassRule: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16),
                edgeLight: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.08),
                edgeLightStrong: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.12),
                edgeLightModal: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16)
            )
            case .liquid: return FinishTokens(
                canvas: Color(.sRGB, red: 0 / 255.0, green: 0 / 255.0, blue: 0 / 255.0),
                card: Color(.sRGB, red: 10 / 255.0, green: 10 / 255.0, blue: 10 / 255.0),
                cardLow: Color(.sRGB, red: 15 / 255.0, green: 15 / 255.0, blue: 15 / 255.0),
                popover: Color(.sRGB, red: 26 / 255.0, green: 26 / 255.0, blue: 26 / 255.0),
                elevated: Color(.sRGB, red: 41 / 255.0, green: 41 / 255.0, blue: 41 / 255.0),
                border: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.1),
                borderStrong: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16),
                borderSubtle: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.06),
                barTint: Color(.sRGB, red: 0 / 255.0, green: 0 / 255.0, blue: 0 / 255.0, opacity: 0.76),
                paneTint: Color(.sRGB, red: 0 / 255.0, green: 0 / 255.0, blue: 0 / 255.0, opacity: 0.8),
                sheetTint: Color(.sRGB, red: 40 / 255.0, green: 42 / 255.0, blue: 46 / 255.0, opacity: 0.92),
                barSolid: Color(.sRGB, red: 15 / 255.0, green: 15 / 255.0, blue: 15 / 255.0),
                paneSolid: Color(.sRGB, red: 26 / 255.0, green: 26 / 255.0, blue: 26 / 255.0),
                sheetSolid: Color(.sRGB, red: 26 / 255.0, green: 26 / 255.0, blue: 26 / 255.0),
                glassEdge: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.24),
                glassRule: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16),
                edgeLight: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16),
                edgeLightStrong: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.24),
                edgeLightModal: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.3)
            )
            case .noir: return FinishTokens(
                canvas: Color(.sRGB, red: 3 / 255.0, green: 3 / 255.0, blue: 5 / 255.0),
                card: Color(.sRGB, red: 5 / 255.0, green: 5 / 255.0, blue: 7 / 255.0),
                cardLow: Color(.sRGB, red: 11 / 255.0, green: 11 / 255.0, blue: 13 / 255.0),
                popover: Color(.sRGB, red: 18 / 255.0, green: 18 / 255.0, blue: 20 / 255.0),
                elevated: Color(.sRGB, red: 26 / 255.0, green: 26 / 255.0, blue: 29 / 255.0),
                border: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.09),
                borderStrong: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16),
                borderSubtle: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.065),
                barTint: Color(.sRGB, red: 8 / 255.0, green: 8 / 255.0, blue: 10 / 255.0, opacity: 0.78),
                paneTint: Color(.sRGB, red: 8 / 255.0, green: 8 / 255.0, blue: 10 / 255.0, opacity: 0.82),
                sheetTint: Color(.sRGB, red: 40 / 255.0, green: 42 / 255.0, blue: 46 / 255.0, opacity: 0.92),
                barSolid: Color(.sRGB, red: 11 / 255.0, green: 11 / 255.0, blue: 13 / 255.0),
                paneSolid: Color(.sRGB, red: 18 / 255.0, green: 18 / 255.0, blue: 20 / 255.0),
                sheetSolid: Color(.sRGB, red: 18 / 255.0, green: 18 / 255.0, blue: 20 / 255.0),
                glassEdge: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.13),
                glassRule: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.1),
                edgeLight: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.04),
                edgeLightStrong: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.07),
                edgeLightModal: Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.14)
            )
            }
        }
    }

    public struct FinishTokens: Sendable {
        public let canvas: Color
        public let card: Color
        public let cardLow: Color
        public let popover: Color
        public let elevated: Color
        public let border: Color
        public let borderStrong: Color
        public let borderSubtle: Color
        public let barTint: Color
        public let paneTint: Color
        public let sheetTint: Color
        public let barSolid: Color
        public let paneSolid: Color
        public let sheetSolid: Color
        public let glassEdge: Color
        public let glassRule: Color
        public let edgeLight: Color
        public let edgeLightStrong: Color
        public let edgeLightModal: Color
    }

    public enum Ink {
        public static let foregroundStrong = Color(.sRGB, red: 244 / 255.0, green: 245 / 255.0, blue: 247 / 255.0)
        public static let foreground = Color(.sRGB, red: 194 / 255.0, green: 197 / 255.0, blue: 203 / 255.0)
        public static let mutedForeground = Color(.sRGB, red: 142 / 255.0, green: 146 / 255.0, blue: 154 / 255.0)
        public static let primary = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0)
        public static let destructive = Color(.sRGB, red: 255 / 255.0, green: 130 / 255.0, blue: 122 / 255.0)
        public static let glassMutedForegroundSecondary = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.72)
        public static let glassMutedForegroundTertiary = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.6)
        public static let glassDestructive = Color(.sRGB, red: 255 / 255.0, green: 179 / 255.0, blue: 179 / 255.0)
        public static let glassHover = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.08)
        public static let glassPressed = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.14)
        public static let glassCursor = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.16)
        public static let glassDestructiveWash = Color(.sRGB, red: 255 / 255.0, green: 130 / 255.0, blue: 122 / 255.0, opacity: 0.16)
        public static let rowSelected = Color(.sRGB, red: 255 / 255.0, green: 255 / 255.0, blue: 255 / 255.0, opacity: 0.37)
    }

    public enum Palette {
        public static let greenBright = Color(.sRGB, red: 134 / 255.0, green: 211 / 255.0, blue: 155 / 255.0)
        public static let amberBright = Color(.sRGB, red: 232 / 255.0, green: 198 / 255.0, blue: 106 / 255.0)
        public static let redBright = Color(.sRGB, red: 255 / 255.0, green: 130 / 255.0, blue: 122 / 255.0)
    }

    public enum Theme {
        public static let opacityDisabled = Double(0.45)
    }

    public enum Spacing {
        public static let space1 = CGFloat(4)
        public static let space2 = CGFloat(8)
        public static let space3 = CGFloat(12)
        public static let space4 = CGFloat(16)
        public static let space5 = CGFloat(20)
        public static let space6 = CGFloat(24)
        public static let space7 = CGFloat(32)
        public static let space8 = CGFloat(48)
        public static let space9 = CGFloat(64)
        public static let space10 = CGFloat(80)
        public static let radiusSm = CGFloat(10)
        public static let radius = CGFloat(18)
        public static let radiusMd = CGFloat(18)
        public static let radiusLg = CGFloat(26)
        public static let radiusXl = CGFloat(16)
        public static let radius2xl = CGFloat(24)
        public static let radiusPill = CGFloat(9999)
    }

    public enum Motion {
        public static let transitionFast = Double(0.12)
        public static let transitionBase = Double(0.12)
        public static let transitionSpring = Double(0.18)
        public static let transitionSlow = Double(0.32)
        public static let springResponse = Double(0.44)
        public static let springDampingFraction = Double(0.86)
    }

    public enum Glass {
        public static let radiusIsland = CGFloat(26)
    }
}
