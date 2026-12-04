import CIslandcast
import Foundation

enum TextWorker {
    private final class Job: @unchecked Sendable {
        private let lock = NSLock()
        private var cancelled = false
        private var process: Process?
        private var escalation: DispatchSourceTimer?

        func start(_ process: Process) throws {
            try lock.withLock {
                if cancelled { throw CancellationError() }
                try process.run()
                self.process = process
            }
        }

        func cancel() {
            lock.withLock {
                guard !cancelled else { return }
                cancelled = true
                guard let process, process.isRunning else { return }
                process.terminate()
                let escalationTimer = DispatchSource.makeTimerSource()
                escalationTimer.schedule(deadline: .now() + .milliseconds(100))
                escalationTimer.setEventHandler { [weak self] in
                    guard let self else { return }
                    self.lock.withLock {
                        if let process = self.process, process.isRunning { kill(process.processIdentifier, SIGKILL) }
                    }
                }
                escalation = escalationTimer
                escalationTimer.activate()
            }
        }

        func finish() -> Bool {
            lock.withLock {
                process = nil
                escalation?.cancel()
                escalation = nil
                return cancelled
            }
        }
    }

    static func run(_ request: Data, limit: TimeInterval = 60, executable: URL? = Bundle.main.executableURL,
                    arguments: [String] = ["--text-worker"]) async -> Data? {
        let job = Job()
        return await withTaskCancellationHandler {
            await run(job, request: request, limit: limit, executable: executable, arguments: arguments)
        } onCancel: { job.cancel() }
    }

    private static func run(_ job: Job, request: Data, limit: TimeInterval, executable: URL?, arguments: [String]) async -> Data? {
        await Task.detached(priority: .userInitiated) {
            let process = Process()
            process.executableURL = executable
            process.arguments = arguments
            let input = Pipe()
            let output = Pipe()
            process.standardInput = input
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            // A worker that closes stdin early must fail the write without killing the host.
            guard fcntl(input.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1) == 0 else { return nil }
            do { try job.start(process) } catch { return nil }

            let timer = DispatchSource.makeTimerSource()
            timer.schedule(deadline: .now() + limit)
            timer.setEventHandler { job.cancel() }
            timer.activate()

            let reply: Data?
            do {
                try input.fileHandleForWriting.write(contentsOf: request)
                try input.fileHandleForWriting.close()
                let frame = try readFrame(from: output.fileHandleForReading)
                if frame.count > IC_MAX_FRAME_BYTES { job.cancel() }
                reply = frame
            } catch {
                job.cancel()
                reply = nil
            }
            process.waitUntilExit()
            timer.cancel()
            let cancelled = job.finish()
            return !cancelled && process.terminationStatus == 0 ? reply : nil
        }.value
    }

    private static func readFrame(from handle: FileHandle) throws -> Data {
        var frame = Data()
        let limit = Int(IC_MAX_FRAME_BYTES) + 1
        while frame.count < limit,
              let next = try handle.read(upToCount: min(16_384, limit - frame.count)),
              !next.isEmpty {
            frame.append(next)
        }
        return frame
    }

    static func main() -> Int32 {
        guard let data = try? readFrame(from: .standardInput),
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
