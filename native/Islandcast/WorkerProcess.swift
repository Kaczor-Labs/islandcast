import CIslandcast
import CoreFoundation
import Darwin
import Dispatch
import Foundation

private let workerDescriptor: Int32 = 3

final class WorkerChild: @unchecked Sendable {
    let pid: pid_t
    let connection: FileHandle
    private let lock = NSLock()
    private let exited = DispatchGroup()
    private var exitStatus: Int32?
    private var stopDeadline: DispatchSourceTimer?
    private var exitSource: DispatchSourceProcess?

    private init(pid: pid_t, socket: Int32) {
        self.pid = pid
        connection = FileHandle(fileDescriptor: socket, closeOnDealloc: true)
        exited.enter()
        let source = DispatchSource.makeProcessSource(identifier: pid, eventMask: .exit, queue: .global(qos: .userInteractive))
        exitSource = source
        source.setEventHandler { [weak self] in self?.reap(graceful: false) }
        source.activate()
    }

    static func spawn(executable: String, arguments: [String]) throws -> WorkerChild {
        var sockets: [Int32] = [-1, -1]
        guard socketpair(AF_UNIX, SOCK_STREAM, 0, &sockets) == 0 else { throw posix(errno) }
        defer {
            for socket in sockets where socket >= 0 { close(socket) }
        }
        // Darwin cannot set close-on-exec in socketpair.
        for socket in sockets {
            guard fcntl(socket, F_SETFD, FD_CLOEXEC) == 0 else { throw posix(errno) }
        }
        // Keep both ends away from the child descriptor and standard streams.
        for index in sockets.indices where sockets[index] <= workerDescriptor {
            let socket = sockets[index]
            let moved = fcntl(socket, F_DUPFD_CLOEXEC, workerDescriptor + 1)
            guard moved >= 0 else { throw posix(errno) }
            close(socket)
            sockets[index] = moved
        }
        let (host, inherited) = (sockets[0], sockets[1])

        var actions: posix_spawn_file_actions_t?
        try check(posix_spawn_file_actions_init(&actions))
        defer { posix_spawn_file_actions_destroy(&actions) }
        for fd in 0...2 {
            try check(posix_spawn_file_actions_addopen(&actions, Int32(fd), "/dev/null", O_RDWR, 0))
        }
        try check(posix_spawn_file_actions_adddup2(&actions, inherited, workerDescriptor))

        var attributes: posix_spawnattr_t?
        try check(posix_spawnattr_init(&attributes))
        defer { posix_spawnattr_destroy(&attributes) }
        try check(posix_spawnattr_setpgroup(&attributes, 0))
        var signals = sigset_t()
        sigemptyset(&signals)
        try check(posix_spawnattr_setsigmask(&attributes, &signals))
        sigaddset(&signals, SIGINT)
        sigaddset(&signals, SIGTERM)
        try check(posix_spawnattr_setsigdefault(&attributes, &signals))
        let flags = POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETPGROUP |
            POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF
        try check(posix_spawnattr_setflags(&attributes, Int16(flags)))

        var argv = ([executable] + arguments).map { strdup($0) }
        var env = ProcessInfo.processInfo.environment.map { strdup("\($0.key)=\($0.value)") }
        defer {
            argv.forEach { free($0) }
            env.forEach { free($0) }
        }
        guard argv.allSatisfy({ $0 != nil }), env.allSatisfy({ $0 != nil }) else {
            throw posix(ENOMEM)
        }
        argv.append(nil)
        env.append(nil)
        var pid: pid_t = 0
        try argv.withUnsafeMutableBufferPointer { args in
            try env.withUnsafeMutableBufferPointer { environment in
                try check(posix_spawn(&pid, executable, &actions, &attributes,
                                     args.baseAddress!, environment.baseAddress!))
            }
        }
        sockets[0] = -1
        return WorkerChild(pid: pid, socket: host)
    }

    func waitForExit(until deadline: DispatchTime) -> Int32? {
        guard exited.wait(timeout: deadline) == .success else { return nil }
        return lock.withLock { exitStatus }
    }

