// Ported from the reference app, Screenshots/UI/ScreenshotsSettingsView.swift and
// ColorPicker/UI/ColorPickerSettingsView.swift (fa0347111a49e004c6fe2ea2f0491eb41c5d1b1b).
// AGPL-3.0-or-later. Via Islandcast's former crates/ui/src/settings/capture.rs.

import AppKit
import CIslandcast
import Observation
import SwiftUI

struct CaptureState: Decodable, Sendable {
    struct Command: Decodable, Sendable, Identifiable {
        let id: String
        let title: String
        let symbol: String
        let enabled: Bool
        let alias: String?
        let shown: Bool
        let keyCode: UInt32?
        let modifiers: UInt32?
        let keycaps: [String]?
    }

    struct Color: Decodable, Sendable, Equatable {
        let hex: String
        let text: String
        let rgb: [UInt8]

        var swatch: SwiftUI.Color {
            let channel = { (index: Int) in rgb.indices.contains(index) ? Double(rgb[index]) / 255 : 0 }
            // disable-next-line design-role-token -- the swatch shows the color the user picked, which is data
            return SwiftUI.Color(red: channel(0), green: channel(1), blue: channel(2))
        }
    }

    let preferences: CapturePreferences
    let commands: [Command]
    let recent: [Color]
    let color: Color?

    // One operation on the capture store; the reply is the state after it.
    @MainActor
    static func load(from directory: URL, _ request: [String: Any] = ["op": "read"]) async throws -> CaptureState {
        guard JSONSerialization.isValidJSONObject(request) else { throw CaptureFailure.unavailable }
        let input = try JSONSerialization.data(withJSONObject: request)
        return try await Task.detached {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let path = Array(directory.path.utf8)
            var reply = ic_buf()
            let status = path.withUnsafeBufferPointer { path in
                input.withUnsafeBytes {
                    ic_capture_store(path.baseAddress, UInt32(clamping: path.count),
                                     $0.bindMemory(to: UInt8.self).baseAddress, UInt32(clamping: $0.count), &reply)
                }
            }
            defer { _ = ic_buf_free(reply) }
            guard status == IC_OK, let data = reply.data else { throw CaptureFailure.unavailable }
            return try JSONDecoder().decode(Self.self, from: Data(bytes: data, count: Int(reply.len)))
        }.value
    }
}

@MainActor
@Observable
final class CaptureSettings {
    private let directory: URL
    private var last: Task<CaptureState?, Never>?
    private(set) var state: CaptureState?
    private(set) var recording: String?
    private(set) var error: String?
    // Commands whose shortcut macOS refused.
    var rejected: Set<String> = []
    var onChange: (CaptureState) -> Void = { _ in }
    var onRecording: (Bool) -> Void = { _ in }
    var decide: (NSEvent) -> LauncherHotKey.Decision? = { _ in nil }
    var copy: (CaptureState.Color) -> Void = { _ in }

    init(directory: URL) {
        self.directory = directory
    }

    // Operations run one at a time, in the order they were made.
    @discardableResult
    func apply(_ request: [String: Any] = ["op": "read"]) -> Task<CaptureState?, Never> {
        let previous = last
        let task = Task { [directory] () -> CaptureState? in
            _ = await previous?.value
            guard let next = try? await CaptureState.load(from: directory, request) else {
                error = "Could not reach the capture settings."
                return nil
            }
            error = nil
            state = next
            onChange(next)
            return next
        }
        last = task
        return task
    }

    func set(_ key: String, _ value: Any) {
        apply(["op": "preferences", key: value])
    }

    func chooseFolder(_ key: String, current: String?) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.allowsMultipleSelection = false
        if let current { panel.directoryURL = URL(fileURLWithPath: current, isDirectory: true) }
        panel.begin { [weak self] response in
            guard response == .OK, let folder = panel.url else { return }
            self?.set(key, folder.path)
        }
    }

    func record(_ command: String?) {
        guard recording != command else { return }
        let listening = recording != nil
        recording = command
        if listening != (command != nil) { onRecording(command != nil) }
    }

    func capture(_ event: NSEvent) {
        guard let command = recording, let decision = decide(event) else { return }
        switch decision {
        case .cancel: break
        case .clear: apply(["op": "shortcut", "id": command, "keyCode": NSNull(), "modifiers": 0])
        case .bind(let chord):
            apply(["op": "shortcut", "id": command, "keyCode": Int(chord.key_code),
                   "modifiers": Int(chord.modifiers.carbon)])
        }
        record(nil)
    }
}
