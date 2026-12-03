import AppKit

final class SearchEditor: NSTextView {
    var onQuery: (String) -> Void = { _ in }
    var onCommand: (Selector, NSEvent.ModifierFlags) -> Bool = { _, _ in false }
    var wantsFocus = false
    var onShortcut: (NSEvent) -> Bool = { _ in false }
    private var inputDepth = 0
    private var published = ""

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if wantsFocus { window?.makeFirstResponder(self) }
    }

    override func didChangeText() {
        super.didChangeText()
        publish()
    }

    override func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        inputDepth += 1
        super.setMarkedText(string, selectedRange: selectedRange, replacementRange: replacementRange)
        inputDepth -= 1
    }

    override func insertText(_ string: Any, replacementRange: NSRange) {
        inputDepth += 1
        super.insertText(string, replacementRange: replacementRange)
        inputDepth -= 1
        publish()
    }

    override func unmarkText() {
        super.unmarkText()
        publish()
    }

    func discardComposition() {
        guard hasMarkedText() else { return }
        let committed = published
        inputDepth += 1
        inputContext?.discardMarkedText()
        super.unmarkText()
        display(committed)
        inputDepth -= 1
    }

    func display(_ query: String) {
        guard !hasMarkedText(), string != query else { return }
        published = query
        string = query
        setSelectedRange(NSRange(location: query.utf16.count, length: 0))
    }

    private func publish() {
        guard inputDepth == 0, !hasMarkedText(), published != string else { return }
        published = string
        onQuery(string)
    }

    override func doCommand(by selector: Selector) {
        if hasMarkedText() || !onCommand(selector, window?.currentEvent?.modifierFlags ?? []) {
            super.doCommand(by: selector)
        }
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if window?.firstResponder === self, !hasMarkedText(), onShortcut(event) { return true }
        return super.performKeyEquivalent(with: event)
    }
}
