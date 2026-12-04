import SwiftUI

// Monochrome styles for the stock controls, and the flat pieces every surface is built from. The system
// accent colour never reaches them, so no control turns blue.

struct Hairline: View {
    var vertical = false

    var body: some View {
        Rectangle().fill(InterfaceDesign.hairline)
            .frame(width: vertical ? InterfaceDesign.hairlineWidth : nil,
                   height: vertical ? nil : InterfaceDesign.hairlineWidth)
            .accessibilityHidden(true)
    }
}

struct SectionLabel: View {
    let title: String

    init(_ title: String) { self.title = title }

    var body: some View {
        Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            .accessibilityAddTraits(.isHeader)
    }
}

// A module card: a flat, subtle fill inside a one-pixel hairline.
struct ModuleCard<Content: View>: View {
    private let title: String?
    private let padded: Bool
    private let content: Content

    init(_ title: String? = nil, padded: Bool = true, @ViewBuilder content: () -> Content) {
        self.title = title
        self.padded = padded
        self.content = content()
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: InterfaceDesign.radius)
        VStack(alignment: .leading, spacing: padded ? InterfaceDesign.spacing : 0) {
            if let title { SectionLabel(title).padding(padded ? 0 : InterfaceDesign.spacing) }
            content
        }
        .padding(InterfaceDesign.spacing * (padded ? 2 : 1))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(InterfaceDesign.card, in: shape)
        .overlay { shape.strokeBorder(InterfaceDesign.hairline, lineWidth: InterfaceDesign.hairlineWidth) }
    }
}

struct Keycap: View {
    let title: String

    var body: some View {
        Text(title).font(.caption.monospaced()).foregroundStyle(.secondary)
            .padding(.horizontal, InterfaceDesign.spacing / 2).padding(.vertical, 2)
            .background(InterfaceDesign.keycap, in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius))
    }
}

struct StatusDot: View {
    let label: String
    var tone = StatusTone.neutral

    var body: some View {
        Circle().fill(tone == .neutral ? Color.secondary : tone.color)
            .frame(width: InterfaceDesign.dot, height: InterfaceDesign.dot)
            .accessibilityElement()
            .accessibilityLabel(label)
    }
}

// A message with the icon of its status; the icon alone carries the colour.
struct StatusNote: View {
    let text: String
    var tone = StatusTone.warning

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: InterfaceDesign.spacing) {
            Image(systemName: tone == .success ? "checkmark.circle" : "exclamationmark.triangle")
                .foregroundStyle(tone.color)
                .accessibilityHidden(true)
            Text(text).foregroundStyle(.secondary)
        }
        .font(.callout)
    }
}

struct MeterBar: View {
    let fraction: Double
    var tone = StatusTone.neutral

    var body: some View {
        let filled = min(1, max(0, fraction))
        Capsule().fill(InterfaceDesign.keycap)
            .frame(height: InterfaceDesign.meterHeight)
            .overlay(alignment: .leading) {
                GeometryReader { bar in
                    Capsule().fill(tone == .neutral ? InterfaceDesign.accent : tone.color)
                        .frame(width: bar.size.width * filled)
                }
            }
            .accessibilityElement()
            .accessibilityValue("\(Int((filled * 100).rounded()))%")
    }
}

struct IslandButtonStyle: ButtonStyle {
    var prominent = false

    func makeBody(configuration: Configuration) -> some View {
        Face(prominent: prominent, configuration: configuration)
    }

    private struct Face: View {
        @Environment(\.isEnabled) private var enabled
        @Environment(\.controlSize) private var size
        @Environment(\.isFocused) private var focused
        let prominent: Bool
        let configuration: Configuration

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: InterfaceDesign.radius)
            // A disabled prominent button gives up its white fill: a grey slab reads as neither state.
            let filled = prominent && enabled
            let rest = filled ? InterfaceDesign.accent : InterfaceDesign.control
            let down = filled ? InterfaceDesign.accent.opacity(0.8) : InterfaceDesign.pressed
            let ink = !enabled ? Color.secondary : prominent ? InterfaceDesign.accentInk
                : configuration.role == .destructive ? StatusTone.danger.color : Color.primary
            // A large button stands beside a field and takes its height.
            let height = size == .large ? InterfaceDesign.fieldHeight : InterfaceDesign.controlHeight
            configuration.label
                .font(.callout.weight(.medium))
                .lineLimit(1)
                .foregroundStyle(ink)
                .padding(.horizontal, InterfaceDesign.spacing * (size == .large ? 2 : 1))
                .frame(minWidth: height, minHeight: height)
                .background(configuration.isPressed ? down : rest, in: shape)
                .overlay {
                    if !filled {
                        shape.strokeBorder(InterfaceDesign.hairline, lineWidth: InterfaceDesign.hairlineWidth)
                    }
                }
                .focusEdge(focused)
                .contentShape(shape)
        }
    }
}

extension ButtonStyle where Self == IslandButtonStyle {
    static var island: IslandButtonStyle { IslandButtonStyle() }
    static var islandProminent: IslandButtonStyle { IslandButtonStyle(prominent: true) }
}

