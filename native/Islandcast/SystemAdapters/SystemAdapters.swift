import Foundation

@MainActor
final class SystemAdapters: NSObject {
    private struct Reply: Decodable {
        let id: UInt64?
        let error: String?
    }

    private struct AudioSnapshot: Decodable {
        let audio_command: Reply?
    }

    private struct AudioCommand {
        let request: [String: Any]
        let finish: @MainActor @Sendable (String?) -> Void
    }

    private let response: @MainActor ([String: Any]) -> Data?
    private var audioQueue: [AudioCommand] = []
    private var pendingAudio: (id: UInt64, command: AudioCommand)?
    private var running = false
    var summonLauncher: () -> Void = {}
    var reportProblem: (String) -> Void = { _ in }

    convenience init(core: NativeCore) {
        self.init(response: core.response)
    }

    init(response: @escaping @MainActor ([String: Any]) -> Data?) {
        self.response = response
    }

    private func update<T: Decodable>(_ request: [String: Any]) -> T? {
        guard let data = response(request) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    func start() {
        guard !running else { return }
        let started: Bool? = update(request("lifecycle", "start"))
        guard started == true else { return }
        running = true
        let notifications = NotificationCenter.default
        notifications.addObserver(self, selector: #selector(audioChanged),
                                  name: Notification.Name("IslandcastDisplaySoundChanged"), object: nil)
        notifications.addObserver(self, selector: #selector(hyperSummoned),
                                  name: Notification.Name("IslandcastHyperKeySummon"), object: nil)
        notifications.addObserver(self, selector: #selector(problemReceived(_:)),
                                  name: Notification.Name("IslandcastHyperKeyProblem"), object: nil)
        notifications.addObserver(self, selector: #selector(problemReceived(_:)),
                                  name: Notification.Name("IslandcastDisplaySoundProblem"), object: nil)
    }

    func stop() {
        guard running else { return }
        running = false
        NotificationCenter.default.removeObserver(self)
        _ = response(request("lifecycle", "stop"))
        pendingAudio = nil
        audioQueue.removeAll()
    }

    func refreshPermissions() {
        guard running else { return }
        _ = response(request("lifecycle", "refresh_permissions"))
    }

    func launcherOpening() {
        guard running else { return }
        _ = response(request("window_management", "capture_focus"))
        _ = response(request("bluetooth", "refresh"))
    }

    func launcherShortcut(_ chord: LauncherChord?, recording: Bool) {
        guard running else { return }
        var encoded: Any = NSNull()
        if let chord, let data = try? JSONEncoder().encode(chord),
           let object = try? JSONSerialization.jsonObject(with: data) {
            encoded = object
        }
        _ = response(request("hyper_key", "launcher_shortcut", ["chord": encoded, "recording": recording]))
        _ = response(request("window_management", "pause_shortcuts", ["paused": recording]))
    }

    func runVolume(_ id: String, finish: @escaping @MainActor @Sendable (String?) -> Void) -> Bool {
        let action: [String: Any]
        switch id {
        case "toggle-mute":
            action = request("display_sound", "toggle_mute")
        case "volume-0", "volume-25", "volume-50", "volume-75", "volume-100":
            guard let percent = Double(id.dropFirst("volume-".count)) else { return false }
            action = request("display_sound", "set_volume", ["volume": percent / 100])
        case "volume-up", "volume-down":
            action = request("display_sound", "step_volume", ["up": id == "volume-up"])
        default:
            return false
        }
        guard running else {
            finish("Display and sound are unavailable.")
            return true
        }
        audioQueue.append(AudioCommand(request: action, finish: finish))
        dispatchAudio()
        return true
    }

    func runWindow(_ id: String) {
        _ = response(request("window_management", "run", ["id": id, "from_launcher": true]))
    }

    func runNoiseControl(_ id: String) -> String? {
        let mode: Int
        switch id {
        case "command:noise-control-off": mode = 1
        case "command:noise-control-anc": mode = 2
        case "command:noise-control-transparency": mode = 3
        case "command:noise-control-adaptive": mode = 4
        default: return "Unknown noise control mode."
        }
        guard let reply: Reply = update(request("bluetooth", "noise_control", ["mode": mode])) else {
            return "Bluetooth is unavailable."
        }
        return reply.error
    }

    private func dispatchAudio() {
        while pendingAudio == nil, !audioQueue.isEmpty {
            let command = audioQueue.removeFirst()
            let reply: Reply? = update(command.request)
            if let id = reply?.id {
                pendingAudio = (id, command)
            } else {
                command.finish(reply?.error ?? "Display and sound are unavailable.")
            }
        }
    }

    @objc private func audioChanged() {
        guard let pendingAudio else { return }
        let snapshot: AudioSnapshot? = update(request("display_sound", "snapshot"))
        guard let result = snapshot?.audio_command, result.id == pendingAudio.id else { return }
        self.pendingAudio = nil
        pendingAudio.command.finish(result.error)
        dispatchAudio()
    }

    @objc private func hyperSummoned() {
        if running { summonLauncher() }
    }

    @objc private func problemReceived(_ notification: Notification) {
        if running, let message = notification.object as? String { reportProblem(message) }
    }

    private func request(_ feature: String, _ event: String, _ fields: [String: Any] = [:]) -> [String: Any] {
        fields.merging(["kind": "system", "feature": feature, "event": event]) { _, name in name }
    }
}
