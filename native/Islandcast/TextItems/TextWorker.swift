import CIslandcast
import Foundation

enum TextWorker {
    private final class Job: @unchecked Sendable {
        private let lock = NSLock()
        private var cancelled = false
        private var process: Process?

        func start(_ process: Process) throws {
            try lock.withLock {
                if cancelled { throw CancellationError() }
                try process.run()
                self.process = process
            }
        }

        func cancel() {
            let process = lock.withLock {
                cancelled = true
                return self.process
            }
            if let process, process.isRunning { process.terminate() }
        }
    }

    static func run(_ request: Data, limit: TimeInterval = 60) async -> Data? {
        let job = Job()
        return await withTaskCancellationHandler {
            await run(job, request: request, limit: limit)
        } onCancel: { job.cancel() }
    }

    private static func run(_ job: Job, request: Data, limit: TimeInterval) async -> Data? {
        await Task.detached(priority: .userInitiated) {
            let process = Process()
            process.executableURL = Bundle.main.executableURL
            process.arguments = ["--text-worker"]
            let input = Pipe()
            let output = Pipe()
            process.standardInput = input
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            do {
                try job.start(process)
                let timer = DispatchSource.makeTimerSource()
                timer.schedule(deadline: .now() + limit)
                timer.setEventHandler { job.cancel() }
                timer.resume()
                defer { timer.cancel() }
                try input.fileHandleForWriting.write(contentsOf: request)
                try input.fileHandleForWriting.close()
                let reply = output.fileHandleForReading.readDataToEndOfFile()
                process.waitUntilExit()
                return process.terminationStatus == 0 ? reply : nil
            } catch {
                job.cancel()
                return nil
            }
        }.value
    }

    private static func readRequest() throws -> Data {
        var request = Data()
        let limit = Int(IC_MAX_FRAME_BYTES) + 1
        while request.count < limit,
              let next = try FileHandle.standardInput.read(upToCount: limit - request.count),
              !next.isEmpty {
            request.append(next)
        }
        return request
    }

    static func main() -> Int32 {
        guard let data = try? readRequest(),
              data.count <= IC_MAX_FRAME_BYTES,
              let request = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return 2 }
        let reply: Data?
        if request["kind"] as? String == "recognize_text" {
            reply = OCRWorker.run(request)
        } else if request["kind"] as? String == "backup",
                  let event = request["event"] as? String, ["export", "validate"].contains(event),
                  let handle = NativeCore.openHandle() {
            defer { _ = ic_core_close(handle) }
            reply = NativeCore.response(handle, request: data)
        } else {
            return 2
        }
        guard let reply else { return 1 }
        do { try FileHandle.standardOutput.write(contentsOf: reply) }
        catch { return 1 }
        return 0
    }
}
