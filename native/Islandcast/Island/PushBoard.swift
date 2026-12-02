import AppKit
import Observation

@MainActor
@Observable
final class PushBoard {
    struct Entry: Decodable, Identifiable {
        let id: String
        let title: String
        let detail: String?
        let source: String?
        let fraction: Double?
        let url: URL?
    }

    private struct Reply: Decodable {
        let error: String?
        let entries: [Entry]?
        let badge: String?
        let expiry_ms: UInt64?
    }

    private let core: NativeCore
    private var listener: PushListener?
    private var expiry: DispatchWorkItem?
    private(set) var entries: [Entry] = []
    private(set) var badge: String?
    var onBadge: (String?) -> Void = { _ in }

    init(core: NativeCore) {
        self.core = core
    }

    func start() {
        guard let bytes = homePath(".local/state/islandcast/island.sock"),
              let path = String(bytes: bytes, encoding: .utf8) else { return }
        do {
            listener = try PushListener(path: path) { [weak self] frame in
                DispatchQueue.main.sync {
                    guard let self else { return "island is shutting down" }
                    return self.update(["frame": frame])
                }
            }
        } catch {
            writeError("Islandcast push listener: \(error.localizedDescription)")
        }
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification,
                object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { _ = self?.update() }
        }
    }

    private var wakeObserver: NSObjectProtocol?

    func stop() {
        listener = nil
        expiry?.cancel()
        expiry = nil
        if let wakeObserver { NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver) }
        wakeObserver = nil
    }

    func dismiss(_ id: String) {
        _ = update(["dismiss": id])
    }

    private func update(_ payload: [String: Any] = [:]) -> String? {
        var request = payload
        request["kind"] = "push"
        request["now_ms"] = NativeCore.monotonicMilliseconds
        guard let reply: Reply = core.update(request) else { return "could not dispatch push" }
        if let error = reply.error { return error }
        entries = reply.entries ?? []
        if badge != reply.badge {
            badge = reply.badge
            onBadge(badge)
        }
        expiry?.cancel()
        expiry = nil
        if let deadline = reply.expiry_ms {
            let now = NativeCore.monotonicMilliseconds
            let wake = DispatchWorkItem { [weak self] in _ = self?.update() }
            expiry = wake
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(Int(clamping: deadline > now ? deadline - now : 0)),
                                          execute: wake)
        }
        return nil
    }
}