    func terminate(after delay: DispatchTimeInterval) {
        lock.withLock {
            guard exitStatus == nil, stopDeadline == nil else { return }
            let timer = DispatchSource.makeTimerSource(queue: .global())
            timer.schedule(deadline: .now() + delay)
            timer.setEventHandler { [weak self] in self?.reap(graceful: false) }
            stopDeadline = timer
            timer.activate()
        }
    }

    @discardableResult
    func reap(graceful: Bool = true) -> Int32 {
        if graceful, let status = waitForExit(until: .now() + .seconds(1)) { return status }
        return lock.withLock {
            if let exitStatus { return exitStatus }
            // Keep the worker PID reserved until the group signal has been sent.
            _ = kill(-pid, SIGKILL)
            var status: Int32 = -1
            var result: pid_t
            repeat { result = waitpid(pid, &status, 0) } while result < 0 && errno == EINTR
            if result != pid { status = -1 }
            exitStatus = status
            stopDeadline?.cancel()
            stopDeadline = nil
            exitSource?.cancel()
            exitSource = nil
            exited.leave()
            return status
        }
    }

    deinit { reap(graceful: false) }

    private static func check(_ code: Int32) throws {
        if code != 0 { throw posix(code) }
    }

    private static func posix(_ code: Int32) -> POSIXError {
        POSIXError(POSIXErrorCode(rawValue: code) ?? .EIO)
    }
}

final class WorkerJob: @unchecked Sendable {
    struct Reply {
        let message: UInt8
        let sequence: UInt64
        let data: Data
    }

    private struct Failure: Error {
        let status: Int32
    }

    private let child: WorkerChild
    private let kind: UInt8
    private let worker: OpaquePointer
    private let cancellationGrace: DispatchTimeInterval
    private let closesOnCancel: Bool
    private let lock = NSLock()
    private var cancelled = false
    private var finished = false

