import Foundation
import os

enum PageProcess {
    enum Failure: Error, Equatable {
        case denied, timedOut, unavailable
    }

    static func run(_ path: String, _ arguments: [String], timeout: TimeInterval, limit: Int) async -> Result<String, Failure> {
        await Task.detached(priority: .userInitiated) {
            let process = Process()
            process.executableURL = URL(fileURLWithPath: path)
            process.arguments = arguments
            process.standardInput = FileHandle.nullDevice
            let pipe = Pipe()
            process.standardOutput = pipe
            process.standardError = pipe
            do { try process.run() } catch { return .failure(.unavailable) }
            try? pipe.fileHandleForWriting.close()
            let timedOut = OSAllocatedUnfairLock(initialState: false)
            let watchdog = DispatchSource.makeTimerSource()
            watchdog.setEventHandler {
                timedOut.withLock { expired in
                    guard process.isRunning else { return }
                    expired = true
                    kill(process.processIdentifier, SIGKILL)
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
                        if process.isRunning { kill(process.processIdentifier, SIGKILL) }
                        process.waitUntilExit()
                        return .failure(.unavailable)
                    }
                }
            } catch {
                if process.isRunning { kill(process.processIdentifier, SIGKILL) }
                process.waitUntilExit()
                return .failure(.unavailable)
            }
            process.waitUntilExit()
            if timedOut.withLock({ $0 }) { return .failure(.timedOut) }
            guard let output = String(data: data, encoding: .utf8) else { return .failure(.unavailable) }
            guard process.terminationStatus == 0 else {
                return .failure(output.contains("(-1743)") ? .denied : .unavailable)
            }
            return .success(output)
        }.value
    }
}
