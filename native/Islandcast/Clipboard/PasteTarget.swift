import AppKit
import Carbon

struct PasteGuard {
    let target: pid_t
    let clipboard: Int

    func canDeliver(frontmost: pid_t?, changeCount: Int, terminated: Bool) -> Bool {
        !terminated && frontmost == target && changeCount == clipboard
    }
}

@MainActor
final class PasteTarget {
    static let eventTag: Int64 = 0x49534354

    let application: NSRunningApplication
    let field: AXUIElement?
    private weak var responder: NSResponder?
    private weak var window: NSWindow?

    init(_ application: NSRunningApplication, window: NSWindow? = nil) {
        self.application = application
        self.window = window
        responder = window?.firstResponder
        field = Self.focusedField(application.processIdentifier)
    }

    var pid: pid_t { application.processIdentifier }
    var isLocal: Bool { pid == ProcessInfo.processInfo.processIdentifier }
    var isCurrent: Bool {
        !application.isTerminated && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid
    }

    var selectedText: String? {
        guard let field, hasSameEditableField else { return nil }
        if let text = Self.attribute(field, kAXSelectedTextAttribute) as? String { return text }
        guard let snapshot = snapshot(),
              let range = Range(snapshot.range, in: snapshot.value) else { return nil }
        return String(snapshot.value[range])
    }

    var hasSameEditableField: Bool {
        guard isCurrent, !IsSecureEventInputEnabled(), let field,
              let focused = Self.focusedField(pid), CFEqual(field, focused) else { return false }
        let role = Self.attribute(field, kAXRoleAttribute) as? String
        let subrole = Self.attribute(field, kAXSubroleAttribute) as? String
        return Self.isEditable(role: role, subrole: subrole, secureInput: false)
    }

    static func isEditable(role: String?, subrole: String?, secureInput: Bool) -> Bool {
        !secureInput && subrole != kAXSecureTextFieldSubrole &&
            [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole].contains(role ?? "")
    }

    struct Snapshot: Equatable {
        let value: String
        let range: NSRange
    }

    func snapshot() -> Snapshot? {
        guard hasSameEditableField, let field,
              let value = Self.attribute(field, kAXValueAttribute) as? String,
              let selection = Self.attribute(field, kAXSelectedTextRangeAttribute),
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

    func postPaste() -> Bool {
        if isLocal {
            guard let window, window.isKeyWindow, let responder,
                  window.firstResponder === responder else { return false }
            return NSApp.sendAction(#selector(NSText.paste(_:)), to: responder, from: nil)
        }
        guard AXIsProcessTrusted(), !IsSecureEventInputEnabled(), isCurrent,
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
        guard AXIsProcessTrusted(),
              let field = attribute(AXUIElementCreateApplication(pid), kAXFocusedUIElementAttribute),
              CFGetTypeID(field) == AXUIElementGetTypeID() else { return nil }
        return unsafeDowncast(field, to: AXUIElement.self)
    }

    private static func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, key as CFString, &value) == .success else { return nil }
        return value
    }
}
