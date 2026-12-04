// One entry of a menu that a feature offers on another surface, such as Capture's commands in the launcher.
struct MenuCommand: Identifiable {
    let id: Int
    let title: String
    let enabled: Bool
    let checked: Bool
    let separated: Bool
    let run: () -> Void
}
