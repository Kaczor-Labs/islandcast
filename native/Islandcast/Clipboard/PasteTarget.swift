import AppKit
import Carbon

@MainActor
struct PasteDestination {
    let pid: pid_t
    let isTerminated: () -> Bool
    let post: () -> Void
}

@MainActor
final class PasteTarget {
    static let eventTag: Int64 = 0x49534354

    @MainActor
    struct Environment {
        var frontmost: () -> pid_t? = { NSWorkspace.shared.frontmostApplication?.processIdentifier }
        var secureInput: () -> Bool = { IsSecureEventInputEnabled() }
        var focused: (pid_t) -> AXUIElement? = { PasteTarget.focusedField($0) }
        var attribute: (AXUIElement, String) -> CFTypeRef? = { PasteTarget.attribute($0, $1) }
    }

    let pid: pid_t
    let field: AXUIElement?
    private let application: NSRunningApplication?
    private let environment: Environment
    private weak var responder: NSResponder?
    private weak var window: NSWindow?

    convenience init(_ application: NSRunningApplication, window: NSWindow? = nil) {
        self.init(pid: application.processIdentifier, application: application, window: window)
    }

    init(pid: pid_t, application: NSRunningApplication? = nil, window: NSWindow? = nil,
         environment: Environment = .init()) {
        self.pid = pid
        self.application = application
        self.environment = environment
        self.window = window
        responder = window?.firstResponder
        field = environment.secureInput() ? nil : environment.focused(pid)
    }

    var destination: PasteDestination {
        PasteDestination(pid: pid, isTerminated: { self.application?.isTerminated == true },
                         post: { _ = self.postPaste() })
    }

    private var isLocal: Bool { pid == ProcessInfo.processInfo.processIdentifier }
    private var isCurrent: Bool {
        application?.isTerminated != true && environment.frontmost() == pid
    }

    var selectedText: String? {
        guard let field, matchesFocus(forSelection: true) else { return nil }
        let text: String
        if let selected = environment.attribute(field, kAXSelectedTextAttribute) as? String, !selected.isEmpty {
            text = selected
        } else {
            guard matchesFocus(forSelection: true), let snapshot = read(field),
                  let range = Range(snapshot.range, in: snapshot.value) else { return nil }
            text = String(snapshot.value[range])
        }
        return matchesFocus(forSelection: true) ? text : nil
    }

    var hasSameEditableField: Bool {
        guard let field, matchesFocus(forSelection: false) else { return false }
        let role = environment.attribute(field, kAXRoleAttribute) as? String
        return !environment.secureInput() && [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole].contains(role ?? "")
    }

    private func matchesFocus(forSelection: Bool) -> Bool {
        guard !environment.secureInput(), application?.isTerminated != true, let field else { return false }
        let frontmost = environment.frontmost()
        guard frontmost == pid || (forSelection && frontmost == ProcessInfo.processInfo.processIdentifier),
              let focused = environment.focused(pid), CFEqual(field, focused) else { return false }
        let subrole = environment.attribute(field, kAXSubroleAttribute) as? String
        return !environment.secureInput() && subrole != kAXSecureTextFieldSubrole
    }

    struct Snapshot: Equatable {
        let value: String
        let range: NSRange
    }

    func snapshot() -> Snapshot? {
        guard hasSameEditableField, let field else { return nil }
        return read(field)
    }

    private func read(_ field: AXUIElement) -> Snapshot? {
        guard let value = environment.attribute(field, kAXValueAttribute) as? String,
              let selection = environment.attribute(field, kAXSelectedTextRangeAttribute),
              CFGetTypeID(selection) == AXValueGetTypeID() else { return nil }
        var range = CFRange()
        let axValue = unsafeDowncast(selection, to: AXValue.self)
        guard AXValueGetValue(axValue, .cfRange, &range), range.location >= 0, range.length >= 0,
              range.location <= value.utf16.count, range.length <= value.utf16.count - range.location else { return nil }
        return Snapshot(value: value, range: NSRange(location: range.location, length: range.length))
    }

    func replace(before: Snapshot, start: Int, end: Int, text: String, value: String, caret: Int) -> Bool {
        guard snapshot() == before, let field, start <= end,
              setRange(CFRange(location: start, length: end - start), in: field) else { return false }
        guard AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute as CFString, text as CFString) == .success else {
            _ = setRange(CFRange(location: before.range.location, length: before.range.length), in: field)
            return false
        }
        guard setRange(CFRange(location: caret, length: 0), in: field) else { return false }
        return snapshot() == Snapshot(value: value, range: NSRange(location: caret, length: 0))
    }

    private func postPaste() -> Bool {
        guard !environment.secureInput(), isCurrent else { return false }
        if isLocal {
            guard let window, window.isKeyWindow, let responder,
                  window.firstResponder === responder else { return false }
            return NSApp.sendAction(#selector(NSText.paste(_:)), to: responder, from: nil)
        }
        guard AXIsProcessTrusted(),
              let down = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(kVK_ANSI_V), keyDown: true),
              let up = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(kVK_ANSI_V), keyDown: false) else { return false }
        for event in [down, up] {
            event.flags = .maskCommand
            event.setIntegerValueField(.eventSourceUserData, value: Self.eventTag)
            event.postToPid(pid)
        }
        return true
    }

    private func setRange(_ range: CFRange, in field: AXUIElement) -> Bool {
        var range = range
        guard let value = AXValueCreate(.cfRange, &range) else { return false }
        return AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, value) == .success
    }

    private static func focusedField(_ pid: pid_t) -> AXUIElement? {
        guard AXIsProcessTrusted() else { return nil }
        let application = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(application, 0.15)
        guard let value = attribute(application, kAXFocusedUIElementAttribute),
              CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        let field = unsafeDowncast(value, to: AXUIElement.self)
        AXUIElementSetMessagingTimeout(field, 0.15)
        return field
    }

    private static func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
        return value
    }
}
