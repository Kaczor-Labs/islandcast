import CIslandcast
import Darwin
import Foundation

func writeError(_ message: String) {
    FileHandle.standardError.write(Data((message + "\n").utf8))
}

func homePath(_ suffix: String) -> [UInt8]? {
    guard let home = getenv("HOME") else { return nil }
    var path = Array(UnsafeRawBufferPointer(start: home, count: strlen(home)))
    if let last = path.last, last != 47 { path.append(47) }
    path.append(contentsOf: suffix.utf8)
    return path
}

enum PushClient {
    static func run() -> Int32 {
        var arguments: [UInt8] = []
        for index in 2..<Int(CommandLine.argc) {
            let argument = CommandLine.unsafeArgv[index]!
            arguments.append(contentsOf: UnsafeRawBufferPointer(start: argument, count: strlen(argument) + 1))
        }

        var output = ic_buf()
        let status = arguments.withUnsafeBufferPointer {
            ic_push_frame($0.baseAddress, UInt32($0.count), &output)
        }
        defer { _ = ic_buf_free(output) }
        guard status == IC_OK, let bytes = output.data else {
            let diagnostic = output.data.map {
                String(decoding: UnsafeBufferPointer(start: $0, count: Int(output.len)), as: UTF8.self)
            } ?? "could not encode the push arguments (status \(status))"
            writeError("islandcast push: \(diagnostic)")
            return [IC_INVALID_UTF8, IC_INVALID_ENVELOPE, IC_FRAME_TOO_LARGE].contains(status) ? 2 : 1
        }
        guard let path = homePath(".local/state/islandcast/island.sock") else {
            writeError("islandcast push: HOME is not set")
            return 1
        }
        let frame = UnsafeRawBufferPointer(start: bytes, count: Int(output.len))

        do {
            try send(frame, to: path)
            return 0
        } catch {
            writeError("islandcast push: \(String(decoding: path, as: UTF8.self)): \(error)")
            return 1
        }
    }

    private struct Failure: Error, CustomStringConvertible {
        let description: String

        init(_ description: String = String(cString: strerror(errno))) {
            self.description = description
        }
    }

    private static func send(_ frame: UnsafeRawBufferPointer, to path: [UInt8]) throws {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let capacity = MemoryLayout.size(ofValue: address.sun_path)
        guard path.count < capacity else { throw Failure("socket path is too long") }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path) }
        let addressLength = MemoryLayout<sockaddr_un>.size - capacity + path.count + 1
        address.sun_len = UInt8(addressLength)

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw Failure() }
        defer { close(fd) }
        guard fcntl(fd, F_SETFD, FD_CLOEXEC) == 0 else { throw Failure() }
        var noSignal: Int32 = 1
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
        guard setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size)) == 0,
              setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size)) == 0,
              setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size)) == 0
        else { throw Failure() }

        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(fd, $0, socklen_t(addressLength))
            }
        }
        guard connected == 0 else { throw Failure() }

        var sent = 0
        while sent < frame.count {
            let written = write(fd, frame.baseAddress?.advanced(by: sent), frame.count - sent)
            if written < 0 && errno == EINTR { continue }
            guard written > 0 else { throw Failure() }
            sent += written
        }

        var reply = [UInt8](repeating: 0, count: 1024)
        var received = 0
        while received < reply.count {
            let count = reply.withUnsafeMutableBytes {
                read(fd, $0.baseAddress?.advanced(by: received), $0.count - received)
            }
            if count < 0 && errno == EINTR { continue }
            guard count >= 0 else { throw Failure() }
            if count == 0 { break }
            received += count
        }
        guard let response = String(bytes: reply.prefix(received), encoding: .utf8) else {
            throw Failure("socket response must be UTF-8")
        }
        let answer = response.reversed().drop(while: \.isWhitespace).reversed()
        guard answer.elementsEqual("ok") else {
            throw Failure(answer.starts(with: "error: ") ? String(answer.dropFirst(7)) : String(answer))
        }
    }
}
