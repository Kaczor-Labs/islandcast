import Foundation
import Observation

@MainActor
@Observable
final class Preferences {
    private let file: URL
    private var damaged: Data?
    private(set) var warning: String?
    private(set) var values: [String: Any] = [:]
    var onChange: () -> Void = {}

    init(file: URL = URL.applicationSupportDirectory.appending(path: "Islandcast/settings.json")) {
        self.file = file
        if let data = try? Data(contentsOf: file) {
            if let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] {
                values = object
            } else {
                damaged = data
            }
        }
    }

    var animations: Bool { values["animationsEnabled"] as? Bool ?? true }
    var showsInCaptures: Bool { values["islandShowsInCaptures"] as? Bool ?? true }
    var appearance: [String: Any] { values["islandAppearance"] as? [String: Any] ?? [:] }
    func setAppearance(_ key: String, _ value: String) {
        var next = appearance
        next[key] = value
        save(["islandAppearance": next])
    }

    func save(_ changes: [String: Any], ranking: String? = nil, notify: Bool = true) {
        let next = values.merging(changes) { _, new in new }
        do {
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            if let damaged {
                let copy = file.appendingPathExtension("corrupt")
                if !FileManager.default.fileExists(atPath: copy.path) { try damaged.write(to: copy, options: .atomic) }
                self.damaged = nil
            }
            let options: JSONSerialization.WritingOptions = [.prettyPrinted, .sortedKeys]
            let data = try JSONSerialization.data(withJSONObject: next, options: options)
            if data != (try? Data(contentsOf: file)) { try data.write(to: file, options: .atomic) }
            values = next
            if let ranking {
                let path = file.deletingLastPathComponent().appending(path: "launcher-ranking.json")
                let contents = Data(ranking.utf8)
                if contents != (try? Data(contentsOf: path)) { try contents.write(to: path, options: .atomic) }
            }
            warning = nil
        } catch {
            warning = "Could not save settings. \(error.localizedDescription)"
        }
        if notify { onChange() }
    }

    var ranking: String {
        let path = file.deletingLastPathComponent().appending(path: "launcher-ranking.json")
        return (try? String(contentsOf: path, encoding: .utf8)) ?? ""
    }
}
