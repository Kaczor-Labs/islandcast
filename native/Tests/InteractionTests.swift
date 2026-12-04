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


    // Each test finds a control by its accessibility identifier, as VoiceOver and UI automation do, and drives it there.

    @MainActor
    func testPillIdentifierOpensTheLauncher() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.pushes.onBadge("3 agents are waiting for an answer")
        click(AccessibilityID.pill, in: panel)
        settle("A click on the pill did not open what it shows") { panel.frame.height == island.fullHeight }
        XCTAssertTrue(panel.isKeyWindow)
    }

    @MainActor
    func testSearchIdentifierTakesTyping() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.frame == island.searchFrame }
        let search = click(AccessibilityID.search, in: panel)
        XCTAssertTrue(search === island.editor, "The search identifier is not on the search editor")
        type("ab", in: panel)
        XCTAssertEqual(island.editor?.string, "ab")
        XCTAssertEqual(island.launcher.screen.query, "ab")
    }

    @MainActor
    func testLauncherRowIdentifierRunsItsItem() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.isKeyWindow }
        type("noise control", in: panel)
        settle { panel.frame.height == island.fullHeight }
        XCTAssertNotEqual(island.selected, "command:noise-control-transparency")
        click(AccessibilityID.launcherRow("command:noise-control-transparency"), in: panel)
        XCTAssertEqual(island.actions, ["command:noise-control-transparency"])
    }

    @MainActor
    func testSettingsSidebarIdentifierOpensItsPage() throws {
        let island = LiveIsland()
        defer { island.stop() }
        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not open")
        XCTAssertNil(field("City", in: window))
        press(AccessibilityID.settingsSidebar(.island), in: window)
        settle("The Island page did not open") { field("City", in: window) != nil }
        press(AccessibilityID.settingsSidebar(.general), in: window)
        settle("The General page did not open") { field("City", in: window) == nil }
    }

    @MainActor
    func testSettingsToggleIdentifierSavesItsKey() throws {
        let island = LiveIsland()
        defer { island.stop() }
        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not open")
        press(AccessibilityID.settingsToggle("animationsEnabled"), in: window)
        settle("The toggle did not save its key") { island.preferences.values["animationsEnabled"] as? Bool == true }
        XCTAssertEqual(island.preferences.values["launcherShowsSuggestions"] as? Bool, nil, "The press changed another toggle")
    }

    // Capture: the page switches a feature on, the launcher lists its command, and the recorder stores a
    // shortcut, ignores a plain key and leaves on Escape.
    @MainActor
    func testCapturePageSwitchesAFeatureAndRecordsItsShortcut() throws {
        let island = LiveIsland(files: ["capture-fixture": ""])
        defer { island.stop() }
        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not open")
        let pick = "command:nc-pick-color"
        let command = { island.capture.state?.commands.first { $0.id == pick } }
        let listed = {
            island.launcher.query("pick color")
            return island.launcher.screen.rows.first { $0.item == pick }
        }
        press(AccessibilityID.settingsSidebar(.capture), in: window)
        settle("The Capture page did not load") { island.capture.state != nil }
        XCTAssertEqual(command()?.enabled, false)
        XCTAssertNil(listed(), "A command behind a disabled switch is in the launcher")
        XCTAssertNotNil(element(CaptureSettingsView.recorderID(pick), in: window),
                        "A command behind a disabled switch left the page")

        press(CaptureSettingsView.toggleID("colorPicker"), in: window)
        settle("The switch did not save") { command()?.enabled == true }
        XCTAssertNotNil(listed())

        press(CaptureSettingsView.recorderID(pick), in: window)
        XCTAssertEqual(island.capture.recording, pick)
        type("x", in: window)
        XCTAssertEqual(island.capture.recording, pick, "A key that cannot be a shortcut ended the recording")
        key(8, "c", [.command, .control], in: window)
        settle("The shortcut was not stored") { command()?.keycaps == ["⌃", "⌘", "C"] }
        XCTAssertNil(island.capture.recording)
        XCTAssertEqual(listed()?.keycaps, ["⌃", "⌘", "C"])

        press(CaptureSettingsView.recorderID(pick), in: window)
        key(.escape, in: window)
        XCTAssertNil(island.capture.recording)
        XCTAssertEqual(command()?.keycaps, ["⌃", "⌘", "C"])
        XCTAssertTrue(window.isVisible)

        press(CaptureSettingsView.clearID(pick), in: window)
        settle("The shortcut was not cleared") { command().map { $0.keycaps == nil } == true }
        XCTAssertNil(listed()?.keycaps)
    }

    // Capture commands are found by typing in the launcher, and Escape puts the launcher away.
    @MainActor
    func testTypingFindsCaptureCommandsAndEscapeFoldsTheLauncher() {
        let island = LiveIsland(files: ["capture-fixture": ""])
        defer { island.stop() }
        island.capture.apply(["op": "preferences", "colorPicker": true])
        settle("The switch did not save") { island.capture.state?.preferences.colorPicker == true }
        let panel = island.place()
        island.controller.toggle()
        settle { panel.frame == island.searchFrame }

        type("pick color", in: panel)
        settle("Typing did not open the list") { panel.frame.height == island.fullHeight }
        XCTAssertEqual(island.launcher.screen.rows.compactMap(\.item).first, "command:nc-pick-color")
        key(.escape, in: panel)
        XCTAssertEqual(island.editor?.string, "", "Escape did not clear the query")
        type("capture text", in: panel)
        XCTAssertEqual(island.launcher.screen.rows.compactMap(\.item).first, "command:nc-capture-text")
        for _ in 0..<3 { key(.escape, in: panel) }
        settle("Escape did not fold the launcher into the pill") { panel.frame == island.resting }
    }

    // Every hot key steps aside while either recorder listens, and a capture chord macOS refuses on the
    // way back is marked on the page. The facade's test covers Show Launcher refusing a capture chord.
    @MainActor
    func testCaptureHotKeysStepAsideForBothRecordersAndReportARefusal() throws {
        let island = LiveIsland(files: ["capture-fixture": ""])
        defer { island.stop() }
        island.settings.show(about: false)
        let window = try XCTUnwrap(island.settingsWindow, "Settings did not open")
        let pick = "command:nc-pick-color"
        island.capture.apply(["op": "shortcut", "id": pick, "keyCode": 8, "modifiers": 256 | 4096])
        settle("The shortcut was not stored") { island.capture.state?.commands.contains { $0.keyCode == 8 } == true }
        let commands = try XCTUnwrap(island.capture.state).commands
        let id = try XCTUnwrap(CaptureShortcuts.bindings(commands).first).id
        var ran = 0
        var held = 0
        var refuse = false
        let shortcuts = CaptureShortcuts { _ in ran += 1 }
        shortcuts.start { _ in
            guard !refuse else { return nil }
            held += 1
            return { held -= 1 }
        }
        shortcuts.follow(island.hotKey, island.capture) { _, _ in }
        XCTAssertEqual(shortcuts.register(commands), [])
        XCTAssertEqual(held, 1)

        // The Record shortcut button's action; SwiftUI buttons have no AppKit view to click in-process.
        island.hotKey.begin()
        shortcuts.pressed(id)
        XCTAssertEqual([ran, held], [0, 0], "A capture hot key stayed live while Show Launcher recorded")
        key(8, "c", [.command, .control], in: window)
        XCTAssertFalse(island.hotKey.recording)
        XCTAssertEqual(held, 1, "The capture hot keys did not return when the recorder finished")

        island.hotKey.begin()
        refuse = true
        key(.escape, in: window)
        XCTAssertEqual(island.capture.rejected, [pick], "A refusal on the way back did not reach the page")

        refuse = false
        island.capture.record(pick)
        XCTAssertEqual(held, 0)
        key(.escape, in: window)
        XCTAssertNil(island.capture.recording)
        XCTAssertEqual(island.capture.rejected, [])
        shortcuts.pressed(id)
        XCTAssertEqual([ran, held], [1, 1])
    }

    // A notice outranks the pill's activities. It takes clicks only when it has somewhere to go.
    @MainActor
    func testANoticeWidensThePillAndOnlyAnActionTakesClicks() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.controller.showNotice(IslandNotice(text: "Recognizing text…", symbol: "text.viewfinder", progress: true))
        XCTAssertGreaterThan(panel.frame.width, island.resting.width)
        XCTAssertTrue(panel.ignoresMouseEvents, "A notice without an action must stay click-through")

        // Without a pill the caller has to find another way to reach the person.
        island.preferences.save(["islandAppearance": ["displays": "externalOnly"]], notify: false)
        let hidden = NSScreen.screens.allSatisfy { screen in
            (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)
                .map { CGDisplayIsBuiltin($0.uint32Value) != 0 } ?? false
        }
        XCTAssertEqual(island.controller.showNotice(IslandNotice(text: "No text found", symbol: "text.viewfinder", failure: true)), !hidden)
        island.preferences.save(["islandAppearance": ["displays": "primaryDisplay"]], notify: false)
        island.controller.showNotice(nil)

        island.controller.showNotice(IslandNotice(text: String(repeating: "A long first line ", count: 20), symbol: "text.viewfinder"))
        island.controller.endProgress()
        XCTAssertEqual(panel.frame.width, IslandCanvas.noticeWidth, "Ending progress removed a later notice")

        var opened = 0
        island.controller.showNotice(IslandNotice(text: "Capture Text is off", symbol: "text.viewfinder", failure: true) {
            opened += 1
        })
        XCTAssertFalse(panel.ignoresMouseEvents)
        click(NSPoint(x: panel.frame.width / 2, y: panel.frame.height / 2), in: panel)
        settle("A click on the notice did not run its action") { opened == 1 }
        XCTAssertEqual(panel.frame.width, island.resting.width)
        XCTAssertTrue(panel.ignoresMouseEvents)

        island.controller.showNotice(IslandNotice(text: "Recognizing text…", symbol: "text.viewfinder", progress: true))
        island.controller.endProgress()
        XCTAssertEqual(panel.frame.width, island.resting.width)
    }

    // Launcher sub-views: each opens from the launcher, takes a typed filter, and Escape clears the
    // filter, then returns to the root launcher.

    @MainActor
    func testClipboardHistoryTakesAFilterAndEscapesToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.clipboard.setEnabled(true, fallback: false)
        island.clipboard.sessionWake()
        // Each launcher open checks the pasteboard, as the app does; the test copies into its own pasteboard.
        // The history keeps a copy only while the pasteboard still holds it, so each copy is read back first.
        var history: [String] = []
        for copied in ["alpha fixture", "beta fixture"] {
            island.board.clearContents()
            island.board.setString(copied, forType: .string)
            island.controller.toggle()
            settle { panel.isKeyWindow }
            island.controller.close(animated: false)
            var reply: [String: Any]?
            Task { reply = await island.text.clipboard.send("search", ["query": "", "files": false]) }
            settle { reply != nil }
            history = (reply?["rows"] as? [[String: Any]] ?? []).compactMap { $0["title"] as? String }
        }
        XCTAssertEqual(history, ["beta fixture", "alpha fixture"], "The launcher did not capture the copies")

        island.run("command:clipboard-history", typing: "clipboard")
        settle("Clipboard History did not list the copies") {
            island.text.page == .clipboard && island.text.rows.map(\.title) == ["beta fixture", "alpha fixture"]
        }
        type("alp", in: panel)
        settle("The filter did not narrow the history") { island.text.rows.map(\.title) == ["alpha fixture"] }
        XCTAssertEqual(island.text.query, "alp")
        key(.escape, in: panel)
        settle("Escape did not clear the filter") { island.text.rows.count == 2 }
        XCTAssertEqual(island.text.page, .clipboard)
        island.escapeToSearch()
        XCTAssertEqual(island.actions, [], "Clipboard History left the app")
    }

    @MainActor
    func testSnippetsTakeAFilterAndEscapeToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        seed(island, "snippet_save", ["name": "Greeting", "body": "Hello"])
        seed(island, "snippet_save", ["name": "Signature", "body": "Regards"])

        island.run("command:search-snippets", typing: "snip")
        settle("Snippets did not list the saved snippets") { island.text.page == .snippets && island.text.rows.count == 2 }
        type("greet", in: panel)
        settle("The filter did not narrow the snippets") { island.text.rows.map(\.title) == ["Greeting"] }
        key(.escape, in: panel)
        settle("Escape did not clear the filter") { island.text.rows.count == 2 }
        island.escapeToSearch()
    }

    @MainActor
    func testQuicklinksTakeAFilterAndEscapeToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        seed(island, "quicklink_settings", ["enabled": true])
        seed(island, "quicklink_save", ["name": "Docs", "link": "https://example.com/docs?q={query}"])
        seed(island, "quicklink_save", ["name": "Mail", "link": "https://example.com/mail"])

        island.run("command:search-quicklinks", typing: "quickl")
        settle("Quicklinks did not list the saved links") { island.text.page == .quicklinks && island.text.rows.count == 2 }
        type("mai", in: panel)
        settle("The filter did not narrow the quicklinks") { island.text.rows.map(\.title) == ["Mail"] }
        key(.escape, in: panel)
        settle("Escape did not clear the filter") { island.text.rows.count == 2 }
        island.escapeToSearch()
    }

    @MainActor
    func testEmojiTakeAFilterAndEscapeToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()

        island.run("command:search-emoji", typing: "emoji")
        settle("Emoji did not list symbols") { island.text.page == .emoji && !island.text.rows.isEmpty }
        let unfiltered = island.text.rows.count
        type("grinning", in: panel)
        settle("The filter did not find the grinning face") {
            island.text.rows.count < unfiltered && island.text.rows.contains { $0.id == "😀" }
        }
        key(.escape, in: panel)
        settle("Escape did not clear the filter") { island.text.query.isEmpty && island.text.rows.count == unfiltered }
        island.escapeToSearch()
    }

    // Island pages: each opens from the launcher, one control responds, and Escape returns to search.
    // Pages read the fixed sources `LiveIsland` gives them; controls that leave the app are recorded.

    @MainActor
    func testTimerStartsFromItsFieldAndEscapesToSearch() throws {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.run("downloads-extras:timer", typing: "timer")
        settle("The Timer page did not open") { field("Duration and label", in: panel) != nil }

        let duration = try XCTUnwrap(field("Duration and label", in: panel))
        click(duration.convert(NSPoint(x: duration.bounds.midX, y: duration.bounds.midY), to: nil), in: panel)
        type("5m", in: panel)
        key(.return, in: panel)
        settle("The timer did not start") { field("Duration and label", in: panel) == nil }
        XCTAssertEqual(island.pages.timer.reply?.badge, "05:00")
        island.escapeToSearch()
    }

    @MainActor
    func testAlarmsAddFromTheirFieldAndEscapeToSearch() throws {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.run("alarm:open", typing: "alarms")
        settle("The Alarms page did not open") { field("Time, repeat and label", in: panel) != nil }

        let time = try XCTUnwrap(field("Time, repeat and label", in: panel))
        click(time.convert(NSPoint(x: time.bounds.midX, y: time.bounds.midY), to: nil), in: panel)
        type("7:00", in: panel)
        key(.return, in: panel)
        settle("The alarm was not added") { island.pages.alarms.reply?.rows.count == 1 }
        XCTAssertNil(island.pages.alarms.reply?.error)
        XCTAssertEqual(time.stringValue, "", "The field kept the added alarm")
        island.escapeToSearch()
    }

    @MainActor
    func testDayRefreshesWithCommandRAndEscapesToSearch() {
        let island = LiveIsland(files: ["day.json": #"{"enabled":true}"#])
        defer { island.stop() }
        let panel = island.place()
        island.run("day:open", typing: "day")
        settle("The Day page did not read the calendar") { island.pages.day.reply?.calendar == "Calendar" }
        XCTAssertEqual(island.actions.filter { $0 == "calendar" }.count, 1)

        key(15, "r", .command, in: panel)
        settle("Command-R did not refresh the day") { island.actions.filter { $0 == "calendar" }.count == 2 }
        island.escapeToSearch()
    }

    @MainActor
    func testMusicPlayButtonSendsTheControlAndEscapesToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        island.pages.music.setEnabled(true, observe: false)
        island.pages.updateCommands()
        island.run("music:now-playing", typing: "now playing")
        settle("The Music page did not show the track") { island.pages.music.reply?.title == "Fixture Song" }

        // Buttons in order: Back, Previous, Play, Next.
        island.press(2)
        settle("Play did not send the control") { island.actions.contains { $0.contains("to playpause") } }
        XCTAssertTrue(panel.isKeyWindow)
        island.escapeToSearch()
    }

    @MainActor
    func testAIUsageRefreshButtonChecksTheAccountAndEscapesToSearch() {
        let id = LiveIsland.account
        let island = LiveIsland(files: [
            "ai-usage-accounts.json": #"{"accounts":[{"id":"\#(id)","provider":"codex","label":"Fixture","pinned":false}]}"#,
            "ai-usage-cache.json": #"{"entries":{"\#(id)":{"report":{"binary_path":"","observed_at":100,"windows":[{"period_type":"weekly","label":"Weekly","used_percent":20,"remaining_percent":80}]},"checked_at":100}}}"#
        ])
        defer { island.stop() }
        island.place()
        island.run("command:ai-usage", typing: "ai usage")
        settle("The AI Usage page did not show the account") { island.pages.usage.cards.first?.label == "Fixture" }
        XCTAssertFalse(island.actions.contains("usage:\(id)"), "A fresh cache was checked again")

        // Buttons in order: Back, Refresh.
        island.press(1)
        settle("Refresh did not check the account") { island.pages.usage.cards.first?.error == "Fixture failure" }
        XCTAssertEqual(island.actions.filter { $0 == "usage:\(id)" }.count, 1)
        island.escapeToSearch()
    }

    @MainActor
    func testSystemMonitorEjectButtonEjectsAndEscapesToSearch() {
        let island = LiveIsland(["systemMonitorEnabled": true])
        defer { island.stop() }
        island.place()
        island.run("command:system-monitor", typing: "system monitor")
        settle("The System Monitor page did not list the disk") {
            island.pages.monitor.reading?.volumes?.map(\.id) == [LiveIsland.volume]
        }

        // Buttons in order: Back, Eject.
        island.press(1)
        settle("Eject did not eject the disk") { island.actions.contains("eject:\(LiveIsland.volume)") }
        settle("The disk shows no eject result") { island.pages.monitor.results[LiveIsland.volume].map { $0 != "Ejecting…" } ?? false }
        island.escapeToSearch()
    }

    @MainActor
    func testWaitingDismissButtonClearsTheEntryAndEscapesToSearch() {
        let island = LiveIsland()
        defer { island.stop() }
        let panel = island.place()
        XCTAssertNil(island.pushes.update(["frame": #"{"v":1,"event":{"kind":"alert","id":"fixture","source":"Agent","title":"Review the plan"}}"#]))
        island.run("push:waiting", typing: "waiting")
        settle("The Waiting page did not list the entry") {
            all(NSTableView.self, in: panel.contentView).first?.numberOfRows == 1
        }

        // Buttons in order: Back, Dismiss.
        island.press(1)
        settle("Dismiss did not clear the entry") { all(NSTableView.self, in: panel.contentView).isEmpty }
        XCTAssertTrue(island.pushes.entries.isEmpty)
        island.escapeToSearch()
    }
}

@MainActor
private func seed(_ island: LiveIsland, _ event: String, _ values: [String: Any],
                  file: StaticString = #filePath, line: UInt = #line) {
    var reply: [String: Any]?
    Task { reply = await island.text.items(event, values) }
    settle("Could not save the fixture", file: file, line: line) { reply != nil }
    var loaded = false
    Task { await island.text.refreshCatalogue(); loaded = true }
    settle { loaded }
    XCTAssertNil(reply?["error"], "\(reply ?? [:])", file: file, line: line)
}
