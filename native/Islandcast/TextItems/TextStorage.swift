import CIslandcast
import Foundation

actor TextStorage {
    private let root: [UInt8]?
    private var handle: OpaquePointer?

    init(root: [UInt8]? = nil) {
        self.root = root
    }

    func request(_ data: Data) -> Data? {
        if handle == nil { handle = NativeCore.openHandle(root) }
        return handle.flatMap { NativeCore.response($0, request: data) }
    }

    func stop() {
        if let handle { _ = ic_core_close(handle) }
        handle = nil
    }
}
