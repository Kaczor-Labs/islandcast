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

    // Claims one hot key and returns how to release it, or nil when macOS refuses the chord.
    typealias Claim = (Binding) -> (() -> Void)?

    private static let signature: OSType = 0x49_53_4C_43
    private let run: (String) -> Void
    private var handler: EventHandlerRef?
    private var claim: Claim?
    private var releases: [() -> Void] = []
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
        start(claim: Self.carbon)
    }

    // Tests pass their own registrar, so no hot key reaches macOS.
    func start(claim: @escaping Claim) {
        self.claim = claim
        activate()
    }

    func stop() {
        unregister()
        claim = nil
        if let handler { RemoveEventHandler(handler) }
        handler = nil
    }

    // Every hot key steps aside while either recorder listens. The launcher shortcut reports both
    // recorders through its change, so that one change drives the capture hot keys; it returns first,
    // and a capture chord macOS then refuses is marked on the page.
    func follow(_ hotKey: LauncherHotKey, _ settings: CaptureSettings,
                changed: @escaping (LauncherChord?, Bool) -> Void) {
        hotKey.onChange = { [weak self, weak settings] chord, recording in
            changed(chord, recording)
            if let refused = self?.suspend(recording) { settings?.rejected = refused }
        }
        settings.onRecording = { [weak hotKey] listening in
            if listening { hotKey?.suspend() } else { hotKey?.resume() }
        }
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
    // On the way back it returns the commands whose shortcut macOS refused.
    @discardableResult
    func suspend(_ suspended: Bool) -> Set<String>? {
        self.suspended = suspended
        if suspended {
            unregister()
            return nil
        }
        return activate()
    }

    @discardableResult
    private func activate() -> Set<String> {
        unregister()
        guard let claim, !suspended else { return [] }
        var refused: Set<String> = []
        for binding in bindings {
            if let release = claim(binding) { releases.append(release) } else { refused.insert(binding.command) }
        }
        return refused
    }

    private func unregister() {
        for release in releases { release() }
        releases.removeAll()
    }

    private static func carbon(_ binding: Binding) -> (() -> Void)? {
        var registration: EventHotKeyRef?
        let id = EventHotKeyID(signature: signature, id: binding.id)
        guard RegisterEventHotKey(binding.keyCode, binding.modifiers, id, GetApplicationEventTarget(), 0,
                                  &registration) == noErr, let registration else { return nil }
        return { UnregisterEventHotKey(registration) }
    }
}
