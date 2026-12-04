// Ported from the reference app, Screenshots/ScreenshotsAddon.swift, ScreenRecording/ScreenRecordingAddon.swift and
// ColorPicker/ColorPickerAddon.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. Via Islandcast's former crates/app/src/capture.rs.

import Carbon

// One Carbon hot key per capture command that has a shortcut. macOS calls the handler on a key press;
// nothing runs between presses.
@MainActor
final class CaptureShortcuts {
    struct Binding: Equatable {
        let id: UInt32
        let keyCode: UInt32
        let modifiers: UInt32
        let command: String
    }

    private static let signature: OSType = 0x49_53_4C_43
    private let run: (String) -> Void
    private var handler: EventHandlerRef?
    private var registrations: [EventHotKeyRef] = []
    private var bindings: [Binding] = []
    private var suspended = false

    init(run: @escaping (String) -> Void) {
        self.run = run
    }

    // A hidden command and a command behind a disabled switch keep their shortcut; the host checks the
    // switch when the shortcut runs.
    static func bindings(_ commands: [CaptureState.Command]) -> [Binding] {
        commands.enumerated().compactMap { index, command in
            guard let keyCode = command.keyCode, let modifiers = command.modifiers else { return nil }
            return Binding(id: UInt32(index + 1), keyCode: keyCode, modifiers: modifiers, command: command.id)
        }
    }

    func start() {
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetApplicationEventTarget(), { _, event, context in
            var id = EventHotKeyID()
            guard let event, let context,
                  GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout<EventHotKeyID>.size, nil, &id) == noErr,
                  id.signature == CaptureShortcuts.signature else { return OSStatus(eventNotHandledErr) }
            MainActor.assumeIsolated {
                Unmanaged<CaptureShortcuts>.fromOpaque(context).takeUnretainedValue().pressed(id.id)
            }
            return noErr
        }, 1, &type, Unmanaged.passUnretained(self).toOpaque(), &handler)
    }

    func stop() {
        unregister()
        if let handler { RemoveEventHandler(handler) }
        handler = nil
    }

    func pressed(_ id: UInt32) {
        guard !suspended, let binding = bindings.first(where: { $0.id == id }) else { return }
        run(binding.command)
    }

    // Returns the commands whose shortcut macOS refused.
    @discardableResult
    func register(_ commands: [CaptureState.Command]) -> Set<String> {
        bindings = Self.bindings(commands)
        return activate()
    }

    // The shortcut recorder needs every key, so the hot keys step aside while it listens.
    func suspend(_ suspended: Bool) {
        self.suspended = suspended
        if suspended { unregister() } else { activate() }
    }

    @discardableResult
    private func activate() -> Set<String> {
        unregister()
        guard handler != nil, !suspended else { return [] }
        var refused: Set<String> = []
        for binding in bindings {
            var registration: EventHotKeyRef?
            let id = EventHotKeyID(signature: Self.signature, id: binding.id)
            if RegisterEventHotKey(binding.keyCode, binding.modifiers, id, GetApplicationEventTarget(), 0,
                                   &registration) == noErr, let registration {
                registrations.append(registration)
            } else {
                refused.insert(binding.command)
            }
        }
        return refused
    }

    private func unregister() {
        for registration in registrations { UnregisterEventHotKey(registration) }
        registrations.removeAll()
    }
}
