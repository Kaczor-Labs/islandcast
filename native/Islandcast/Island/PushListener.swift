import Darwin
import Dispatch
import Foundation

final class PushListener {
    private struct Identity: Equatable {
        let device: dev_t
        let inode: ino_t

        init?(_ path: String) {
            var info = stat()
            guard lstat(path, &info) == 0, info.st_mode & S_IFMT == S_IFSOCK else { return nil }
            device = info.st_dev
            inode = info.st_ino
        }
    }

    private let path: String
    private let identity: Identity
    private let source: any DispatchSourceRead

    init(path: String, inspectDescriptors: (@Sendable (Int32, Int32) -> Void)? = nil,
         receive: @escaping @Sendable (String) -> String?) throws {
        self.path = path
        let directory = URL(fileURLWithPath: path).deletingLastPathComponent().path
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        var info = stat()
        guard lstat(directory, &info) == 0, info.st_mode & S_IFMT == S_IFDIR,
              info.st_uid == geteuid(), chmod(directory, 0o700) == 0 else {
            throw POSIXError(.EACCES)
        }

        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = path.utf8CString
        let capacity = MemoryLayout.size(ofValue: address.sun_path)
        guard bytes.count <= capacity else { throw POSIXError(.ENAMETOOLONG) }
        withUnsafeMutableBytes(of: &address.sun_path) { target in
            bytes.withUnsafeBytes { target.copyBytes(from: $0) }
        }
        let length = MemoryLayout<sockaddr_un>.size - capacity + bytes.count
        address.sun_len = UInt8(length)
        let (descriptor, identity) = try withUnsafePointer(to: &address) { pointer in
            try pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { address in
                try Self.bindSocket(path, address, socklen_t(length))
            }
        }
        self.identity = identity
        let source = DispatchSource.makeReadSource(fileDescriptor: descriptor, queue: DispatchQueue(label: "islandcast.push"))
        source.setEventHandler {
            let client = accept(descriptor, nil, nil)
            guard client >= 0 else { return }
            defer { Darwin.close(client) }
            guard fcntl(client, F_SETFD, FD_CLOEXEC) == 0 else { return }
            inspectDescriptors?(descriptor, client)
            Self.serve(client, receive: receive)
        }
        source.setCancelHandler { Darwin.close(descriptor) }
        self.source = source
        source.resume()
    }

    deinit {
        source.cancel()
        if Identity(path) == identity { unlink(path) }
    }

    private static func bindSocket(_ path: String, _ address: UnsafePointer<sockaddr>,
                                   _ length: socklen_t) throws -> (Int32, Identity) {
        let oldSocket = Identity(path)
        if let oldSocket {
            let probe = socket(AF_UNIX, SOCK_STREAM, 0)
            guard probe >= 0 else { throw failure() }
            defer { Darwin.close(probe) }
            guard fcntl(probe, F_SETFD, FD_CLOEXEC) == 0,
                  fcntl(probe, F_SETFL, O_NONBLOCK) == 0 else { throw failure() }
            let connected = connect(probe, address, length)
            let reason = errno
            if connected == 0 || reason == EINPROGRESS || reason == EAGAIN { throw POSIXError(.EADDRINUSE) }
            if reason == ECONNREFUSED {
                guard Identity(path) == oldSocket else { throw POSIXError(.EADDRINUSE) }
                guard unlink(path) == 0 else { throw failure() }
            } else if reason != ENOENT {
                throw failure(reason)
            }
        }

        let descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else { throw failure() }
        var keepDescriptor = false
        defer { if !keepDescriptor { Darwin.close(descriptor) } }
        guard fcntl(descriptor, F_SETFD, FD_CLOEXEC) == 0,
              fcntl(descriptor, F_SETFL, O_NONBLOCK) == 0,
              Darwin.bind(descriptor, address, length) == 0 else { throw failure() }
        guard let identity = Identity(path) else { throw POSIXError(.EIO) }
        guard chmod(path, 0o600) == 0, Darwin.listen(descriptor, SOMAXCONN) == 0 else {
            let error = failure()
            if Identity(path) == identity { unlink(path) }
            throw error
        }
        keepDescriptor = true
        return (descriptor, identity)
    }

    private static var clientTimeout: Int32 { 2_000 }
    private static var frameLimit: Int { 16 * 1024 }

    private static func serve(_ client: Int32, receive: @Sendable (String) -> String?) {
        var noSignal: Int32 = 1
        guard setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size)) == 0,
              fcntl(client, F_SETFL, O_NONBLOCK) == 0 else { return }
        let deadline = DispatchTime.now().uptimeNanoseconds + UInt64(clientTimeout) * 1_000_000
        let diagnostic: String?
        do {
            diagnostic = receive(try read(client, until: deadline))
        } catch {
            diagnostic = String(describing: error)
        }
        let response = diagnostic.map { "error: \($0)\n" } ?? "ok\n"
        _ = response.utf8CString.withUnsafeBytes { bytes in
            send(client, bytes.baseAddress, bytes.count - 1, 0)
        }
    }

    private static func read(_ client: Int32, until deadline: UInt64) throws -> String {
        var frame = Data()
        var buffer = [UInt8](repeating: 0, count: 4_096)
        while true {
            let now = DispatchTime.now().uptimeNanoseconds
            guard now < deadline else { throw FrameFailure(reason: "timed out") }
            var event = pollfd(fd: client, events: Int16(POLLIN), revents: 0)
            let ready = poll(&event, 1, Int32((deadline - now + 999_999) / 1_000_000))
            if ready == 0 { throw FrameFailure(reason: "timed out") }
            if ready < 0 {
                if errno == EINTR { continue }
                throw failure()
            }
            let count = recv(client, &buffer, buffer.count, 0)
            if count < 0 {
                if errno == EINTR || errno == EAGAIN { continue }
                throw failure()
            }
            let bytes = buffer.prefix(count)
            let newline = bytes.firstIndex(of: 10)
            let length = newline.map { $0 + 1 } ?? count
            if newline != nil, length != count { throw FrameFailure(reason: "expected one frame") }
            guard frame.count + length <= frameLimit else { throw FrameFailure(reason: "frame too large") }
            frame.append(contentsOf: bytes.prefix(length))
            if count == 0 || newline != nil {
                guard let text = String(data: frame, encoding: .utf8) else { throw FrameFailure(reason: "invalid UTF-8") }
                return text
            }
        }
    }

    private struct FrameFailure: Error, CustomStringConvertible {
        let reason: String
        var description: String { reason }
    }

    private static func failure(_ code: Int32 = errno) -> POSIXError {
        POSIXError(POSIXErrorCode(rawValue: code) ?? .EIO)
    }
}