// One button holds the label and the switch, so the row is a single control for the pointer, the
// keyboard and VoiceOver.
struct IslandSwitchStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            HStack(spacing: InterfaceDesign.spacing) {
                configuration.label
                Spacer(minLength: InterfaceDesign.spacing)
                Capsule().fill(configuration.isOn ? InterfaceDesign.accent : InterfaceDesign.pressed)
                    .frame(width: InterfaceDesign.switchSize.width, height: InterfaceDesign.switchSize.height)
                    .overlay(alignment: configuration.isOn ? .trailing : .leading) {
                        Circle().fill(configuration.isOn ? InterfaceDesign.accentInk : InterfaceDesign.knob)
                            .padding(2)
                    }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(configuration.isOn ? "On" : "Off")
    }
}

struct IslandCheckboxStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button {
            configuration.isOn.toggle()
        } label: {
            Image(systemName: configuration.isOn ? "checkmark.square.fill" : "square")
                .foregroundStyle(configuration.isOn ? InterfaceDesign.accent : Color.secondary)
                .frame(minWidth: InterfaceDesign.controlHeight, minHeight: InterfaceDesign.controlHeight)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(configuration.isOn ? "On" : "Off")
    }
}

extension ToggleStyle where Self == IslandSwitchStyle {
    static var island: IslandSwitchStyle { IslandSwitchStyle() }
}

extension ToggleStyle where Self == IslandCheckboxStyle {
    static var islandCheckbox: IslandCheckboxStyle { IslandCheckboxStyle() }
}

struct MenuOption<Value: Hashable>: Hashable {
    let value: Value
    let title: String

    init(_ value: Value, _ title: String) {
        self.value = value
        self.title = title
    }
}

// A titled row whose stock menu picks one option. The menu is a neutral bordered button.
struct OptionMenu<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [MenuOption<Value>]

    init(_ title: String, selection: Binding<Value>, options: [MenuOption<Value>]) {
        self.title = title
        _selection = selection
        self.options = options
    }

    var body: some View {
        HStack(spacing: InterfaceDesign.spacing) {
            Text(title)
            Spacer(minLength: InterfaceDesign.spacing)
            Menu {
                ForEach(options, id: \.value) { option in
                    Button {
                        selection = option.value
                    } label: {
                        if option.value == selection {
                            Label(option.title, systemImage: "checkmark")
                        } else {
                            Text(option.title)
                        }
                    }
                }
            } label: {
                Text(options.first { $0.value == selection }?.title ?? "Choose")
            }
            .menuStyle(.button)
            .buttonStyle(.bordered)
            .fixedSize()
            .accessibilityLabel(title)
            .accessibilityValue(options.first { $0.value == selection }?.title ?? "")
        }
    }
}

struct SegmentedTabs<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [MenuOption<Value>]

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: InterfaceDesign.radius)
        HStack(spacing: 0) {
            ForEach(options, id: \.value) { option in
                Button {
                    selection = option.value
                } label: {
                    Text(option.title).font(.callout.weight(.medium))
                        .foregroundStyle(option.value == selection ? Color.primary : Color.secondary)
                        .padding(.horizontal, InterfaceDesign.spacing * 2)
                        .frame(maxWidth: .infinity, minHeight: InterfaceDesign.controlHeight)
                        .background(option.value == selection ? InterfaceDesign.selection : Color.clear,
                                    in: RoundedRectangle(cornerRadius: RoleTokens.launcherKeycapRadius))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(option.value == selection ? .isSelected : [])
            }
        }
        .padding(2)
        .background(InterfaceDesign.card, in: shape)
        .overlay { shape.strokeBorder(InterfaceDesign.hairline, lineWidth: InterfaceDesign.hairlineWidth) }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
    }
}

extension Text {
    // A field's placeholder: secondary, so an empty field never reads as one that holds text.
    static func placeholder(_ title: String) -> Text { Text(title).foregroundStyle(Color.secondary) }
}

extension View {
    // The system draws a plain field's placeholder in the field's own ink, so an empty field takes the
    // secondary ink and a field that holds text the primary one.
    func fieldInk(empty: Bool) -> some View { foregroundStyle(empty ? Color.secondary : Color.primary) }
}

extension View {
    // What every root view sets: monochrome controls, the white accent, and the styles' own focus edge
    // in place of the system ring, which takes the system accent colour.
    func monochromeControls() -> some View {
        buttonStyle(.island).toggleStyle(.island).tint(InterfaceDesign.accent).focusEffectDisabled()
    }

    func focusEdge(_ focused: Bool, radius: CGFloat = InterfaceDesign.radius) -> some View {
        overlay {
            if focused {
                RoundedRectangle(cornerRadius: radius)
                    .strokeBorder(InterfaceDesign.focus, lineWidth: InterfaceDesign.hairlineWidth)
            }
        }
    }

    // The flat field every text input sits in; its hairline brightens while the field has the keyboard.
    func inputSurface(focused: Bool) -> some View {
        let shape = RoundedRectangle(cornerRadius: InterfaceDesign.radius)
        return padding(.horizontal, InterfaceDesign.spacing)
            .frame(minHeight: InterfaceDesign.fieldHeight)
            .background(InterfaceDesign.control, in: shape)
            .overlay {
                shape.strokeBorder(focused ? InterfaceDesign.focus : InterfaceDesign.hairline,
                                   lineWidth: InterfaceDesign.hairlineWidth)
            }
    }
}

struct InputField: View {
    let title: String
    @Binding var text: String
    @FocusState private var focused: Bool

    init(_ title: String, text: Binding<String>) {
        self.title = title
        _text = text
    }

    var body: some View {
        TextField(title, text: $text, prompt: .placeholder(title))
            .textFieldStyle(.plain)
            .fieldInk(empty: text.isEmpty)
            .focused($focused)
            .inputSurface(focused: focused)
    }
}
