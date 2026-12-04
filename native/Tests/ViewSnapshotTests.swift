import AppKit
import SwiftUI
import XCTest

// The three core surfaces as their real root views on the fixed data of `LiveIsland`, rendered offscreen by
// `ViewSnapshot`. xcodebuild hands TEST_RUNNER_ISLANDCAST_SNAPSHOTS to the tests as ISLANDCAST_SNAPSHOTS:
// with it the PNG files stay in that folder to be looked at, without it they go to a temporary folder
// that the test removes.
final class ViewSnapshotTests: XCTestCase {
    private typealias Surface = (name: String, size: CGSize, view: () throws -> AnyView)

    // The pill and the launcher are the two states of the panel's one root view, taken from a panel that
    // is never ordered in, so the search editor is the one the app configures. Each render gets a panel of
    // its own: an editor that held text in an earlier host keeps that host's frame and draws higher.
    @MainActor
    private func surfaces(of live: LiveIsland) -> [Surface] {
        func panel(launcher: Bool, roundness: CGFloat) throws -> AnyView {
            let host = live.controller.makePanel().contentView as? NSHostingView<IslandCanvas.Content>
            let content = try XCTUnwrap(host?.rootView, "The panel's root view is no longer IslandCanvas.Content")
            content.state.showsLauncher = launcher
            content.state.roundness = roundness
            return AnyView(content)
        }
        let state = SettingsState(core: live.core, launcher: live.launcher, hotKey: live.hotKey, page: .general)
        let settings = SettingsView(state: state, preferences: live.preferences, pages: live.pages, text: live.text,
                                    backup: BackupPageState(host: live.text))
        // 96 by 24 points is the core's pill on a display without a notch; a resting pill is a capsule.
        let pill = CGSize(width: 96, height: 24)
        return [
            ("pill", pill, { try panel(launcher: false, roundness: pill.height / 2) }),
            ("launcher", CGSize(width: PanelLayout.width, height: PanelLayout.height), {
                live.launcher.query("island")
                return try panel(launcher: true, roundness: RoleTokens.launcherRadius)
            }),
            // The content size `SettingsController` gives the Settings window.
            ("settings", CGSize(width: 900, height: 700), { AnyView(settings) }),
        ]
    }