    // Spawn and the Start write can block. Initialize on the background job executor.
    init(id: UInt64, kind: UInt8, input: Data, executable: URL? = Bundle.main.executableURL) throws {
        guard input.count < IC_MAX_FRAME_BYTES else { throw Failure(status: IC_FRAME_TOO_LARGE) }
        guard let executable else { throw Failure(status: IC_INTERNAL) }
        let child = try WorkerChild.spawn(executable: executable.path, arguments: ["--worker"])
        let operation = Self.operation(for: kind, input: input)
        let closesOnCancel = operation == "script_command" || operation == "ai_usage"
        var handle: OpaquePointer?
        let status = input.withUnsafeBytes {
            ic_worker_open(child.connection.fileDescriptor, id, kind,
                           $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count), &handle)
        }
        guard status == IC_OK, let handle else {
            if closesOnCancel {
                _ = shutdown(child.connection.fileDescriptor, SHUT_WR)
                child.reap()
            }
            throw Failure(status: status)
        }
        if !closesOnCancel { try? child.connection.close() }
        self.child = child
        self.closesOnCancel = closesOnCancel
        self.kind = kind
        worker = handle
        // HatchZip may save a checkpoint on SIGINT, then restore or salvage files.
        cancellationGrace = .seconds(operation == "extract" ? Int(IC_WORKER_ARCHIVE_CANCEL_SECONDS) : 1)
    }

    private static func operation(for kind: UInt8, input: Data) -> String? {
        let marker = Data("ICJ1\n".utf8)
        guard kind == IC_WORKER_TOOLS, input.starts(with: marker),
              let request = (try? JSONSerialization.jsonObject(with: input.dropFirst(marker.count))) as? [String: Any]
        else { return nil }
        return request["op"] as? String
    }

    // One background reader drains replies. Answer and cancel may run concurrently.
    func next() throws -> Reply? {
        var message: UInt8 = 0
        var sequence: UInt64 = 0
        var buffer = ic_buf()
        let status = ic_worker_read(worker, &message, &sequence, &buffer)
        defer { _ = ic_buf_free(buffer) }
        if status == IC_WORKER_CLOSED { return nil }
        guard status == IC_OK else {
            if closesOnCancel { _ = shutdown(child.connection.fileDescriptor, SHUT_WR) }
            child.reap(graceful: closesOnCancel)
            if lock.withLock({ cancelled }) { throw CancellationError() }
            throw Failure(status: status)
        }
        if message == IC_WORKER_DONE || message == IC_WORKER_ERROR {
            let exitStatus = child.reap()
            let wasCancelled = lock.withLock {
                finished = true
                return cancelled
            }
            try Self.checkTerminalReply(kind: kind, message: message, wasCancelled: wasCancelled)
            if message == IC_WORKER_DONE, exitStatus != 0 { throw Failure(status: IC_INTERNAL) }
        }
        let data = buffer.data.map { Data(bytes: $0, count: Int(buffer.len)) } ?? Data()
        return Reply(message: message, sequence: sequence, data: data)
    }

    static func checkTerminalReply(kind: UInt8, message: UInt8, wasCancelled: Bool) throws {
        if wasCancelled && message == IC_WORKER_DONE && kind != IC_WORKER_MEDIA {
            throw CancellationError()
        }
    }

    func answer(question: UInt64, data: Data) throws {
        guard data.count <= IC_MAX_FRAME_BYTES - 8 else { throw Failure(status: IC_FRAME_TOO_LARGE) }
        let status = data.withUnsafeBytes {
            ic_worker_send(worker, UInt8(IC_WORKER_ANSWER), question,
                           $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count))
        }
        if status != IC_OK { throw Failure(status: status) }
    }

    func cancel() {
        let first = lock.withLock {
            guard !finished, !cancelled else { return false }
            cancelled = true
            return true
        }
        guard first else { return }
        if closesOnCancel {
            // The worker needs EOF to stop the script or CLI in its separate process group.
            _ = shutdown(child.connection.fileDescriptor, SHUT_WR)
            child.terminate(after: cancellationGrace)
            return
        }
        child.terminate(after: cancellationGrace)
        DispatchQueue.global().async { [self] in
            _ = ic_worker_send(worker, UInt8(IC_WORKER_CANCEL), 0, nil, 0)
        }
    }

    func waitForExit(until deadline: DispatchTime) -> Int32? {
        child.waitForExit(until: deadline)
    }

    func terminate() {
        child.reap(graceful: false)
    }

    static func publishStaged(_ reply: Reply, in stage: URL, to destination: URL) throws {
        guard reply.message == IC_WORKER_DONE, stage.isFileURL, destination.isFileURL,
              let object = try JSONSerialization.jsonObject(with: reply.data) as? [String: Any],
              let name = object["output"] as? String, !name.isEmpty, name != ".", name != "..",
              !name.contains("/"), !name.contains("\0") else {
            throw Failure(status: IC_INVALID_ARGUMENT)
        }
        let source = stage.appendingPathComponent(name)
        try withPath(source) { bytes, count in
            try withPath(destination) { target, targetCount in
                try checked(ic_worker_publish_file(bytes, count, target, targetCount))
            }
        }
    }

    static func crawlIndex(_ request: Data, build: WorkerIndexBuild) throws {
        guard request.count < IC_MAX_FRAME_BYTES else { throw Failure(status: IC_FRAME_TOO_LARGE) }
        let status = withExtendedLifetime(build) {
            request.withUnsafeBytes {
                ic_worker_index_crawl($0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count),
                                      { context in
                                          guard let context else { return 0 }
                                          let build = Unmanaged<WorkerIndexBuild>.fromOpaque(context).takeUnretainedValue()
                                          return build.isCancelled ? 1 : 0
                                      }, Unmanaged.passUnretained(build).toOpaque())
            }
        }
        if status == IC_WORKER_CANCELLED { throw CancellationError() }
        try checked(status)
    }

    static func commitIndex(_ request: Data, to destination: URL) throws {
        guard request.count < IC_MAX_FRAME_BYTES else { throw Failure(status: IC_FRAME_TOO_LARGE) }
        try withPath(destination) { path, count in
            try request.withUnsafeBytes {
                try checked(ic_worker_index_commit($0.bindMemory(to: UInt8.self).baseAddress,
                                                   UInt32($0.count), path, count))
            }
        }
    }

    private static func withPath<T>(_ url: URL, _ body: (UnsafePointer<UInt8>, UInt32) throws -> T) throws -> T {
        guard url.isFileURL else { throw Failure(status: IC_INVALID_ARGUMENT) }
        return try url.withUnsafeFileSystemRepresentation { path in
            guard let path else { throw Failure(status: IC_INVALID_ARGUMENT) }
            let count = strlen(path)
            guard count <= IC_MAX_FRAME_BYTES else { throw Failure(status: IC_FRAME_TOO_LARGE) }
            return try body(UnsafeRawPointer(path).assumingMemoryBound(to: UInt8.self), UInt32(count))
        }
    }

    private static func checked(_ status: Int32) throws {
        if status != IC_OK { throw Failure(status: status) }
    }

    static func publish(_ reply: Reply, to destination: URL) throws {
        guard reply.message == IC_WORKER_DONE, destination.isFileURL,
              reply.data.count <= IC_MAX_FRAME_BYTES else {
            throw Failure(status: IC_INVALID_ARGUMENT)
        }
        let status = try destination.withUnsafeFileSystemRepresentation { path in
            guard let path else { throw Failure(status: IC_INVALID_ARGUMENT) }
            let count = strlen(path)
            guard count <= IC_MAX_FRAME_BYTES else { throw Failure(status: IC_FRAME_TOO_LARGE) }
            return reply.data.withUnsafeBytes {
                ic_worker_publish(UnsafeRawPointer(path).assumingMemoryBound(to: UInt8.self),
                                  UInt32(count), $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count))
            }
        }
        if status != IC_OK { throw Failure(status: status) }
    }

    deinit { _ = ic_worker_close(worker) }
}

