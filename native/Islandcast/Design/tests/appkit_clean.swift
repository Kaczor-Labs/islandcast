import AppKit

final class AppKitOnlyWidget {
    func buildLabel() -> NSTextField {
        let label = NSTextField(labelWithString: "Status")
        label.font = .systemFont(ofSize: 13)
        return label
    }

    // AppKit-only files waive SwiftUI Dynamic Type .font(.system(size: ...)) checks.
    func styleText(_ customText: FakeStyledText) -> FakeStyledText {
        customText.font(.system(size: 14))
    }
}
