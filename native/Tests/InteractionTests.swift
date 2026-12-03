import AppKit
import XCTest

// End-to-end paths a person takes through the island, the launcher and Settings: real windows and
// views, real key and mouse events through NSApp.sendEvent, recording stubs only for actions that
// leave the app. SwiftUI rows have no AppKit view, so launcher tests read the screen model they render.
final class InteractionTests: XCTestCase {
    @MainActor
    func testClickOnAPillActivityOpensItAndEscapeReturnsToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        XCTAssertTrue(panel.ignoresMouseEvents, "The bare resting pill must stay click-through")

        island.pushes.onBadge("3 agents are waiting for an answer")
        XCTAssertFalse(panel.ignoresMouseEvents)
        XCTAssertGreaterThan(panel.frame.width, island.resting.width)
        click(NSPoint(x: panel.frame.width / 2, y: panel.frame.height / 2), in: panel)
        settle("A click on the pill did not open what it shows") { panel.frame.height == island.fullHeight }
        XCTAssertTrue(panel.isKeyWindow)
        XCTAssertFalse(panel.firstResponder === island.editor)

        key(.escape, in: panel)
        settle("Escape did not return to search") { panel.firstResponder === island.editor }
        XCTAssertEqual(panel.frame.height, PanelLayout.searchHeight)
        type("ab", in: panel)
        XCTAssertEqual(island.editor?.string, "ab")
    }

    @MainActor
    func testTypingFiltersTheList() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.frame == island.searchFrame }

        type("sett", in: panel)
        XCTAssertEqual(island.editor?.string, "sett")
        settle("Typing did not open the list") { panel.frame.height == island.fullHeight }
        XCTAssertTrue(island.launcher.screen.rows.contains { $0.item == "command:settings" })

        type("qqq", in: panel)
        XCTAssertEqual(island.launcher.screen.query, "settqqq")
        XCTAssertFalse(island.launcher.screen.rows.contains { $0.item == "command:settings" })
    }

    @MainActor
    func testArrowKeysMoveTheSelection() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("s", in: panel)
        let rows = island.launcher.screen.rows.compactMap(\.row)
        let first = island.launcher.screen.selection
        let start = rows.firstIndex(of: first) ?? 0
        XCTAssertGreaterThan(rows.count, start + 2)

        key(.down, in: panel)
        XCTAssertEqual(island.launcher.screen.selection, rows[start + 1])
        key(.down, in: panel)
        XCTAssertEqual(island.launcher.screen.selection, rows[start + 2])
        key(.up, in: panel)
        key(.up, in: panel)
        XCTAssertEqual(island.launcher.screen.selection, first)
        XCTAssertEqual(island.editor?.string, "s")
    }

    @MainActor
    func testCalculatorShowsAGroupedDecimalResult() {
        let island = LiveIsland(["calculatorNumberStyle": "english"])
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }

        type("1000+0.5", in: panel)
        XCTAssertEqual(island.editor?.string, "1000+0.5")
        let result = island.launcher.screen.rows.first { $0.row != nil }
        XCTAssertEqual(result?.title, "1,000.5")
        XCTAssertEqual(result?.subtitle, "1000+0.5")
        settle("The result row is not shown") { panel.frame.height == island.fullHeight }
    }

    @MainActor
    func testCommandKOpensAndEscapeClosesTheActionMenu() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("sett", in: panel)
        island.select("command:settings", in: panel)

        key(40, "k", .command, in: panel)
        XCTAssertFalse(island.launcher.screen.menu?.items.isEmpty ?? true, "Command-K did not open the action menu")
        XCTAssertEqual(panel.frame.height, island.fullHeight)

        key(.escape, in: panel)
        XCTAssertNil(island.launcher.screen.menu)
        XCTAssertEqual(island.launcher.screen.query, "sett")
        XCTAssertEqual(island.selected, "command:settings")
        XCTAssertTrue(panel.isKeyWindow)
        XCTAssertEqual(island.actions, [])
    }

    @MainActor
    func testReturnRunsTheSelectedCommandThroughItsStub() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }

        type("adaptive", in: panel)
        island.select("command:noise-control-adaptive", in: panel)
        key(.return, in: panel)
        XCTAssertEqual(island.actions, ["command:noise-control-adaptive"])
        settle("The launcher stayed open after the command") { panel.frame == island.resting }

        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("sett", in: panel)
        island.select("command:settings", in: panel)
        key(.return, in: panel)
        XCTAssertEqual(island.actions, ["command:noise-control-adaptive", "settings"])
    }

    @MainActor
    func testEscapeClearsFoldsThenCloses() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("ab", in: panel)
        settle { panel.frame.height == island.fullHeight }

        key(.escape, in: panel)
        XCTAssertEqual(island.editor?.string, "")
        XCTAssertTrue(panel.isKeyWindow)
        key(.escape, in: panel)
        settle("The second Escape did not fold the list") { panel.frame == island.searchFrame }
        XCTAssertTrue(panel.isKeyWindow)
        key(.escape, in: panel)
        settle("The third Escape did not fold the launcher into the pill") { panel.frame == island.resting }
        XCTAssertFalse(panel.isKeyWindow)
        XCTAssertTrue(panel.ignoresMouseEvents)
    }

    @MainActor
    func testReopenedLauncherStillTakesTyping() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("ab", in: panel)
        for _ in 0..<3 { key(.escape, in: panel) }
        settle { panel.frame == island.resting }

        island.controller.toggle()
        settle { panel.isKeyWindow }
        XCTAssertTrue(panel.firstResponder === island.editor)
        type("cd", in: panel)
        XCTAssertEqual(island.editor?.string, "cd")
        XCTAssertEqual(island.launcher.screen.query, "cd")
    }

    @MainActor
    func testRapidTogglesSettleOpenAndTakeTyping() {
        let island = LiveIsland(["animationsEnabled": true])
        defer { island.stop() }
        let panel = island.place()
        for _ in 0..<5 {
            island.controller.toggle()
            RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005))
        }
        settle("Five toggles did not end open") { !island.controller.isMoving && panel.frame == island.searchFrame }
        XCTAssertTrue(panel.isKeyWindow)
        type("a", in: panel)
        XCTAssertEqual(island.editor?.string, "a")

        island.controller.toggle()
        settle("The sixth toggle did not close") { !island.controller.isMoving && panel.frame == island.resting }
        XCTAssertFalse(panel.isKeyWindow)
    }

    @MainActor
    func testSecondOpenKeepsTheSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.open()
        settle { panel.isKeyWindow }
        type("ab", in: panel)
        let frame = panel.frame

        island.controller.open()
        RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005))
        XCTAssertEqual(island.editor?.string, "ab")
        XCTAssertEqual(island.launcher.screen.query, "ab")
        XCTAssertEqual(panel.frame, frame)
        type("c", in: panel)
        XCTAssertEqual(island.editor?.string, "abc")
    }

    @MainActor
    func testOpenBeforeThePillIsPlacedLeavesNothingBehind() {
        let island = LiveIsland()
        defer { island.stop() }
        island.controller.open()
        island.controller.open(page: .waiting)
        XCTAssertFalse(NSApp.windows.contains { $0 is IslandPanel && $0.isVisible })

        let panel = island.place()
        XCTAssertEqual(panel.frame, island.resting)
        island.controller.toggle()
        settle("The first open after placement did not open") { panel.frame == island.searchFrame }
        type("ab", in: panel)
        XCTAssertEqual(island.editor?.string, "ab")
    }

    @MainActor
    func testSettingsOpensFromTheLauncherAndItsSearchTakesTyping() {
        let island = LiveIsland()
        island.mountsSettings = true
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("sett", in: panel)
        island.select("command:settings", in: panel)
        key(.return, in: panel)

        settle("Settings did not open") { island.settingsWindow != nil }
        settle("The launcher stayed open over Settings") { panel.frame == island.resting }
        guard let window = island.settingsWindow else { return }
        XCTAssertNil(field("City", in: window))
        _ = focusSearch(in: window)
        type("city", in: window)
        XCTAssertEqual(field("Search Settings", in: window)?.stringValue, "city")
        settle("No search results") { all(NSTableView.self, in: window.contentView).first?.numberOfRows ?? 0 > 0 }
        key(.return, in: window)
        settle("The result did not open its page") { field("City", in: window) != nil }
    }

    @MainActor
    func testSettingsSidebarSwitchesPages() throws {
        let island = LiveIsland()
        defer { island.stop() }
        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not open")
        settle { !all(NSTableView.self, in: window.contentView).isEmpty }
        XCTAssertNil(field("City", in: window))

        // Rows follow SettingsView's sidebar: 0 is the General header, 1 General, 2 Island.
        func open(_ row: Int) {
            guard let sidebar = all(NSTableView.self, in: window.contentView).first else { return XCTFail("No sidebar") }
            let rect = sidebar.rect(ofRow: row)
            click(sidebar.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil), in: window)
        }
        open(2)
        settle("The Island page did not open") { field("City", in: window) != nil }
        open(1)
        settle("The General page did not open") { field("City", in: window) == nil }
    }

    @MainActor
    func testShortcutRecorderTakesKeysUntilEscape() throws {
        let island = LiveIsland()
        defer { island.stop() }
        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not open")
        let search = try XCTUnwrap(focusSearch(in: window))

        // The Record shortcut button's action; SwiftUI buttons have no AppKit view to click in-process.
        island.hotKey.begin()
        type("x", in: window)
        XCTAssertTrue(island.hotKey.recording)
        XCTAssertEqual(search.stringValue, "", "The recorder let a key through")

        key(.escape, in: window)
        XCTAssertFalse(island.hotKey.recording)
        XCTAssertNil(island.preferences.values["hotkey.togglePalette"])
        type("x", in: window)
        XCTAssertEqual(search.stringValue, "x")
        XCTAssertTrue(window.isVisible)
    }

    @MainActor
    func testSettingsClosesAndReopens() throws {
        let island = LiveIsland()
        defer { island.stop() }
        island.settings.show(about: false)
        let first = try XCTUnwrap(island.settingsWindow, "Settings did not open")

        key(13, "w", .command, in: first)
        settle("Command-W did not close Settings") { island.settingsWindow == nil }

        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not reopen")
        XCTAssertFalse(window === first)
        let search = try XCTUnwrap(focusSearch(in: window))
        type("anim", in: window)
        XCTAssertEqual(search.stringValue, "anim")
    }
}
