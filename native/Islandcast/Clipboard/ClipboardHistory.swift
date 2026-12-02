import AppKit

@MainActor
final class ClipboardHistory {
    private let board: NSPasteboard
    private let recognize: @MainActor (Data) async -> Data?
    private let request: @MainActor ([String: Any]) async -> [String: Any]
    private var clipboardGeneration = 0
    private var paused = false
    private var ocrWake: Task<Void, Never>?
    private var recognition: Task<Void, Never>?
    private var startingRecognition = false
    private var checkpoint: Task<Void, Never>?
    var onChange: () -> Void = {}
    var onError: (String) -> Void = { _ in }

    init(board: NSPasteboard = .general,
         recognize: @escaping @MainActor (Data) async -> Data? = { await TextWorker.run($0) },
         request: @escaping @MainActor ([String: Any]) async -> [String: Any]) {
        self.board = board
        self.recognize = recognize
        self.request = request
    }

    func baseline(_ version: Int) {
        Task { _ = await send("baseline", ["version_at_end": version]) }
    }

    @discardableResult
    func capture(_ version: Int) -> Task<Void, Never>? {
        guard !paused, let snapshot = HostPasteboard.snapshot(version: version, board: board) else { return nil }
        let generation = clipboardGeneration
        return Task {
            var packet = snapshot.packet
            let path: URL?
            if let name = snapshot.imageBoard {
                path = await Task.detached {
                    HostPasteboard.imageData(version: version, boardName: name).flatMap(HostPasteboard.stagePNG)
                }.value
                if let path, var items = packet["items"] as? [[[String: Any]]], items.count == 1 {
                    items[0].removeAll { $0["name"] as? String == NSPasteboard.PasteboardType.png.rawValue }
                    items[0].append(["name": NSPasteboard.PasteboardType.png.rawValue])
                    packet["items"] = items
                    packet["png"] = path.path
                }
            } else {
                path = nil
            }
            defer { if let path { try? FileManager.default.removeItem(at: path.deletingLastPathComponent()) } }
            guard !paused, clipboardGeneration == generation, board.changeCount == version else { return }
            let reply = await send("capture", ["board": packet])
            guard !paused, clipboardGeneration == generation else { return }
            if let write = reply["write"] as? [String: Any] { _ = HostPasteboard.write(write, ifVersion: version, board: board) }
            if let error = reply["error"] as? String { onError(error) }
            schedule(reply)
            onChange()
        }
    }

    func beginSecret() async {
        clipboardGeneration += 1
        paused = true
        stopRecognition()
        let reply = await send("secret_begin")
        if let error = reply["error"] as? String { onError(error) }
    }

    func finishSecret(_ secret: String?) async {
        clipboardGeneration += 1
        var input: [String: Any] = ["version_at_end": board.changeCount]
        input["secret"] = secret
        let reply = await send("secret_end", input)
        paused = false
        if let error = reply["error"] as? String { onError(error) }
        if reply["checkpoint"] as? Bool == false { healCheckpoint() }
        schedule(reply)
        onChange()
    }

    func send(_ event: String, _ values: [String: Any] = [:]) async -> [String: Any] {
        var input = values
        input["kind"] = "history"
        input["event"] = event
        input["now"] = Self.now
        return await request(input)
    }

    func schedule(_ reply: [String: Any]) {
        ocrWake?.cancel()
        ocrWake = nil
        guard !paused, recognition == nil, !startingRecognition, let due = reply["ocr_at"] as? Int64 else { return }
        ocrWake = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(max(0, due - Self.now)))
            guard !Task.isCancelled else { return }
            self?.ocrWake = nil
            await self?.startRecognition()
        }
    }

    func stopRecognition() {
        ocrWake?.cancel()
        ocrWake = nil
        recognition?.cancel()
        recognition = nil
    }

    @discardableResult
    func startRecognition() async -> Task<Void, Never>? {
        guard !paused, recognition == nil, !startingRecognition else { return nil }
        startingRecognition = true
        let generation = clipboardGeneration
        let elapsed = CGEventSource.secondsSinceLastEventType(.combinedSessionState,
                                                               eventType: CGEventType(rawValue: UInt32.max)!)
        let idle = elapsed.isFinite ? Int(max(0, min(elapsed, 86_400)) * 1_000) : 0
        let reply = await send("ocr_next", ["idle_ms": idle])
        startingRecognition = false
        guard !paused, clipboardGeneration == generation else { return nil }
        guard let ticket = reply["ticket"] as? UInt64, let path = reply["path"] as? String,
              let input = try? JSONSerialization.data(withJSONObject: [
                "kind": "recognize_text", "path": path, "pdf": reply["pdf"] as? Bool ?? false
              ]) else { schedule(reply); return nil }
        let recognize = self.recognize
        let job = Task { [weak self] in
            let data = await recognize(input)
            guard !Task.isCancelled, let self, !paused, clipboardGeneration == generation else { return }
            self.recognition = nil
            let result = data.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
            var input: [String: Any] = ["ticket": ticket, "failed": result == nil]
            input["text"] = result?["text"]
            let next = await self.send("ocr_finish", input)
            guard !paused, clipboardGeneration == generation else { return }
            self.schedule(next)
            self.onChange()
        }
        recognition = job
        return job
    }

    func healCheckpoint() {
        checkpoint?.cancel()
        checkpoint = Task { [weak self] in
            guard let self else { return }
            let initial = await send("checkpoint")
            guard initial["checkpoint"] as? Bool == false,
                  let count = initial["retry_limit"] as? Int, let interval = initial["retry_ms"] as? Int else { return }
            for _ in 0..<count {
                try? await Task.sleep(for: .milliseconds(interval))
                guard !Task.isCancelled else { return }
                let reply = await self.send("checkpoint")
                if reply["checkpoint"] as? Bool == true { return }
            }
        }
    }

    static var now: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
}
