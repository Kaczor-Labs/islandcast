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
    private let executable: URL?
    private let attempts: URL
    private(set) var commands: [Command] = []

    init(core: NativeCore, executable: URL? = Bundle.main.executableURL,
         attempts: URL = FileManager.default.temporaryDirectory) {
        self.core = core
        self.executable = executable
        self.attempts = attempts
    }

    func scan(directory: URL? = nil) throws {
        commands = []
        var fields: [String: Any] = [:]
        fields["directory"] = directory?.path
        let reply: Reply = try request("scan", fields)
        commands = reply.commands
    }

    func prepare(_ id: String, arguments: [String: String]) throws -> Plan {
        try request("prepare", ["id": id, "arguments": arguments])
    }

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
        return try request("present", ["title": plan.title, "mode": plan.mode, "exit": exit,
                                "stdout": Array(output.stdout), "stderr": Array(output.stderr),
                                "truncated": output.truncated])
    }

    private func request<T: Decodable>(_ event: String, _ fields: [String: Any]) throws -> T {
        var request = fields
        request["kind"] = "system"
        request["feature"] = "script_commands"
        request["event"] = event
        if let data = core.response(request) {
            if let reply = try? JSONDecoder().decode(T.self, from: data) { return reply }
            if let reply = try JSONSerialization.jsonObject(with: data) as? [String: Any],
               let error = reply["error"] as? String { throw ToolsWorker.Failure(detail: error) }
        }
        throw ToolsWorker.Failure(detail: "Script Commands are unavailable.")
    }
}
