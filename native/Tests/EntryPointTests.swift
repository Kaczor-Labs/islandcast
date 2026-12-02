import AVFoundation
import CIslandcast
import Darwin
import Dispatch
import Foundation
import XCTest

final class EntryPointTests: XCTestCase {
    func testPushAndWorkerDispatchWithoutAnApplicationHost() throws {
        let home = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let socket = home.appendingPathComponent(".local/state/islandcast/island.sock")
        try FileManager.default.createDirectory(at: socket.deletingLastPathComponent(), withIntermediateDirectories: true)
        let listener = try listen(at: socket.path)
        defer { close(listener) }

        let push = try run(["push", "--kind", "clear-all"], home: home)
        var readable = pollfd(fd: listener, events: Int16(POLLIN), revents: 0)
        guard poll(&readable, 1, 5_000) == 1 else {
            if push.0.isRunning { push.0.terminate() }
            XCTFail("Push did not connect")
            return
        }
        let client = accept(listener, nil, nil)
        guard client >= 0 else {
            if push.0.isRunning { push.0.terminate() }
            XCTFail("Could not accept push")
            return
        }
        defer { close(client) }
        let connection = FileHandle(fileDescriptor: client)
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
        XCTAssertEqual(setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size)), 0)
        let expected = Data("{\"v\":1,\"event\":{\"kind\":\"clear_all\"}}\n".utf8)
        var request = Data(count: expected.count)
        let count = request.withUnsafeMutableBytes { bytes in
            recv(client, bytes.baseAddress, bytes.count, MSG_WAITALL)
        }
        XCTAssertEqual(count, expected.count)
        XCTAssertEqual(request, expected)
        try connection.write(contentsOf: Data("ok\n".utf8))
        XCTAssertEqual(shutdown(client, SHUT_WR), 0)
        XCTAssertEqual(finish(push).0, 0)

        let invalid = finish(try run(["push", "--kind", "missing"], home: home))
        XCTAssertEqual(invalid.0, 2)
        XCTAssertTrue(invalid.1.contains("unknown kind missing"))
        let worker = finish(try run(["--worker"], home: home))
        XCTAssertEqual(worker.0, 2)
        XCTAssertTrue(worker.1.hasPrefix("islandcast --worker:"))
    }

    func testWorkerDrainsExactlyOneSelfSpawnedJob() throws {
        let executable = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_WEB),
                                input: Data("https://example.org/?utm_source=test".utf8),
                                executable: executable)
        let hello = try XCTUnwrap(job.next())
        XCTAssertEqual(hello.message, UInt8(IC_WORKER_HELLO))
        XCTAssertEqual(hello.sequence, 1)
        let done = try XCTUnwrap(job.next())
        XCTAssertEqual(done.message, UInt8(IC_WORKER_DONE))
        XCTAssertEqual(done.sequence, 2)
        XCTAssertEqual(done.data, Data("https://example.org/".utf8))
        XCTAssertNil(try job.next())
    }

    func testMediaWorkerStagesRetinaPNGAndCancelsBeforePublishing() throws {
        let folder = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("still.rgba")
        let destination = folder.appendingPathComponent("Still.png")
        try Data(repeating: 255, count: 8 * 8 * 4).write(to: source)
        try Data("existing".utf8).write(to: destination)
        let executable = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        let payload = Data("media:1\n".utf8) + (try JSONSerialization.data(withJSONObject: [
            "op": "still", "source": source.path, "destination": destination.path,
            "width": 8, "height": 8, "scale": 2.0
        ]))

        for cancel in [true, false] {
            let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_MEDIA), input: payload, executable: executable)
            XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_HELLO))
            let question = try XCTUnwrap(job.next())
            XCTAssertEqual(question.message, UInt8(IC_WORKER_QUESTION), String(decoding: question.data, as: UTF8.self))
            guard question.message == IC_WORKER_QUESTION else { return }
            let published = folder.appendingPathComponent("Still (1).png")
            XCTAssertFalse(FileManager.default.fileExists(atPath: published.path))
            if cancel {
                job.cancel()
                XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_ERROR))
                XCTAssertFalse(FileManager.default.fileExists(atPath: published.path))
            } else {
                try job.answer(question: question.sequence, data: Data("publish".utf8))
                let result = try XCTUnwrap(job.next())
                XCTAssertEqual(result.message, UInt8(IC_WORKER_DONE))
                XCTAssertEqual(String(decoding: result.data, as: UTF8.self), published.path)
                let png = try Data(contentsOf: published)
                XCTAssertEqual(png.prefix(8), Data([137, 80, 78, 71, 13, 10, 26, 10]))
                let density = try XCTUnwrap(png.range(of: Data("pHYs".utf8)))
                XCTAssertEqual(Array(png[density.upperBound..<(density.upperBound + 4)]), [0, 0, 22, 37])
            }
            XCTAssertNil(try job.next())
            XCTAssertEqual(try Data(contentsOf: destination), Data("existing".utf8))
            XCTAssertFalse(try FileManager.default.contentsOfDirectory(atPath: folder.path).contains {
                $0.hasPrefix(".islandcast-pending-")
            })
        }
    }

    func testMediaWorkerRecoversAndConvertsPendingMovie() throws {
        let folder = try temporaryHome()
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("pending-2147483647-\(UUID().uuidString).mov")
        let destination = folder.appendingPathComponent("Recovered.mp4")
        try writeFakeMovie(to: source)
        let executable = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        let payload = Data("media:1\n".utf8) + (try JSONSerialization.data(withJSONObject: [
            "op": "movie", "source": source.path, "destination": destination.path, "recover": true
        ]))
        let job = try WorkerJob(id: 1, kind: UInt8(IC_WORKER_MEDIA), input: payload, executable: executable)
        XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_HELLO))
        let question = try XCTUnwrap(job.next())
        XCTAssertEqual(question.message, UInt8(IC_WORKER_QUESTION), String(decoding: question.data, as: UTF8.self))
        guard question.message == IC_WORKER_QUESTION else { return }
        XCTAssertTrue(FileManager.default.fileExists(atPath: source.path))
        try job.answer(question: question.sequence, data: Data("publish".utf8))
        XCTAssertEqual(try job.next()?.message, UInt8(IC_WORKER_DONE))
        XCTAssertNil(try job.next())
        XCTAssertFalse(FileManager.default.fileExists(atPath: source.path))
        let bytes = try Data(contentsOf: destination)
        XCTAssertEqual(String(decoding: bytes[4..<8], as: UTF8.self), "ftyp")
    }

    private func writeFakeMovie(to url: URL) throws {
        let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 32, AVVideoHeightKey: 32
        ])
        let frames = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA
        ])
        writer.add(input)
        guard writer.startWriting() else { throw try XCTUnwrap(writer.error) }
        writer.startSession(atSourceTime: .zero)
        let pool = try XCTUnwrap(frames.pixelBufferPool)
        var pixelBuffer: CVPixelBuffer?
        XCTAssertEqual(CVPixelBufferPoolCreatePixelBuffer(nil, pool, &pixelBuffer), kCVReturnSuccess)
        let frame = try XCTUnwrap(pixelBuffer)
        CVPixelBufferLockBaseAddress(frame, [])
        if let address = CVPixelBufferGetBaseAddress(frame) {
            memset(address, 255, CVPixelBufferGetDataSize(frame))
        }
        CVPixelBufferUnlockBaseAddress(frame, [])
        XCTAssertTrue(frames.append(frame, withPresentationTime: .zero))
        XCTAssertTrue(frames.append(frame, withPresentationTime: CMTime(value: 1, timescale: 2)))
        writer.endSession(atSourceTime: CMTime(value: 1, timescale: 1))
        input.markAsFinished()
        let finished = expectation(description: "fake movie finished")
        writer.finishWriting { finished.fulfill() }
        wait(for: [finished], timeout: 5)
        XCTAssertEqual(writer.status, .completed)
    }

    private func temporaryHome() throws -> URL {
        var path = Array("/tmp/islandcast-test.XXXXXX".utf8CString)
        let name = path.withUnsafeMutableBufferPointer {
            mkdtemp($0.baseAddress!).map { String(cString: $0) }
        }
        return URL(fileURLWithPath: try XCTUnwrap(name), isDirectory: true)
    }

    private func listen(at path: String) throws -> Int32 {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let name = path.utf8CString
        let capacity = MemoryLayout.size(ofValue: address.sun_path)
        guard name.count <= capacity else { throw POSIXError(.ENAMETOOLONG) }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: name.withUnsafeBytes { Array($0) }) }
        let length = MemoryLayout<sockaddr_un>.size - capacity + name.count
        address.sun_len = UInt8(length)

        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.EIO) }
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(fd, $0, socklen_t(length))
            }
        }
        guard bound == 0, Darwin.listen(fd, 1) == 0 else {
            close(fd)
            throw POSIXError(.EIO)
        }
        return fd
    }

    private func run(_ arguments: [String], home: URL) throws -> (Process, Pipe, DispatchSemaphore) {
        let process = Process()
        process.executableURL = Bundle(for: Self.self).bundleURL.deletingLastPathComponent()
            .appendingPathComponent("Islandcast.app/Contents/MacOS/islandcast")
        process.arguments = arguments
        process.environment = ["HOME": home.path]
        let errors = Pipe()
        process.standardError = errors
        let finished = DispatchSemaphore(value: 0)
        process.terminationHandler = { _ in finished.signal() }
        try process.run()
        return (process, errors, finished)
    }

    private func finish(_ child: (Process, Pipe, DispatchSemaphore)) -> (Int32, String) {
        if child.2.wait(timeout: .now() + .seconds(5)) == .timedOut {
            if child.0.isRunning { child.0.terminate() }
            XCTFail("The command did not exit")
        }
        child.0.waitUntilExit()
        let bytes = child.1.fileHandleForReading.readDataToEndOfFile()
        return (child.0.terminationStatus, String(decoding: bytes, as: UTF8.self))
    }
}
