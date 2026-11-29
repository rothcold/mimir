import CoreGraphics
import XCTest

@MainActor
final class IOSWorkspaceUITests: XCTestCase {
    func testVerifiedWorkspaceRestoreAndFilePreview() throws {
        continueAfterFailure = false
        let environment = ProcessInfo.processInfo.environment
        let address = try XCTUnwrap(environment["IOS_NOISE_TEST_ADDRESS"])
        let pin = try XCTUnwrap(environment["IOS_NOISE_TEST_PIN"])
        let owner = try XCTUnwrap(environment["IOS_NOISE_TEST_OWNER"])
        let app = XCUIApplication()
        app.launch()

        selectServer(app, address: address, pin: pin)
        XCTAssertTrue(app.staticTexts["Noise server identity verified."].waitForExistence(timeout: 10))
        capture("01-pin-verified", app: app)
        enroll(app, owner: owner, label: "Simulator Flow")
        capture("02-workspace", app: app)

        app.terminate()
        app.launch()
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10), "device-only Keychain restore")
        tap(app.buttons["Inbox"], in: app)
        XCTAssertTrue(app.staticTexts["Inbox"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Simulator final reply")).firstMatch.exists)
        capture("03-inbox", app: app)
        tap(app.buttons.containing(.staticText, identifier: "Received files").firstMatch, in: app)
        XCTAssertTrue(app.staticTexts["finalReply"].waitForExistence(timeout: 10))
        verifyIdentityImages(app, agent: "Kite Fixture", customOwner: true)
        capture("04-conversation", app: app)
        verifyProfileEdits(app)

        let svg = app.buttons["Open download-only.svg"]
        tap(svg, in: app)
        XCTAssertTrue(app.staticTexts["Download only. This file won’t be previewed."].waitForExistence(timeout: 10))
        XCTAssertFalse(app.images["Image preview"].exists)
        capture("05-download-only", app: app)
        tap(app.buttons["Done"], in: app)
        saveBinary(app)
        sendReplyAndAttachment(app)
        startThread(app)

        tap(app.buttons["Settings"], in: app)
        tap(app.buttons["Sign out this device"], in: app)
        tap(app.buttons["Sign out"], in: app)
        XCTAssertTrue(app.staticTexts["Reconnect"].waitForExistence(timeout: 10))
        app.terminate()
        app.launch()
        XCTAssertTrue(app.staticTexts["Sign in"].waitForExistence(timeout: 10), "logout removes local device credential")
    }

    func testVerifiedWorkspaceRevocationAndReconnect() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        try XCTSkipUnless(env["IOS_NOISE_TEST_CONTROL"] != nil, "Requires the disposable reconnect fixture")
        let control = try XCTUnwrap(env["IOS_NOISE_TEST_CONTROL"].flatMap(URL.init(string:)))
        let address = try XCTUnwrap(env["IOS_NOISE_TEST_ADDRESS"])
        let alias = try XCTUnwrap(env["IOS_NOISE_TEST_ALIAS"])
        let pin = try XCTUnwrap(env["IOS_NOISE_TEST_PIN"])
        let owner = try XCTUnwrap(env["IOS_NOISE_TEST_OWNER"])
        let app = XCUIApplication()
        app.launch()
        selectServer(app, address: address, pin: pin)
        enroll(app, owner: owner, label: "Simulator Live Revocation")
        _ = try await fixture(control, "original-device")
        try await verifyEndpointScope(app, control: control, address: address, alias: alias, pin: pin)
        try await recoverInterruptedSend(app, control: control)
        try await verifyRevokedSend(app, control: control)
        try await verifyLiveRevocation(app, control: control, owner: owner)
        try await verifyColdRevocation(app, control: control, owner: owner)
        try await verifyPinScope(app, control: control, address: address, owner: owner)
    }

    func testThreadTimelineViewport() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        try XCTSkipUnless(env["IOS_NOISE_TEST_TIMELINE"] != nil, "Requires the disposable timeline fixture")
        let control = try XCTUnwrap(env["IOS_NOISE_TEST_TIMELINE"].flatMap(URL.init(string:)))
        let app = XCUIApplication()
        app.launchArguments = ["-appearance", "Light"]
        app.launch()
        selectServer(app, address: try XCTUnwrap(env["IOS_NOISE_TEST_ADDRESS"]), pin: try XCTUnwrap(env["IOS_NOISE_TEST_PIN"]))
        enroll(app, owner: try XCTUnwrap(env["IOS_NOISE_TEST_OWNER"]), label: "Simulator Timeline")

        tap(app.buttons["General"], in: app)
        tap(app.buttons["Timeline reading"], in: app)
        let timeline = app.scrollViews["threadTimeline"]
        let editor = app.textViews["messageEditor"]
        let send = app.buttons["Send reply"]
        let initial = final("Initial long final", in: app)
        XCTAssertTrue(initial.waitForExistence(timeout: 10))
        capture("20-long-initial-bottom", app: app)
        assertAtEnd(initial, timeline: timeline)
        let composerFrame = editor.frame
        let sendFrame = send.frame
        let headerFrame = app.buttons["Back"].frame
        XCTAssertGreaterThanOrEqual(sendFrame.width, 44)
        XCTAssertGreaterThanOrEqual(sendFrame.height, 44)
        XCTAssertLessThan(timeline.frame.maxY, sendFrame.minY)
        try await expectReadState(control, earliest: true, specific: true)

        let earlier = try XCTUnwrap(findEarlierFinal(in: app, timeline: timeline))
        let earlierY = earlier.frame.minY
        XCTAssertTrue(app.buttons["Latest message"].isHittable)
        XCTAssertEqual(composerFrame, editor.frame, "Editor is outside the history scroller")
        XCTAssertEqual(sendFrame, send.frame)
        XCTAssertEqual(headerFrame, app.buttons["Back"].frame)

        tap(app.buttons["Manage thread"], in: app)
        capture("25-manage-thread", app: app)
        XCTAssertFalse(app.buttons["Move thread"].isEnabled, "Do not offer moves without another active category")
        tap(app.buttons["Refresh conversation"], in: app)
        XCTAssertTrue(send.waitForExistence(timeout: 10))
        XCTAssertEqual(earlier.frame.minY, earlierY, accuracy: 3, "Refresh must not move a reading position")
        _ = try await fixture(control, "append-while-away")
        try await Task.sleep(for: .seconds(5.8)) // ordinary foreground poll
        XCTAssertEqual(earlier.frame.minY, earlierY, accuracy: 3, "A new final must not move a reading position")
        XCTAssertEqual(editor.frame, composerFrame)

        tap(editor, in: app)
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        XCTAssertLessThan(send.frame.maxY, sendFrame.maxY - 100)
        XCTAssertLessThanOrEqual(send.frame.maxY, keyboard.frame.minY + 1)
        XCTAssertEqual(earlier.frame.minY, earlierY, accuracy: 3, "Focusing the fixed composer must not scroll away from the earlier message")
        XCTAssertEqual(headerFrame, app.buttons["Back"].frame)
        tap(app.buttons["Dismiss keyboard"], in: app)
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5))
        XCTAssertEqual(earlier.frame.minY, earlierY, accuracy: 3)
        XCTAssertEqual(editor.frame, composerFrame)

        tap(app.buttons["Latest message"], in: app)
        assertAtEnd(final("Appended final while away.", in: app), timeline: timeline)
        _ = try await fixture(control, "queue-while-following")
        let queueState = app.staticTexts["turnState-accepted"]
        assertAtEnd(queueState, timeline: timeline)
        _ = try await fixture(control, "finish-while-following")
        assertAtEnd(final("Growing final", in: app), timeline: timeline)
        XCTAssertFalse(app.buttons["Latest message"].exists)

        tap(app.buttons["Inbox"], in: app)
        tap(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Specific Inbox destination")).firstMatch, in: app)
        let specific = final("Specific Inbox destination", in: app)
        XCTAssertTrue(specific.waitForExistence(timeout: 10))
        let specificY = specific.frame.minY
        // Selectable text's accessibility frame includes padding outside the rendered glyphs.
        XCTAssertEqual(specificY, timeline.frame.minY, accuracy: 20, "Inbox positions the requested reply, not the latest turn")
        XCTAssertGreaterThan(specific.frame.maxY, timeline.frame.minY + 48)
        try await expectReadState(control, earliest: true, specific: false)
        try await Task.sleep(for: .seconds(5.8))
        XCTAssertEqual(specific.frame.minY, specificY, accuracy: 3, "Poll must not overwrite the Inbox jump")
        let afterInbox = try XCTUnwrap(findEarlierFinal(in: app, timeline: timeline, towardOlder: false))
        let afterInboxY = afterInbox.frame.minY
        _ = try await fixture(control, "append-after-inbox-jump")
        try await Task.sleep(for: .seconds(5.8))
        XCTAssertEqual(afterInbox.frame.minY, afterInboxY, accuracy: 3, "Poll must not reapply the Inbox jump")

        tap(app.buttons["Workspace directory"], in: app)
        let search = app.textFields["directorySearch"]
        tap(search, in: app)
        search.typeText("Timeline reading")
        tap(app.buttons["Timeline reading"], in: app)
        assertAtEnd(final("Later Inbox fixture final.", in: app), timeline: timeline)
        captureOverview(app, theme: "light")
        _ = try await fixture(control, "publish-commands")
        tap(app.buttons["Slash commands"], in: app)
        let status = app.buttons["/status"]
        XCTAssertTrue(status.waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["/approve"].exists)
        XCTAssertFalse(app.buttons["/deny"].exists)
        capture("26-commands", app: app)
        tap(status, in: app)
        XCTAssertEqual(editor.value as? String, "/status ", "Choosing from the catalog only updates the draft")
        XCTAssertFalse(app.staticTexts["turnState-queued"].exists)
        app.terminate()
        app.launchArguments = ["-appearance", "Dark"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))
        captureOverview(app, theme: "dark")
    }

    func testCategoryDirectoryAndComposer() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        try XCTSkipUnless(env["IOS_NOISE_TEST_CATEGORY"] != nil, "Requires the disposable category fixture")
        let control = try XCTUnwrap(env["IOS_NOISE_TEST_CATEGORY"].flatMap(URL.init(string:)))
        let app = XCUIApplication()
        app.launchArguments = ["-appearance", "Light"]
        app.launch()
        selectServer(app, address: try XCTUnwrap(env["IOS_NOISE_TEST_ADDRESS"]), pin: try XCTUnwrap(env["IOS_NOISE_TEST_PIN"]))
        enroll(app, owner: try XCTUnwrap(env["IOS_NOISE_TEST_OWNER"]), label: "Simulator Category")

        tap(app.buttons["General"], in: app)
        tap(app.buttons["Category file source"], in: app)
        let filename = "category-first-file.bin"
        saveBinary(app, filename: filename, screenshot: nil)
        openCategory("Project notes", in: app)
        checkCategoryViewport(app, theme: "light")

        let editor = app.textViews["messageEditor"]
        let start = app.buttons["Start thread"]
        let files = app.buttons["draftAttachments"]
        _ = try await fixture(control, "publish-commands")
        tap(app.buttons["Slash commands"], in: app)
        XCTAssertTrue(app.buttons["/status"].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["/approve"].exists)
        XCTAssertFalse(app.buttons["/deny"].exists)
        tap(app.buttons["/status"], in: app)
        XCTAssertEqual(editor.value as? String, "/status ")
        XCTAssertTrue(start.isEnabled, "Selecting a command must not send or open a thread")
        attachFile(filename, in: app)
        XCTAssertEqual(files.label, "Attached files: 1")

        openCategory("Planning", in: app)
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        XCTAssertFalse(start.isEnabled)
        XCTAssertFalse(files.exists)
        checkArchivedCategory(app)

        openCategory("Project notes", in: app)
        let directory = app.scrollViews["categoryDirectory"]
        let row = app.buttons["Project note 08"]
        for _ in 0..<5 where !row.isHittable { directory.swipeUp(velocity: .slow) }
        XCTAssertTrue(row.isHittable)
        let rowY = row.frame.minY
        tap(row, in: app)
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        XCTAssertEqual(editor.label, "Reply")
        XCTAssertFalse(app.buttons["Send reply"].isEnabled)
        XCTAssertFalse(start.exists)
        XCTAssertFalse(files.exists)
        tap(editor, in: app)
        editor.typeText("Leave this reply in its own thread.")
        tap(app.buttons["Dismiss keyboard"], in: app)
        tap(app.buttons["Back"], in: app)
        XCTAssertTrue(start.waitForExistence(timeout: 10))
        XCTAssertEqual(editor.value as? String, "/status ")
        XCTAssertEqual(files.label, "Attached files: 1")
        XCTAssertTrue(row.isHittable)
        XCTAssertEqual(row.frame.minY, rowY, accuracy: 8, "Back restores the category reading position")
        tap(editor, in: app)
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        editor.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.30)).tap()
        editor.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: "/status ".count))
        XCTAssertTrue((editor.value as? String ?? "").isEmpty, "The staged attachment is the only opening content")
        tap(app.buttons["Dismiss keyboard"], in: app)
        tap(start, in: app)
        XCTAssertTrue(app.buttons["Open \(filename)"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["turnState-queued"].exists)
        XCTAssertFalse(start.exists)
        XCTAssertTrue(app.buttons["Send reply"].exists)
        XCTAssertFalse(app.buttons["Send reply"].isEnabled)
        XCTAssertFalse(files.exists)
        capture("34-category-attachment-start", app: app)
        tap(app.buttons["Back"], in: app)
        XCTAssertTrue(start.waitForExistence(timeout: 10))
        XCTAssertFalse(start.isEnabled)
        XCTAssertFalse(files.exists)
        tap(row, in: app)
        XCTAssertTrue(app.buttons["Send reply"].waitForExistence(timeout: 10))
        XCTAssertEqual(editor.value as? String, "Leave this reply in its own thread.")
        checkThreadActions(app)

        app.terminate()
        app.launchArguments = ["-appearance", "Dark"]
        app.launch()
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))
        openCategory("Project notes", in: app)
        checkCategoryViewport(app, theme: "dark")
    }

    private func openCategory(_ title: String, in app: XCUIApplication) {
        tap(app.buttons["workspaceHome"], in: app)
        tap(app.buttons[title], in: app)
    }

    private func checkCategoryViewport(_ app: XCUIApplication, theme: String) {
        let directory = app.scrollViews["categoryDirectory"]
        let editor = app.textViews["messageEditor"]
        let start = app.buttons["Start thread"]
        XCTAssertTrue(start.waitForExistence(timeout: 10))
        XCTAssertTrue(directory.exists)
        XCTAssertEqual(editor.label, "First message")
        XCTAssertFalse(start.isEnabled)
        let initialEditor = editor.frame
        let initialStart = start.frame
        XCTAssertGreaterThanOrEqual(initialStart.height, 44)
        XCTAssertLessThanOrEqual(directory.frame.maxY, initialEditor.minY)
        XCTAssertTrue((6...62).contains(app.frame.maxY - initialStart.maxY), "Composer is at the bottom, clear of the safe area")
        let firstThread = app.buttons["Project note 18"]
        let chartThreadY = firstThread.frame.minY
        capture(theme == "light" ? "30-category-light" : "32-category-dark", app: app)

        tap(editor, in: app)
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        XCTAssertLessThan(firstThread.frame.minY, chartThreadY - 70, "The map leaves room for directory rows with the keyboard open")
        let draft = "Summarize the project notes.\nList the open questions."
        editor.typeText(draft)
        XCTAssertEqual(editor.value as? String, draft)
        XCTAssertTrue(start.isEnabled)
        let focusedStart = start.frame
        let focusedEditor = editor.frame
        XCTAssertLessThan(focusedStart.maxY, initialStart.maxY - 100)
        XCTAssertLessThanOrEqual(focusedStart.maxY, keyboard.frame.minY + 1)
        XCTAssertLessThanOrEqual(directory.frame.maxY, focusedEditor.minY)
        capture(theme == "light" ? "31-category-keyboard-light" : "33-category-keyboard-dark", app: app)

        let heading = directory.staticTexts["workspaceHeading"]
        XCTAssertEqual(heading.label, "Project notes")
        let initialHeading = heading.frame.minY
        directory.swipeUp(velocity: .slow)
        XCTAssertTrue(!heading.isHittable || heading.frame.minY < initialHeading - 40)
        XCTAssertTrue(keyboard.exists)
        XCTAssertEqual(start.frame, focusedStart)
        XCTAssertEqual(editor.frame, focusedEditor)
        tap(app.buttons["Dismiss keyboard"], in: app)
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5))
        let undockedEditor = editor.frame
        let oldest = app.buttons["Project note 01"]
        for _ in 0..<5 where !oldest.isHittable { directory.swipeUp(velocity: .fast) }
        XCTAssertTrue(oldest.isHittable, "The oldest row can scroll above the composer")
        XCTAssertTrue((oldest.value as? String)?.contains("Index ") == true)
        XCTAssertEqual(start.frame, initialStart)
        XCTAssertEqual(editor.frame, undockedEditor)
        XCTAssertEqual(editor.value as? String, draft)
    }

    private func checkArchivedCategory(_ app: XCUIApplication) {
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        editor.typeText("Planning remains separate.")
        tap(app.buttons["Dismiss keyboard"], in: app)
        tap(app.buttons["Manage category"], in: app)
        tap(app.buttons["Archive category"], in: app)
        XCTAssertTrue(app.staticTexts["Restore this category before starting a thread."].waitForExistence(timeout: 10))
        XCTAssertFalse(editor.exists)
        XCTAssertFalse(app.buttons["Start thread"].exists)
        let restore = app.buttons["Restore category"]
        if !restore.exists { tap(app.buttons["Manage category"], in: app) }
        tap(restore, in: app)
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        XCTAssertEqual(editor.value as? String, "Planning remains separate.")
    }

    private func checkThreadActions(_ app: XCUIApplication) {
        let manage = app.buttons["Manage thread"]
        tap(manage, in: app)
        tap(app.buttons["Move thread"], in: app)
        tap(app.buttons["Planning"], in: app)
        let breadcrumb = app.staticTexts["threadCategory"]
        let moved = XCTNSPredicateExpectation(predicate: NSPredicate(format: "label == %@", "PLANNING"), object: breadcrumb)
        XCTAssertEqual(XCTWaiter.wait(for: [moved], timeout: 10), .completed, "Move updates the category breadcrumb")
        tap(manage, in: app)
        tap(app.buttons["Archive thread"], in: app)
        XCTAssertTrue(app.staticTexts["Restore this thread and its category before sending a reply."].waitForExistence(timeout: 10))
        let editor = app.textViews["messageEditor"]
        XCTAssertFalse(editor.exists)
        tap(manage, in: app)
        tap(app.buttons["Restore thread"], in: app)
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        XCTAssertEqual(editor.value as? String, "Leave this reply in its own thread.")
    }

    private func findEarlierFinal(in app: XCUIApplication, timeline: XCUIElement, towardOlder: Bool = true) -> XCUIElement? {
        for _ in 0..<7 {
            if towardOlder { timeline.swipeDown(velocity: .slow) }
            else { timeline.swipeUp(velocity: .slow) }
            if let match = app.staticTexts.matching(identifier: "finalReply").allElementsBoundByIndex.first(where: {
                $0.label.hasPrefix("Earlier final") && $0.frame.minY > timeline.frame.minY + 20 &&
                    $0.frame.minY < timeline.frame.minY + 160 && $0.isHittable
            }) { return match }
        }
        return nil
    }

    private func final(_ prefix: String, in app: XCUIApplication) -> XCUIElement {
        app.staticTexts.matching(identifier: "finalReply")
            .matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch
    }

    private func assertAtEnd(_ reply: XCUIElement, timeline: XCUIElement, file: StaticString = #filePath, line: UInt = #line) {
        let atEnd = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in
            guard timeline.exists, reply.exists else { return false }
            let endGap = timeline.frame.maxY - reply.frame.maxY
            return (-8...36).contains(endGap) && reply.frame.maxY > timeline.frame.minY + 44
        }, object: nil)
        XCTAssertEqual(XCTWaiter.wait(for: [atEnd], timeout: 12), .completed,
                       "Expected the end of the message in the viewport (reply: \(reply.frame), timeline: \(timeline.frame))", file: file, line: line)
    }

    private func expectReadState(_ control: URL, earliest: Bool, specific: Bool) async throws {
        var actual: [String: Bool] = [:]
        let expected = ["earliest": earliest, "specific": specific, "initial": false]
        for _ in 0..<10 {
            actual = try JSONDecoder().decode([String: Bool].self, from: try await fixture(control, "read-state"))
            if actual == expected { break }
            try await Task.sleep(for: .milliseconds(400))
        }
        XCTAssertEqual(actual, expected, "Only replies seen in the timeline may get receipts")
    }

    private func captureOverview(_ app: XCUIApplication, theme: String) {
        tap(app.buttons["Workspace directory"], in: app)
        tap(app.buttons["General"], in: app)
        tap(app.buttons["Timeline overview"], in: app)
        let reply = final("Final via the fixture adapter.", in: app)
        XCTAssertTrue(reply.waitForExistence(timeout: 10))
        let timeline = app.scrollViews["threadTimeline"]
        XCTAssertLessThan(reply.frame.minY, timeline.frame.midY, "Short history starts below the header, not at the bottom")
        capture(theme == "light" ? "21-thread-light" : "23-thread-dark", app: app)
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        editor.typeText("Thanks for the update.\nI will review the next step.")
        XCTAssertEqual(editor.value as? String, "Thanks for the update.\nI will review the next step.")
        XCTAssertTrue(app.keyboards.firstMatch.exists)
        let send = app.buttons["Send reply"]
        XCTAssertTrue(send.isEnabled)
        XCTAssertLessThanOrEqual(send.frame.maxY, app.keyboards.firstMatch.frame.minY + 1)
        capture(theme == "light" ? "22-keyboard-light" : "24-keyboard-dark", app: app)
        tap(app.buttons["Dismiss keyboard"], in: app)
    }

    private func verifyEndpointScope(_ app: XCUIApplication, control: URL, address: String, alias: String, pin: String) async throws {
        tap(app.buttons["Settings"], in: app)
        tap(app.buttons["Change server"], in: app)
        selectServer(app, address: alias, pin: pin)
        XCTAssertTrue(app.secureTextFields["Owner token"].waitForExistence(timeout: 10))
        _ = try await fixture(control, "alias-request-scope")
        tap(app.buttons["Change server"], in: app)
        selectServer(app, address: address, pin: pin)
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))
        _ = try await fixture(control, "original-device")
    }

    private func recoverInterruptedSend(_ app: XCUIApplication, control: URL) async throws {
        tap(app.buttons["Inbox"], in: app)
        tap(app.buttons.containing(.staticText, identifier: "Received files").firstMatch, in: app)
        let draft = "Keep this exact ordinary draft after losing the send receipt"
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        editor.typeText(draft)
        tap(app.buttons["Dismiss keyboard"], in: app)
        _ = try await fixture(control, "arm")
        tap(app.buttons["Send reply"], in: app)
        XCTAssertTrue(app.staticTexts["Reconnect"].waitForExistence(timeout: 10))
        tap(app.buttons["Verify and reconnect"], in: app)
        XCTAssertTrue(app.buttons["Retry same send"].waitForExistence(timeout: 10))
        XCTAssertEqual(editor.value as? String, draft)
        _ = try await fixture(control, "original-device")
        _ = try await fixture(control, "no-replay")
        capture("11-draft-recovered", app: app)
        let retry = app.buttons["Retry same send"]
        tap(retry, in: app)
        XCTAssertTrue(retry.waitForNonExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["turnState-queued"].waitForExistence(timeout: 10))
        _ = try await fixture(control, "explicit-retry")
    }

    private func verifyRevokedSend(_ app: XCUIApplication, control: URL) async throws {
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        editor.typeText("This draft must never be queued after a peer revokes this device")
        tap(app.buttons["Dismiss keyboard"], in: app)
        _ = try await fixture(control, "revoke-before-send")
        tap(app.buttons["Send reply"], in: app)
        expectAuthorizationRejected(app)
        _ = try await fixture(control, "send-rejected")
    }

    private func verifyLiveRevocation(_ app: XCUIApplication, control: URL, owner: String) async throws {
        tap(app.buttons["Verify and reconnect"], in: app)
        enroll(app, owner: owner, label: "Simulator Media Revocation")
        tap(app.buttons["Settings"], in: app)
        verifyIdentityImages(app, agent: "Kite Fixture", customOwner: true)
        _ = try await fixture(control, "discarded-media")
        tap(app.buttons["Inbox"], in: app)
        tap(app.buttons.containing(.staticText, identifier: "Received files").firstMatch, in: app)
        tap(app.buttons["Open private-preview.png"], in: app)
        XCTAssertTrue(app.images["Image preview"].waitForExistence(timeout: 10))
        _ = try await fixture(control, "present-media")
        _ = try await fixture(control, "revoke-live-media")
        expectAuthorizationRejected(app)
        XCTAssertTrue(app.images["Image preview"].waitForNonExistence(timeout: 5))
        XCTAssertFalse(app.buttons["Save to Files"].exists)
        XCTAssertFalse(app.staticTexts["Mira Fixture"].exists)
        XCTAssertFalse(app.staticTexts["Kite Fixture"].exists)
        _ = try await fixture(control, "discarded-media")
        capture("12-live-revocation", app: app)
    }

    private func expectAuthorizationRejected(_ app: XCUIApplication) {
        XCTAssertTrue(app.staticTexts["Reconnect"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["workspaceMessage"].label.contains("no longer valid"), "Expected a typed authorization rejection, not a generic disconnect")
        XCTAssertFalse(app.buttons["Settings"].exists)
    }

    private func verifyColdRevocation(_ app: XCUIApplication, control: URL, owner: String) async throws {
        tap(app.buttons["Verify and reconnect"], in: app)
        enroll(app, owner: owner, label: "Simulator Cold Revocation")
        app.terminate() // The app cannot learn about this revocation or remove the stale credential yet.
        _ = try await fixture(control, "revoke-cold")
        app.launch()
        XCTAssertTrue(app.secureTextFields["Owner token"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["workspaceMessage"].label.contains("no longer valid"))
        XCTAssertFalse(app.buttons["Settings"].exists)
        capture("13-revoked-cold-sign-in", app: app)
        app.terminate()
        app.launch()
        XCTAssertTrue(app.secureTextFields["Owner token"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["workspaceMessage"].exists, "The rejected Keychain credential was removed")
    }

    private func verifyPinScope(_ app: XCUIApplication, control: URL, address: String, owner: String) async throws {
        enroll(app, owner: owner, label: "Simulator Pin Scope")
        tap(app.buttons["Settings"], in: app)
        tap(app.buttons["Change server"], in: app)
        let replacement = try JSONDecoder().decode(String.self, from: try await fixture(control, "rotate"))
        tap(app.buttons["Verify and connect"], in: app) // Existing pin must fail at the unchanged endpoint.
        XCTAssertTrue(app.staticTexts["Reconnect"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.secureTextFields["Owner token"].exists)
        tap(app.buttons["Change server"], in: app)
        _ = try await fixture(control, "reset-frames")
        selectServer(app, address: address, pin: replacement)
        XCTAssertTrue(app.secureTextFields["Owner token"].waitForExistence(timeout: 10))
        _ = try await fixture(control, "rotated-request-scope")
        capture("14-replacement-pin", app: app)
    }

    private func enroll(_ app: XCUIApplication, owner: String, label: String) {
        let token = app.secureTextFields["Owner token"]
        XCTAssertTrue(token.waitForExistence(timeout: 10))
        replace(app.textFields["Device name"], with: label)
        token.tap()
        token.typeText(owner)
        tap(app.buttons["Sign in"], in: app)
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))
    }

    private func selectServer(_ app: XCUIApplication, address: String, pin: String) {
        let field = app.textFields["serverAddress"]
        XCTAssertTrue(field.waitForExistence(timeout: 10))
        replace(field, with: address)
        let pinField = app.descendants(matching: .any)["serverPin"].firstMatch
        if pinField.value as? String != pin {
            let clear = app.buttons["Clear pin"]
            if clear.exists { tap(clear, in: app) }
            pinField.tap()
            pinField.typeText(pin)
            XCTAssertEqual(pinField.value as? String, pin)
        }
        let connect = app.buttons["Verify and connect"]
        let keyboard = app.keyboards.firstMatch
        if !connect.isHittable && keyboard.exists {
            // The keyboard's accessibility frame excludes its suggestions bar.
            let origin = app.coordinate(withNormalizedOffset: .zero)
            let y = keyboard.frame.minY - 80
            origin.withOffset(CGVector(dx: 10, dy: y)).press(forDuration: 0.05,
                thenDragTo: origin.withOffset(CGVector(dx: 10, dy: y - 180)))
        }
        tap(connect, in: app)
    }

    private func replace(_ field: XCUIElement, with value: String) {
        if field.value as? String == value { return }
        field.coordinate(withNormalizedOffset: CGVector(dx: 0.94, dy: 0.5)).tap()
        let old = field.value as? String
        let count = old == field.placeholderValue ? 0 : old?.count ?? 0
        field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: count) + value)
        XCTAssertEqual(field.value as? String, value)
    }

    private func fixture(_ endpoint: URL, _ action: String) async throws -> Data {
        var request = URLRequest(url: endpoint.appending(path: action), timeoutInterval: 15)
        request.httpMethod = "POST"
        let (bytes, response) = try await URLSession.shared.data(for: request)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200, String(decoding: bytes, as: UTF8.self))
        return bytes
    }

    private func saveBinary(_ app: XCUIApplication, filename: String = "ios-cross-client.bin", screenshot: String? = "06-system-save") {
        tap(app.buttons["Open \(filename)"], in: app)
        XCTAssertTrue(app.staticTexts[filename].waitForExistence(timeout: 10))
        tap(app.buttons["Save to Files"], in: app)
        let save = app.buttons["Save"].firstMatch
        XCTAssertTrue(save.waitForExistence(timeout: 10))
        if !save.isEnabled {
            tap(app.buttons["On My iPhone"].firstMatch, in: app)
        }
        if let screenshot { capture(screenshot, app: app) }
        tap(save, in: app)
        // The dedicated simulator may still hold this synthetic export from an earlier run.
        let replace = app.buttons["Replace"].firstMatch
        if replace.waitForExistence(timeout: 3) { tap(replace, in: app) }
        tap(app.buttons["Done"], in: app)
    }

    private func attachFile(_ filename: String, in app: XCUIApplication) {
        tap(app.buttons["Attach files"], in: app)
        let imported = app.staticTexts[filename].firstMatch
        XCTAssertTrue(imported.waitForExistence(timeout: 10))
        tap(imported, in: app)
        if app.buttons["Open"].firstMatch.waitForExistence(timeout: 2) { tap(app.buttons["Open"].firstMatch, in: app) }
        XCTAssertTrue(app.buttons["draftAttachments"].waitForExistence(timeout: 10))
    }

    private func sendReplyAndAttachment(_ app: XCUIApplication) {
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        editor.typeText("Queued from iPhone simulator")
        capture("10-typing", app: app)
        tap(app.buttons["Dismiss keyboard"], in: app)
        attachFile("ios-cross-client.bin", in: app)
        let attachments = app.buttons["draftAttachments"]
        XCTAssertEqual(attachments.label, "Attached files: 1")
        tap(editor, in: app)
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        tap(app.buttons["Send reply"], in: app)
        XCTAssertTrue(app.staticTexts["turnState-queued"].waitForExistence(timeout: 10))
        capture("07-queued-reply-with-file", app: app)
    }

    private func startThread(_ app: XCUIApplication) {
        tap(app.buttons["Workspace directory"], in: app)
        tap(app.buttons["General"], in: app)
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        editor.typeText("New iPhone simulator thread")
        XCTAssertTrue(app.keyboards.firstMatch.exists)
        tap(app.buttons["Start thread"], in: app)
        XCTAssertTrue(app.staticTexts["turnState-queued"].waitForExistence(timeout: 10))
        capture("09-new-thread", app: app)
    }

    private func verifyProfileEdits(_ app: XCUIApplication) {
        tap(app.buttons["Settings"], in: app)
        XCTAssertTrue(app.staticTexts["Settings"].waitForExistence(timeout: 10))
        let appearance = app.buttons["appearancePicker"]
        verifyIdentityImages(app, agent: "Kite Fixture", customOwner: true)
        capture("35-settings", app: app)
        tap(app.buttons["View owner avatar"], in: app)
        XCTAssertTrue(app.images["Image preview"].waitForExistence(timeout: 10))
        tap(app.buttons["Done"], in: app)
        tap(appearance, in: app)
        tap(app.buttons["Dark"], in: app)
        verifyIdentityImages(app, agent: "Kite Fixture", customOwner: true)
        capture("36-settings-dark", app: app)
        tap(appearance, in: app)
        tap(app.buttons["System"], in: app)
        tap(app.buttons["Clear owner avatar"], in: app)
        XCTAssertTrue(app.buttons["Clear owner avatar"].waitForNonExistence(timeout: 10))
        tap(app.buttons["Edit agent name"], in: app)
        replace(app.alerts.textFields["Name"], with: "Kite Renamed")
        tap(app.alerts.buttons["Save"], in: app)
        verifyIdentityImages(app, agent: "Kite Renamed", customOwner: false)
        capture("37-settings-avatar-fallback", app: app)
        tap(app.buttons["Inbox"], in: app)
        tap(app.buttons.containing(.staticText, identifier: "Received files").firstMatch, in: app)
        verifyIdentityImages(app, agent: "Kite Renamed", customOwner: false)
        capture("08-conversation-avatar-fallback", app: app)
    }

    private func verifyIdentityImages(_ app: XCUIApplication, agent: String, customOwner: Bool,
                                      file: StaticString = #filePath, line: UInt = #line) {
        let owner = app.staticTexts["Mira Fixture"].firstMatch
        let agent = app.staticTexts[agent].firstMatch
        XCTAssertTrue(owner.waitForExistence(timeout: 10), file: file, line: line)
        XCTAssertTrue(agent.waitForExistence(timeout: 10), file: file, line: line)
        let deadline = Date().addingTimeInterval(10)
        repeat {
            let screenshot = app.screenshot().image.cgImage
            let frame = app.frame
            if let screenshot,
               hasAvatarColor((248, 169, 109), beside: owner.frame, app: frame, screenshot: screenshot) == customOwner,
               hasAvatarColor((165, 155, 235), beside: agent.frame, app: frame, screenshot: screenshot) {
                return
            }
            Thread.sleep(forTimeInterval: 0.2)
        } while Date() < deadline
        XCTFail("Expected the distinct profile images (or cleared owner fallback) beside the two names", file: file, line: line)
    }

    private func hasAvatarColor(_ color: (Int, Int, Int), beside name: CGRect, app: CGRect, screenshot: CGImage) -> Bool {
        let area = CGRect(x: name.minX - 52, y: name.midY - 24, width: 42, height: 42).intersection(app)
        guard !area.isEmpty else { return false }
        let relative = area.offsetBy(dx: -app.minX, dy: -app.minY)
        let pixels = relative.applying(CGAffineTransform(scaleX: CGFloat(screenshot.width) / app.width,
                                                        y: CGFloat(screenshot.height) / app.height)).integral
        guard let crop = screenshot.cropping(to: pixels),
              let context = CGContext(data: nil, width: crop.width, height: crop.height, bitsPerComponent: 8,
                                      bytesPerRow: crop.width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let data = context.data?.assumingMemoryBound(to: UInt8.self) else { return false }
        context.draw(crop, in: CGRect(x: 0, y: 0, width: crop.width, height: crop.height))
        return stride(from: 0, to: crop.width * crop.height * 4, by: 4).lazy.filter {
            abs(Int(data[$0]) - color.0) < 16 && abs(Int(data[$0 + 1]) - color.1) < 16 && abs(Int(data[$0 + 2]) - color.2) < 16
        }.prefix(20).count == 20
    }

    private func capture(_ name: String, app: XCUIApplication) {
        let attachment = XCTAttachment(screenshot: app.screenshot())
        attachment.name = name
        attachment.lifetime = .keepAlways
        add(attachment)
    }

    private func tap(_ element: XCUIElement, in app: XCUIApplication, file: StaticString = #filePath, line: UInt = #line) {
        for index in 0..<7 {
            if element.exists && element.isHittable && element.isEnabled {
                element.tap()
                return
            }
            if index == 0 { _ = element.waitForExistence(timeout: 3) }
            if index > 1 { app.swipeUp(velocity: .slow) }
        }
        XCTAssertTrue(element.isHittable && element.isEnabled, "Control was not tappable: \(element)", file: file, line: line)
    }
}
