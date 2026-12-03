import Foundation

@MainActor
final class ScriptCommands {
    struct Command: Decodable {
        let id: String
        let arguments: [TextHost.Field]
    }

    struct Plan: Decodable, Sendable {
        let program: String
        let directory: String
        let arguments: [String]
        let mode: String
        let title: String
    }

    struct Output: Sendable {
        let stdout: Data
        let stderr: Data
        let truncated: Bool
        let metadata: Data
    }

    struct Presentation: Decodable {
        struct Action: Decodable { let url: URL }
        let kind: String
        let title: String?
        let text: String?
        let detail: String?
        let subtitle: String?
        let badge: String?
        let tone: String?
        let progress: Double?
        let action: Action?

        static func failure(_ title: String, detail: String) -> Self {
            Self(kind: "card", title: title, text: nil, detail: detail, subtitle: nil,
                 badge: nil, tone: "danger", progress: nil, action: nil)
        }
    }

    private struct Reply: Decodable { let commands: [Command] }

    private struct Request: Encodable {
        let op = "script_command"
        let program: String
        let directory: String
        let arguments: [String]
        let stage: String
    }

    private let core: NativeCore
    private let storage: TextStorage
    private let executable: URL?
    private let attempts: URL
    private(set) var commands: [Command] = []

    init(core: NativeCore, executable: URL? = Bundle.main.executableURL,
         attempts: URL = FileManager.default.temporaryDirectory, root: [UInt8]? = nil) {
        self.core = core
        storage = TextStorage(root: root)
        self.executable = executable
        self.attempts = attempts
    }

    @discardableResult
    func scan(directory: URL? = nil) async throws -> [[String: Any]] {
        var fields: [String: Any] = [:]
        fields["directory"] = directory?.path
        commands = []
        let request = input("scan", fields)
        guard let input = NativeCore.encode(request) else { throw POSIXError(.EINVAL) }
        let data = await storage.request(input)
        try Task.checkCancellation()
        let reply: Reply = try decode(data)
        let raw = try data.flatMap { try JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        commands = reply.commands
        return raw?["commands"] as? [[String: Any]] ?? []
    }

    func prepare(_ id: String, arguments: [String: String]) async throws -> Plan {
        let request = input("prepare", ["id": id, "arguments": arguments])
        guard let input = NativeCore.encode(request) else { throw POSIXError(.EINVAL) }
        let data = await storage.request(input)
        try Task.checkCancellation()
        return try decode(data)
    }

    func stop() async { await storage.stop() }

    nonisolated func run(_ plan: Plan) async throws -> Output {
        try Task.checkCancellation()
        let stage = try CaptureFiles.temporaryDirectory(in: attempts, prefix: ".islandcast-script.")
        defer { try? FileManager.default.removeItem(at: stage) }
        let response = try await ToolsWorker.run(
            Request(program: plan.program, directory: plan.directory, arguments: plan.arguments, stage: stage.path),
            executable: executable)
        guard let metadata = try JSONSerialization.jsonObject(with: response) as? [String: Any],
              metadata["exit"] != nil, let truncated = metadata["truncated"] as? Bool else {
            throw POSIXError(.EPROTO)
        }
        let stdout = try Data(contentsOf: stage.appendingPathComponent("stdout"))
        let stderr = try Data(contentsOf: stage.appendingPathComponent("stderr"))
        return Output(stdout: stdout, stderr: stderr, truncated: truncated, metadata: response)
    }

    func present(_ plan: Plan, output: Output) throws -> Presentation {
        guard let metadata = try JSONSerialization.jsonObject(with: output.metadata) as? [String: Any],
              let exit = metadata["exit"] else { throw POSIXError(.EPROTO) }
        let request = input("present", ["title": plan.title, "mode": plan.mode, "exit": exit,
                                        "stdout": Array(output.stdout), "stderr": Array(output.stderr),
                                        "truncated": output.truncated])
        return try decode(core.response(request))
    }

    private func input(_ event: String, _ fields: [String: Any]) -> [String: Any] {
        var request = fields
        request["kind"] = "system"
        request["feature"] = "script_commands"
        request["event"] = event
        return request
    }

    private func decode<T: Decodable>(_ data: Data?) throws -> T {
        if let data {
            if let reply = try? JSONDecoder().decode(T.self, from: data) { return reply }
            if let reply = try JSONSerialization.jsonObject(with: data) as? [String: Any],
               let error = reply["error"] as? String { throw ToolsWorker.Failure(detail: error) }
        }
        throw ToolsWorker.Failure(detail: "Script Commands are unavailable.")
    }
}
