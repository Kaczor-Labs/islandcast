// One entry of a menu that a feature offers on another surface, such as Capture's commands in the launcher.
struct MenuCommand: Identifiable {
    let id: Int
    let title: String
    let enabled: Bool
    let checked: Bool
    let separated: Bool
    // Ends something that is running, so it is offered wherever the launcher is open.
    let urgent: Bool
    let run: () -> Void
}