    // The folder the captures stay in, or a temporary one the test removes.
    private var destination: (url: URL, kept: Bool) {
        let kept = ProcessInfo.processInfo.environment["ISLANDCAST_SNAPSHOTS"].flatMap {
            $0.isEmpty ? nil : URL(fileURLWithPath: $0)
        }
        return (kept ?? FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString), kept != nil)
    }

    @MainActor
    private func capture(_ name: String, _ view: AnyView, _ size: CGSize, in folder: URL) throws {
        let file = try ViewSnapshot.write(view, size: size, named: name, in: folder)
        XCTAssertNotEqual(try Data(contentsOf: file), try ViewSnapshot.png(of: Color.clear, size: size),
                          "\(name) drew nothing")
    }

    // The states the three core captures leave out: every Settings page and every island page that has data.
    @MainActor
    func testEveryPageWritesACapture() throws {
        let id = LiveIsland.account
        let live = LiveIsland(["systemMonitorEnabled": true], files: [
            "day.json": #"{"enabled":true}"#,
            "ai-usage-accounts.json": #"{"accounts":[{"id":"\#(id)","provider":"codex","label":"Fixture","pinned":false}]}"#,
            "ai-usage-cache.json": #"{"entries":{"\#(id)":{"report":{"binary_path":"","observed_at":100,"windows":[{"period_type":"weekly","label":"Weekly","used_percent":20,"remaining_percent":80}]},"checked_at":100}}}"#
        ])
        defer { live.stop() }
        live.pages.music.setEnabled(true, observe: false)
        XCTAssertNil(live.pushes.update(["frame": #"{"v":1,"event":{"kind":"alert","id":"fixture","source":"Agent","title":"Review the plan"}}"#]))
        let panel = CGSize(width: PanelLayout.width, height: PanelLayout.height)
        let pages: [(page: IslandPage, ready: () -> Bool)] = [
            (.usage, { live.pages.usage.cards.first?.label == "Fixture" }),
            (.monitor, { live.pages.monitor.reading?.volumes?.isEmpty == false }),
            (.music, { live.pages.music.reply?.title == "Fixture Song" }),
            (.day, { live.pages.day.reply?.calendar == "Calendar" }),
            (.timer, { true }), (.alarms, { true }), (.waiting, { true }),
        ]
        let (folder, kept) = destination
        defer { if !kept { try? FileManager.default.removeItem(at: folder) } }
        for page in SettingsPage.allCases {
            let state = SettingsState(core: live.core, launcher: live.launcher, hotKey: live.hotKey, page: page)
            let view = SettingsView(state: state, preferences: live.preferences, pages: live.pages, text: live.text,
                                    backup: BackupPageState(host: live.text))
            try capture("settings-" + page.rawValue.lowercased().replacingOccurrences(of: " ", with: "-"),
                        AnyView(view), CGSize(width: 900, height: 700), in: folder)
        }
        let found = SettingsState(core: live.core, launcher: live.launcher, hotKey: live.hotKey, page: .general)
        found.query = "pill"
        XCTAssertFalse(found.results.isEmpty)
        try capture("settings-search", AnyView(SettingsView(
            state: found, preferences: live.preferences, pages: live.pages, text: live.text,
            backup: BackupPageState(host: live.text))), CGSize(width: 900, height: 700), in: folder)
        for (page, ready) in pages {
            live.pages.select(page)
            settle("\(page.rawValue) has no data") { ready() }
            let host = live.controller.makePanel().contentView as? NSHostingView<IslandCanvas.Content>
            let content = try XCTUnwrap(host?.rootView, "The panel's root view is no longer IslandCanvas.Content")
            content.state.showsLauncher = true
            content.state.page = page
            content.state.roundness = RoleTokens.launcherRadius
            try capture("page-" + page.rawValue.lowercased().replacingOccurrences(of: " ", with: "-"),
                        AnyView(content), panel, in: folder)
        }
    }

    @MainActor
    func testEachSurfaceWritesA2xPNGOfItsExactSize() throws {
        let live = LiveIsland()
        defer { live.stop() }
        let (folder, kept) = destination
        defer { if !kept { try? FileManager.default.removeItem(at: folder) } }
        try writeSurfaces(of: live, in: folder)

        // Half a point is a whole pixel at 2x.
        let half = try ViewSnapshot.png(of: Color.clear, size: CGSize(width: 10.5, height: 20.5))
        let image = try XCTUnwrap(NSBitmapImageRep(data: half))
        XCTAssertEqual([image.pixelsWide, image.pixelsHigh], [21, 41])
    }

    @MainActor
    private func writeSurfaces(of live: LiveIsland, in folder: URL) throws {
        for surface in surfaces(of: live) {
            let file = try ViewSnapshot.write(try surface.view(), size: surface.size, named: surface.name, in: folder)
            XCTAssertEqual(file, folder.appendingPathComponent(surface.name + ".png"))
            let data = try Data(contentsOf: file)
            let image = try XCTUnwrap(NSBitmapImageRep(data: data), "\(surface.name) is not a PNG")
            XCTAssertEqual(image.pixelsWide, 2 * Int(surface.size.width), surface.name)
            XCTAssertEqual(image.pixelsHigh, 2 * Int(surface.size.height), surface.name)
            XCTAssertEqual(image.size, surface.size, "\(surface.name) is not marked as 2x")
            XCTAssertNotEqual(data, try ViewSnapshot.png(of: Color.clear, size: surface.size),
                              "\(surface.name) drew nothing")
        }
    }

    // Byte-identical PNG data: every surface twice in turn from one fixture, so no state of an earlier
    // render reaches a later one, and once more from a second fixture built from scratch.
    @MainActor
    func testTheSameInputRendersTheSameBytes() throws {
        func render(rounds: Int) throws -> [[(name: String, data: Data)]] {
            let live = LiveIsland()
            defer { live.stop() }
            let surfaces = surfaces(of: live)
            return try (0..<rounds).map { _ in
                try surfaces.map { ($0.name, try ViewSnapshot.png(of: try $0.view(), size: $0.size)) }
            }
        }
        let rounds = try render(rounds: 2) + render(rounds: 1)
        for (round, later) in rounds.enumerated().dropFirst() {
            for (first, again) in zip(rounds[0], later) {
                XCTAssertTrue(first.data == again.data, "\(first.name) differs in render \(round + 1) of the same input")
            }
        }
    }

    @MainActor
    func testRefusesTheCheckoutAndPersonalFolders() throws {
        let tests = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let checkout = tests.deletingLastPathComponent().deletingLastPathComponent()
        let home = FileManager.default.homeDirectoryForCurrentUser
        for closed in [checkout, tests, home.appendingPathComponent("Desktop/captures"),
                       home.appendingPathComponent("Documents"), home.appendingPathComponent("Downloads/captures")] {
            XCTAssertTrue(ViewSnapshot.refuses(closed), closed.lastPathComponent)
        }
        let sibling = checkout.deletingLastPathComponent().appendingPathComponent(checkout.lastPathComponent + "-captures")
        for scratch in [FileManager.default.temporaryDirectory, sibling] {
            XCTAssertFalse(ViewSnapshot.refuses(scratch), scratch.lastPathComponent)
        }

        let folder = tests.appendingPathComponent("refused-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        XCTAssertThrowsError(try ViewSnapshot.write(Color.clear, size: CGSize(width: 1, height: 1), named: "refused",
                                                    in: folder)) {
            XCTAssertEqual($0 as? ViewSnapshot.Failure, .closedFolder(folder.path))
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.path))
    }

    // A path names a closed folder in more ways than one, and only what exists resolves: a symlink, the
    // `/private` alias of a system folder, another letter case, each followed by folders `write` would make.
    @MainActor
    func testRefusesEveryNameOfAClosedFolder() throws {
        let files = FileManager.default
        let base = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let root = base.appendingPathComponent("Closed")
        try files.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: base) }
        let link = base.appendingPathComponent("link")
        try files.createSymbolicLink(at: link, withDestinationURL: root)
        XCTAssertTrue(ViewSnapshot.refuses(link, closed: [root]), "a symlink")
        XCTAssertTrue(ViewSnapshot.refuses(link.appendingPathComponent("missing/sub"), closed: [root]),
                      "a missing folder behind a symlink")
        // Behind a symlink `..` is the parent of the folder it points to, here the closed one.
        try files.createDirectory(at: root.appendingPathComponent("inner"), withIntermediateDirectories: false)
        let deep = base.appendingPathComponent("deep")
        try files.createSymbolicLink(at: deep, withDestinationURL: root.appendingPathComponent("inner"))
        XCTAssertTrue(ViewSnapshot.refuses(deep.appendingPathComponent("../missing"), closed: [root]),
                      "a path that climbs out of a symlink with ..")

        // The temporary directory is `/var/…`, an alias of `/private/var/…`.
        let real = try XCTUnwrap(base.resourceValues(forKeys: [.canonicalPathKey]).canonicalPath)
        let alias = try XCTUnwrap(real.hasPrefix("/private/") ? String(real.dropFirst("/private".count)) : nil,
                                  "The temporary directory has no /private alias")
        let named = { (path: String, child: String) in URL(fileURLWithPath: path).appendingPathComponent(child) }
        XCTAssertTrue(ViewSnapshot.refuses(named(real, "Closed/missing"), closed: [named(alias, "Closed")]),
                      "a missing folder under /private, closed by its alias")
        XCTAssertTrue(ViewSnapshot.refuses(named(alias, "Closed/missing"), closed: [named(real, "Closed")]),
                      "a missing folder under the alias, closed by /private")
        XCTAssertTrue(ViewSnapshot.refuses(named(alias, "Closed/missing"), closed: [named(alias, "Absent"), root]),
                      "a closed folder listed after one that does not exist")

        // On a volume that tells letter case apart, another case is another folder.
        let home = files.homeDirectoryForCurrentUser
        if try root.resourceValues(forKeys: [.volumeSupportsCaseSensitiveNamesKey]).volumeSupportsCaseSensitiveNames == false {
            XCTAssertTrue(ViewSnapshot.refuses(base.appendingPathComponent("closed/missing"), closed: [root]),
                          "another letter case")
        }
        if try home.resourceValues(forKeys: [.volumeSupportsCaseSensitiveNamesKey]).volumeSupportsCaseSensitiveNames == false {
            XCTAssertTrue(ViewSnapshot.refuses(home.appendingPathComponent("desktop/captures")), "desktop in lower case")
        }

        for open in [base, base.appendingPathComponent("Closed-captures/missing"), named(real, "open")] {
            XCTAssertFalse(ViewSnapshot.refuses(open, closed: [root]), open.lastPathComponent)
        }

        // The same through `write`, with the checkout behind the symlink.
        let tests = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        let made = tests.appendingPathComponent("missing-\(UUID().uuidString)")
        let checkout = base.appendingPathComponent("checkout")
        try files.createSymbolicLink(at: checkout, withDestinationURL: tests)
        defer { try? files.removeItem(at: made) }
        let folder = checkout.appendingPathComponent(made.lastPathComponent).appendingPathComponent("sub")
        XCTAssertThrowsError(try ViewSnapshot.write(Color.clear, size: CGSize(width: 1, height: 1), named: "refused",
                                                    in: folder)) {
            XCTAssertEqual($0 as? ViewSnapshot.Failure, .closedFolder(folder.path))
        }
        XCTAssertFalse(files.fileExists(atPath: made.path), "write made a folder in the checkout")
    }
}