enum ToolsWorker {
    struct Failure: LocalizedError {
        let detail: String
        var errorDescription: String? { detail }
    }

    static func run(_ request: some Encodable, executable: URL?) async throws -> Data {
        try Task.checkCancellation()
        let input = Data("ICJ1\n".utf8) + (try JSONEncoder().encode(request))
        let task = Task.detached(priority: .userInitiated) {
            try Task.checkCancellation()
            let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_TOOLS), input: input, executable: executable)
            return try await withTaskCancellationHandler {
                while let reply = try job.next() {
                    switch reply.message {
                    case UInt8(IC_WORKER_DONE):
                        try Task.checkCancellation()
                        return reply.data
                    case UInt8(IC_WORKER_ERROR):
                        try Task.checkCancellation()
                        throw Failure(detail: String(decoding: reply.data, as: UTF8.self))
                    default: continue
                    }
                }
                throw Failure(detail: "The Tools worker exited before finishing.")
            } onCancel: { job.cancel() }
        }
        return try await withTaskCancellationHandler {
            let result = try await task.value
            try Task.checkCancellation()
            return result
        } onCancel: { task.cancel() }
    }
}

// A one-shot owner for a background build and the app-owned staging file.
final class WorkerIndexBuild: @unchecked Sendable {
    struct Policy: Encodable {
        let home: String
        let roots: [String]
        let ignores: [String]
        let includeHidden: Bool

        enum CodingKeys: String, CodingKey {
            case home, roots, ignores
            case includeHidden = "include_hidden"
        }
    }

    struct WorkerFailure: Error {
        let detail: String
    }

    private struct Input: Encodable {
        let op = "snapshot"
        let stage: String
        let policy: Policy
    }

    private let lock = NSLock()
    private let spawn: @Sendable (UInt64, Data) throws -> WorkerJob
    private let commitIndex: @Sendable (Data, URL) throws -> Void
    private var started = false
    private var cancelled = false
    private var job: WorkerJob?

    init(spawn: @escaping @Sendable (UInt64, Data) throws -> WorkerJob = { id, request in
        try WorkerJob(id: id, kind: UInt8(IC_WORKER_INDEX), input: request)
    }, commitIndex: @escaping @Sendable (Data, URL) throws -> Void = WorkerJob.commitIndex) {
        self.spawn = spawn
        self.commitIndex = commitIndex
    }

    func cancel() {
        let active = lock.withLock {
            cancelled = true
            return job
        }
        active?.cancel()
    }

