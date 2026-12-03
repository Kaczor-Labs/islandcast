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

    @MainActor
    func testEachSurfaceWritesA2xPNGOfItsExactSize() throws {
        let live = LiveIsland()
        defer { live.stop() }
        let kept = ProcessInfo.processInfo.environment["ISLANDCAST_SNAPSHOTS"].flatMap {
            $0.isEmpty ? nil : URL(fileURLWithPath: $0)
        }
        let folder = kept ?? FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { if kept == nil { try? FileManager.default.removeItem(at: folder) } }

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
}
