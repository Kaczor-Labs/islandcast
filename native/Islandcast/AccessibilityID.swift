// Stable accessibility identifiers for VoiceOver and UI automation. Dynamic parts come from model ids
// and preference keys, never from display text or a list position. Tests read the same builders.
enum AccessibilityID {
    static let pill = "island.pill"
    static let search = "launcher.search"
    static func launcherRow(_ item: String) -> String { "launcher.row.\(item)" }
    static func settingsSidebar(_ page: SettingsPage) -> String { "settings.sidebar.\(page)" }
    static func settingsToggle(_ key: String) -> String { "settings.toggle.\(key)" }
    static func captureControl(_ name: String) -> String { "settings.capture.\(name)" }
}