    // Call on a background executor. The host checks the feature and grant before starting.
    func rebuild(id: UInt64, policy: Policy, destination: URL, authorized: () -> Bool) throws {
        guard authorized() else { throw POSIXError(.EACCES) }
        guard destination.isFileURL else { throw POSIXError(.EINVAL) }
        try lock.withLock {
            guard !started, !cancelled else { throw CancellationError() }
            started = true
        }
        let template = destination.deletingLastPathComponent().appendingPathComponent(".index-XXXXXX")
        var path = template.path.utf8CString
        let fd = path.withUnsafeMutableBufferPointer { mkstemp($0.baseAddress!) }
        guard fd >= 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        close(fd)
        let stage = String(decoding: path.dropLast().map { UInt8(bitPattern: $0) }, as: UTF8.self)
        defer { unlink(stage) }
        let request = Data("ICJ1\n".utf8) + (try JSONEncoder().encode(Input(stage: stage, policy: policy)))
        let active: WorkerJob
        do {
            active = try spawn(id, request)
        } catch {
            if isCancelled { throw CancellationError() }
            throw error
        }
        let published = lock.withLock {
            guard !cancelled else { return false }
            job = active
            return true
        }
        guard published else {
            active.terminate()
            throw CancellationError()
        }
        defer { lock.withLock { job = nil } }
        while let reply = try active.next() {
            if reply.message == IC_WORKER_DONE {
                try commit(request, to: destination, authorized: authorized)
                return
            }
            if reply.message == IC_WORKER_ERROR {
                try recover(reply, request: request, to: destination, authorized: authorized)
                return
            }
        }
        throw POSIXError(.EPROTO)
    }

    func recover(_ reply: WorkerJob.Reply, request: Data, to destination: URL,
                 authorized: () -> Bool) throws {
        if isCancelled { throw CancellationError() }
        guard reply.message == IC_WORKER_ERROR,
              reply.data == Data("permission_denied".utf8) else {
            throw WorkerFailure(detail: String(decoding: reply.data, as: UTF8.self))
        }
        guard authorized() else { throw POSIXError(.EACCES) }
        try WorkerJob.crawlIndex(request, build: self)
        try commit(request, to: destination, authorized: authorized)
    }

    var isCancelled: Bool {
        lock.withLock { cancelled }
    }

    private func commit(_ request: Data, to destination: URL, authorized: () -> Bool) throws {
        guard authorized() else { throw POSIXError(.EACCES) }
        try lock.withLock {
            guard !cancelled else { throw CancellationError() }
            try commitIndex(request, destination)
        }
    }
}

enum WorkerEntry {
    static func run() -> Int32 {
        var peer: pid_t = 0
        var size = socklen_t(MemoryLayout<pid_t>.size)
        guard CommandLine.argc == 2, getpgrp() == getpid(),
              getsockopt(workerDescriptor, SOL_LOCAL, LOCAL_PEERPID, &peer, &size) == 0,
              peer > 1, peer == getppid(),
              fcntl(workerDescriptor, F_SETFD, FD_CLOEXEC) == 0 else {
            FileHandle.standardError.write(Data("islandcast --worker: missing inherited socket\n".utf8))
            return 2
        }
        var context = CFRunLoopSourceContext()
        context.perform = { _ in }
        guard let source = CFRunLoopSourceCreate(nil, 0, &context) else { return 1 }
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .defaultMode)
        DispatchQueue.global(qos: .userInitiated).async {
            var signals = sigset_t()
            sigemptyset(&signals)
            sigaddset(&signals, SIGINT)
            sigaddset(&signals, SIGTERM)
            pthread_sigmask(SIG_UNBLOCK, &signals, nil)
            var toolGroup: UInt8 = 0
            let status = ic_worker_run_media(workerDescriptor, &toolGroup, MediaWorker.codec)
            close(workerDescriptor)
            // A disconnected host cannot clean up the remaining tool group.
            if status != IC_OK && toolGroup == 1 { _ = kill(0, SIGKILL) }
            DispatchQueue.main.async { exit(status == IC_OK ? 0 : 1) }
        }
        CFRunLoopRun()
        return 1
    }
}
