import AppKit
import SwiftUI

enum CaptureTokens {
    static let selectionShade = NSColor.shadowColor.withAlphaComponent(0.55)
    static let selectionBorder = NSColor.alternateSelectedControlTextColor
    static let selectionText = NSColor.labelColor
    static let selectionLabel = NSColor.windowBackgroundColor
    static let editorSurface = RoleTokens.launcherSurface
    static let editorRadius = RoleTokens.launcherRadius
    static let padding: CGFloat = 12
    static let spacing: CGFloat = 8
    static let editorChrome: CGFloat = 110
    static let editorScreenFraction = 0.85
    static let editorFallback = CGSize(width: 960, height: 640)
    static let editorMinimum = CGSize(width: 520, height: 380)
    static let textFieldMinimum: CGFloat = 80
    static let trimmerSize = CGSize(width: 720, height: 480)
    static let filmstripFrame = CGSize(width: 160, height: 90)
    static let filmstripHeight: CGFloat = 56
}
