import AppKit
import Carbon
import CIslandcast
import Observation

struct LauncherChord: Codable, Equatable {
    struct Modifiers: Codable, Equatable {
        let command: Bool
        let option: Bool
        let control: Bool
        let shift: Bool
        let function: Bool

        var encoded: UInt8 {
            [(command, IC_MOD_COMMAND), (option, IC_MOD_OPTION), (control, IC_MOD_CONTROL),
             (shift, IC_MOD_SHIFT), (function, IC_MOD_FUNCTION)].reduce(0) { bits, next in
                next.0 ? bits | UInt8(next.1) : bits
            }
        }

        var carbon: UInt32 {
            [(command, cmdKey), (option, optionKey), (control, controlKey), (shift, shiftKey),
             (function, 1 << 17)].reduce(0) { bits, next in next.0 ? bits | UInt32(next.1) : bits }
        }
    }

    let key_code: UInt16
    let modifiers: Modifiers

    init(event: NSEvent) {
        key_code = event.keyCode
        let flags = event.modifierFlags
        let function = flags.contains(.function) && (event.charactersIgnoringModifiers?.unicodeScalars.first?.value ?? 0) < 0xF700
        modifiers = Modifiers(command: flags.contains(.command), option: flags.contains(.option),
                              control: flags.contains(.control), shift: flags.contains(.shift), function: function)
    }
}

@MainActor
@Observable
final class LauncherHotKey {
    private struct Reply: Decodable {
        let chord: LauncherChord?
        let keycaps: [String]?
        let collision: Bool
    }

    private let core: NativeCore
    private let preferences: Preferences
    private let toggle: () -> Void
    private var handler: EventHandlerRef?
    private var registration: EventHotKeyRef?
    private(set) var recording = false
    private(set) var keycaps: [String] = []
    private(set) var error: String?
    var onChange: (LauncherChord?, Bool) -> Void = { _, _ in }

    init(core: NativeCore, preferences: Preferences, toggle: @escaping () -> Void) {
        self.core = core
        self.preferences = preferences
        self.toggle = toggle
    }

    func start() {
        var type = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let status = InstallEventHandler(GetApplicationEventTarget(), { _, event, context in
            var id = EventHotKeyID()
            guard let event, let context,
                  GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout<EventHotKeyID>.size, nil, &id) == noErr,
                  id.signature == 0x49_53_4C_44, id.id == 1 else { return OSStatus(eventNotHandledErr) }
            MainActor.assumeIsolated {
                let owner = Unmanaged<LauncherHotKey>.fromOpaque(context).takeUnretainedValue()
                if !owner.recording, owner.registration != nil { owner.toggle() }
            }
            return noErr
        }, 1, &type, Unmanaged.passUnretained(self).toOpaque(), &handler)
        guard status == noErr else {
            error = "Could not listen for the launcher shortcut."
            return
        }
        restore()
    }

    func stop() {
        unregister()
        if let handler { RemoveEventHandler(handler) }
        handler = nil
    }

    func begin() {
        unregister()
        error = nil
        recording = true
        onChange(nil, true)
    }

    func cancel() {
        guard recording else { return }
        recording = false
        restore()
    }

    enum Decision { case cancel, clear, bind(LauncherChord) }

    // What the recorder's chord rules make of a key press; nil for a key that cannot be a shortcut.
    func decide(_ event: NSEvent) -> Decision? {
        let chord = LauncherChord(event: event)
        var decision: UInt8 = 0
        guard let handle = core.handle,
              ic_chord_decide(handle, chord.key_code, chord.modifiers.encoded, &decision) == IC_OK else { return nil }
        switch Int32(decision) {
        case IC_CHORD_CANCEL: return .cancel
        case IC_CHORD_CLEAR: return .clear
        case IC_CHORD_BIND: return .bind(chord)
        default: return nil
        }
    }

    func capture(_ event: NSEvent) {
        switch decide(event) {
        case .cancel: cancel()
        case .clear: replace(with: nil)
        case .bind(let chord): replace(with: chord)
        case nil: break
        }
    }

    // Another recorder is listening: every shortcut steps aside until `resume`.
    func suspend() {
        unregister()
        onChange(nil, true)
    }

    func resume() {
        if !recording { restore() }
    }

    private func replace(with chord: LauncherChord?) {
        recording = false
        if let chord, configuration(proposed: chord)?.collision != false || !register(chord) {
            restore()
            error = "That shortcut is already in use."
            return
        }
        var record: Any = NSNull()
        if let chord, let data = try? JSONEncoder().encode(chord),
           let object = try? JSONSerialization.jsonObject(with: data) { record = object }
        preferences.save(["hotkey.togglePalette": ["chord": record]], notify: false)
        restore()
        if let warning = preferences.warning { error = warning }
    }

    private func configuration(proposed: LauncherChord? = nil) -> Reply? {
        var request: [String: Any] = ["kind": "shortcut", "settings": preferences.values]
        if let proposed, let data = try? JSONEncoder().encode(proposed) {
            request["proposed"] = try? JSONSerialization.jsonObject(with: data)
        }
        return core.update(request)
    }

    private func restore() {
        unregister()
        guard let current = configuration() else {
            onChange(nil, false)
            return
        }
        keycaps = current.keycaps ?? []
        if let chord = current.chord, !register(chord) {
            error = "Could not register the launcher shortcut."
        }
        onChange(registration == nil ? nil : current.chord, false)
    }

    private func register(_ chord: LauncherChord) -> Bool {
        guard handler != nil else { return false }
        let id = EventHotKeyID(signature: 0x49_53_4C_44, id: 1)
        return RegisterEventHotKey(UInt32(chord.key_code), chord.modifiers.carbon, id,
                                   GetApplicationEventTarget(), 0, &registration) == noErr
    }

    private func unregister() {
        if let registration { UnregisterEventHotKey(registration) }
        registration = nil
    }
}
