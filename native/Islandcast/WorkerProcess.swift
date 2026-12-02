import CIslandcast
import Darwin
import Dispatch
import Foundation

private let workerDescriptor: Int32 = 3

final class WorkerChild: @unchecked Sendable {
    let pid: pid_t
    let connection: FileHandle
    private let lock = NSLock()
    private let exited = DispatchGroup()
    private var reaped = false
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
        // Keep both ends away from the child descriptor and standard streams.
        let host = fcntl(sockets[0], F_DUPFD_CLOEXEC, workerDescriptor + 1)
        guard host >= 0 else { throw posix(errno) }
        var keepHost = false
        defer { if !keepHost { close(host) } }
        let inherited = fcntl(sockets[1], F_DUPFD_CLOEXEC, workerDescriptor + 1)
        guard inherited >= 0 else { throw posix(errno) }
        defer { close(inherited) }
        for index in sockets.indices {
            close(sockets[index])
            sockets[index] = -1
        }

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
        let flags = POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETPGROUP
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
        keepHost = true
        return WorkerChild(pid: pid, socket: host)
    }

    func reap(graceful: Bool = true) {
        if graceful, exited.wait(timeout: .now() + .seconds(1)) == .success { return }
        lock.withLock {
            guard !reaped else { return }
            // Keep the worker PID reserved until the group signal has been sent.
            _ = kill(-pid, SIGKILL)
            var status: Int32 = 0
            while waitpid(pid, &status, 0) < 0 && errno == EINTR {}
            reaped = true
            exitSource?.cancel()
            exitSource = nil
            exited.leave()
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
    private let lock = NSLock()
    private var cancelled = false
    private var finished = false

    // Spawn and the Start write can block. Initialize on the background job executor.
    init(id: UInt64, kind: UInt8, input: Data, executable: URL? = Bundle.main.executableURL) throws {
        guard input.count < IC_MAX_FRAME_BYTES else { throw Failure(status: IC_FRAME_TOO_LARGE) }
        guard let executable else { throw Failure(status: IC_INTERNAL) }
        let child = try WorkerChild.spawn(executable: executable.path, arguments: ["--worker"])
        var handle: OpaquePointer?
        let status = input.withUnsafeBytes {
            ic_worker_open(child.connection.fileDescriptor, id, kind,
                           $0.bindMemory(to: UInt8.self).baseAddress, UInt32($0.count), &handle)
        }
        guard status == IC_OK, let handle else { throw Failure(status: status) }
        try? child.connection.close()
        self.child = child
        self.kind = kind
        worker = handle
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
            child.reap(graceful: false)
            if lock.withLock({ cancelled }) { throw CancellationError() }
            throw Failure(status: status)
        }
        if message == IC_WORKER_DONE || message == IC_WORKER_ERROR {
            let wasCancelled = lock.withLock {
                finished = true
                return cancelled
            }
            child.reap()
            try Self.checkTerminalReply(kind: kind, message: message, wasCancelled: wasCancelled)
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
        DispatchQueue.global().asyncAfter(deadline: .now() + .seconds(1)) { [weak child] in
            child?.reap(graceful: false)
        }
        DispatchQueue.global().async { [self] in
            _ = ic_worker_send(worker, UInt8(IC_WORKER_CANCEL), 0, nil, 0)
        }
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
        var toolGroup: UInt8 = 0
        let status = ic_worker_run_media(workerDescriptor, &toolGroup, MediaWorker.codec)
        close(workerDescriptor)
        // The direct tool has been reaped. This also covers descendants after host loss.
        if toolGroup == 1 { _ = kill(0, SIGKILL) }
        return status == IC_OK ? 0 : 1
    }
}
