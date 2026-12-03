import Foundation
import os

enum PageProcess {
    enum Failure: Error, Equatable {
        case denied, timedOut, cancelled, unavailable
    }

    private struct Job: Sendable {
        var process: Process?
        var failure: Failure?

        mutating func stop(_ reason: Failure) {
            guard failure == nil else { return }
            failure = reason
            if let process, process.isRunning { kill(process.processIdentifier, SIGKILL) }
        }
    }

    static func run(_ path: String, _ arguments: [String], timeout: TimeInterval, limit: Int) async -> Result<String, Failure> {
        let job = OSAllocatedUnfairLock(initialState: Job())
        return await withTaskCancellationHandler {
            await Task.detached(priority: .userInitiated) {
                execute(path, arguments, timeout: timeout, limit: limit, job: job)
            }.value
        } onCancel: {
            job.withLock { $0.stop(.cancelled) }
        }
    }

    private static func execute(_ path: String, _ arguments: [String], timeout: TimeInterval, limit: Int,
                                job: OSAllocatedUnfairLock<Job>) -> Result<String, Failure> {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        let launchError: Failure? = job.withLock {
            if let failure = $0.failure { return failure }
            do { try process.run() } catch { return .unavailable }
            $0.process = process
            return nil
        }
        if let launchError { return .failure(launchError) }
        try? pipe.fileHandleForWriting.close()

        let watchdog = DispatchSource.makeTimerSource()
        watchdog.setEventHandler {
            job.withLock {
                if $0.process?.isRunning == true { $0.stop(.timedOut) }
            }
        }
        watchdog.schedule(deadline: .now() + timeout)
        watchdog.activate()
        defer {
            watchdog.cancel()
            try? pipe.fileHandleForReading.close()
        }

        var data = Data()
        do {
            while let chunk = try pipe.fileHandleForReading.read(upToCount: min(16_384, limit + 1 - data.count)),
                  !chunk.isEmpty {
                data.append(chunk)
                if data.count > limit {
                    job.withLock { $0.stop(.unavailable) }
                    break
                }
            }
        } catch {
            job.withLock { $0.stop(.unavailable) }
        }
        process.waitUntilExit()
        let failure = job.withLock {
            $0.process = nil
            return $0.failure
        }
        if let failure { return .failure(failure) }
        guard let output = String(data: data, encoding: .utf8) else { return .failure(.unavailable) }
        guard process.terminationStatus == 0 else {
            return .failure(output.contains("(-1743)") ? .denied : .unavailable)
        }
        return .success(output)
    }
}
