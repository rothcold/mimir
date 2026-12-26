import CoreFoundation
import CoreGraphics
import XCTest

@MainActor
final class IOSWorkspaceUITests: XCTestCase {
    func testMultiAgentHandoff() throws {
        continueAfterFailure = false
        let environment = ProcessInfo.processInfo.environment
        guard environment["IOS_MULTI_AGENT_TEST"] == "1" else { throw XCTSkip("Requires script/test-ios-multi") }
        let app = XCUIApplication()
        app.launch()
        selectServer(app, address: try XCTUnwrap(environment["IOS_NOISE_TEST_ADDRESS"]), pin: try XCTUnwrap(environment["IOS_NOISE_TEST_PIN"]))
        enroll(app, owner: try XCTUnwrap(environment["IOS_NOISE_TEST_OWNER"]), label: "MA Simulator")
        func button(_ part: String) -> XCUIElement {
            app.buttons.containing(NSPredicate(format: "label CONTAINS[c] %@", part)).firstMatch
        }
        let direct = button("@atlas")
        XCTAssertTrue(direct.waitForExistence(timeout: 12))
        capture("01-ma-directory", app: app)
        tap(direct, in: app)
        let editor = app.textViews["messageEditor"]
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        editor.tap()
        editor.typeText("Private figures stay here")
        tap(app.buttons["@ Mention"], in: app)
        capture("02-ma-mentions", app: app)
        tap(button("@brook"), in: app)
        XCTAssertTrue(app.buttons["@brook"].waitForExistence(timeout: 4))
        tap(app.buttons["Send reply"], in: app)
        let heading = app.staticTexts["Write a thread summary"]
        XCTAssertTrue(heading.waitForExistence(timeout: 12))
        capture("03-ma-handoff", app: app)
        let newCategory = app.switches["New category"].firstMatch
        newCategory.coordinate(withNormalizedOffset: CGVector(dx: 0.91, dy: 0.5)).tap()
        capture("03a-ma-category", app: app)
        // Fill the category before presenting the keyboard, while all three fields are visible.
        let category = app.textFields["Category name"]
        tap(category, in: app)
        category.typeText("Planning\n")
        let title = app.textFields["Thread title"]
        tap(title, in: app)
        title.typeText("Quarterly planning\n")
        let summary = app.descendants(matching: .any)["Summary"].firstMatch
        tap(summary, in: app)
        summary.typeText("Check the public milestones")
        // A filled text field loses its placeholder. Scroll the stable timeline, not the field.
        func reveal(_ control: XCUIElement) {
            let timeline = app.scrollViews["threadTimeline"].firstMatch
            for _ in 0..<3 {
                if control.exists && control.isHittable { return }
                let start = timeline.coordinate(withNormalizedOffset: CGVector(dx: 0.04, dy: 0.91))
                let end = timeline.coordinate(withNormalizedOffset: CGVector(dx: 0.04, dy: 0.12))
                start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .fast, thenHoldForDuration: 0)
            }
        }
        capture("03b-ma-summary", app: app)
        let create = app.buttons["Create thread"]
        reveal(create)
        capture("04-ma-review", app: app)
        tap(create, in: app)
        let thread = app.staticTexts.matching(NSPredicate(format: "identifier == %@ AND label == %@", "threadHeading", "Quarterly planning")).firstMatch
        XCTAssertTrue(thread.waitForExistence(timeout: 12))
        XCTAssertTrue(app.staticTexts["The public milestones are ready."].waitForExistence(timeout: 24))
        XCTAssertFalse(app.staticTexts["Private figures stay here"].exists)
        capture("05-ma-reply", app: app)
        tap(app.buttons["Inbox"], in: app)
        XCTAssertTrue(button("Quarterly planning").waitForExistence(timeout: 10))
        capture("06-ma-inbox", app: app)
    }

    func testMultiAgentWorkspaceFlows() throws {
        continueAfterFailure = false
        let environment = ProcessInfo.processInfo.environment
        guard environment["IOS_MULTI_AGENT_TEST"] == "1" else { throw XCTSkip("Requires script/test-ios-multi") }
        let app = XCUIApplication()
        app.launch()
        selectServer(app, address: try XCTUnwrap(environment["IOS_NOISE_TEST_ADDRESS"]), pin: try XCTUnwrap(environment["IOS_NOISE_TEST_PIN"]))
        enroll(app, owner: try XCTUnwrap(environment["IOS_NOISE_TEST_OWNER"]), label: "MA Dark Simulator")
        func button(_ part: String) -> XCUIElement {
            app.buttons.containing(NSPredicate(format: "label CONTAINS[c] %@", part)).firstMatch
        }
        func tapHittable(_ label: String) {
            let query = app.buttons.matching(NSPredicate(format: "label == %@", label))
            XCTAssertTrue(waitUntil { query.allElementsBoundByIndex.contains(where: \.isHittable) }, "Expected hittable button \(label)")
            if let target = query.allElementsBoundByIndex.last(where: \.isHittable) {
                target.tap()
            }
        }
        func tapHittableContaining(_ part: String) {
            let query = app.buttons.containing(NSPredicate(format: "label CONTAINS[c] %@", part))
            XCTAssertTrue(waitUntil { query.allElementsBoundByIndex.contains(where: \.isHittable) }, "Expected hittable button containing \(part)")
            if let target = query.allElementsBoundByIndex.last(where: \.isHittable) {
                target.tap()
            }
        }

        // MA02 / MA03 / MA35: Agents directory, detail, capabilities, and bio refresh.
        XCTAssertTrue(app.buttons["Agents"].firstMatch.waitForExistence(timeout: 12))
        tap(app.buttons["Agents"].firstMatch, in: app)
        XCTAssertTrue(app.staticTexts["Agents"].waitForExistence(timeout: 8))
        capture("10-ma-agents-dark", app: app)
        tap(button("Atlas"), in: app)
        XCTAssertTrue(app.staticTexts["CAPABILITIES"].waitForExistence(timeout: 8))
        if app.buttons["Refresh bio"].exists {
            tap(app.buttons["Refresh bio"], in: app)
            XCTAssertTrue(app.staticTexts["Bio refresh requested."].waitForExistence(timeout: 10))
        }
        capture("11-ma-agent-detail-dark", app: app)
        tapHittable("Done")
        tapHittable("Done")

        // MA05: Settings default agent preference note.
        tap(app.buttons["Settings"], in: app)
        jumpToSection("04 / Connect agent", in: app)
        XCTAssertTrue(app.staticTexts["Preselects a participant for new threads only."].waitForExistence(timeout: 10))
        capture("12-ma-settings-dark", app: app)

        // MA06 / MA17 / MA26: Category multi-agent thread + mention-only interception.
        tap(app.buttons["Workspace directory"], in: app)
        tap(button("General"), in: app)
        let editor = app.textViews["messageEditor"]
        XCTAssertTrue(editor.waitForExistence(timeout: 10))
        tap(app.buttons["0 agents"], in: app)
        tap(button("@atlas"), in: app)
        tap(button("@brook"), in: app)
        tapHittable("Done")
        tap(editor, in: app)
        editor.typeText("Check architecture")
        tap(app.buttons["Start thread"], in: app)
        XCTAssertTrue(app.staticTexts["Mention an agent or use @all to send."].waitForExistence(timeout: 8))
        XCTAssertEqual(editor.value as? String, "Check architecture")
        capture("13-ma-mention-only-dark", app: app)

        // MA07 / MA08 / MA08b: Targeted mention -> live work bar + approval -> reply.
        tap(button("@atlas"), in: app)
        XCTAssertTrue(app.buttons["@atlas"].waitForExistence(timeout: 6))
        tap(app.buttons["Start thread"], in: app)
        let workSummary = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "1 working · 1 approval")).firstMatch
        XCTAssertTrue(workSummary.waitForExistence(timeout: 24))
        tap(workSummary, in: app)
        let allowOnce = app.buttons["Allow once"]
        XCTAssertTrue(allowOnce.waitForExistence(timeout: 8))
        capture("14-ma-workbar-approval-dark", app: app)
        tap(allowOnce, in: app)
        XCTAssertTrue(app.staticTexts["Approved and completed."].waitForExistence(timeout: 24))
        capture("15-ma-reply-dark", app: app)

        // MA18 / MA19 / MA27: Grouped slash commands without sending.
        tap(app.buttons["Slash commands"], in: app)
        let modelCmd = button("/model")
        XCTAssertTrue(modelCmd.waitForExistence(timeout: 8))
        XCTAssertTrue(app.staticTexts["Selecting a command only fills your draft."].exists)
        capture("16-ma-commands-dark", app: app)
        tap(modelCmd, in: app)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "will run this command.")).firstMatch.waitForExistence(timeout: 6))
        if app.buttons["Clear recipients"].exists { tap(app.buttons["Clear recipients"], in: app) }

        // MA15 / MA24 / MA36 / MA36b: Remove members down to zero-member read-only thread.
        tap(app.buttons["Manage thread"], in: app)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "IN THIS THREAD")).firstMatch.waitForExistence(timeout: 8))
        capture("17-ma-members-dark", app: app)
        tapHittableContaining("Brook")
        let removeFromThread = app.buttons["Remove from thread"]
        XCTAssertTrue(removeFromThread.waitForExistence(timeout: 8))
        XCTAssertTrue(waitUntil { removeFromThread.isEnabled })
        tap(removeFromThread, in: app)
        tapHittable("Remove")

        tap(app.buttons["Manage thread"], in: app)
        tapHittableContaining("Atlas")
        XCTAssertTrue(app.staticTexts["Removing the last active agent makes this thread read-only until you add someone."].waitForExistence(timeout: 8))
        XCTAssertTrue(waitUntil { removeFromThread.isEnabled })
        tap(removeFromThread, in: app)
        tapHittable("Remove")
        XCTAssertTrue(app.staticTexts["Read-only thread. Add an active agent to reply."].waitForExistence(timeout: 12))
        XCTAssertTrue(app.buttons["Add agent"].exists)
        capture("18-ma-readonly-thread-dark", app: app)
    }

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
        XCTAssertTrue(app.staticTexts["ownerMessageTime"].exists)
        XCTAssertTrue(app.staticTexts["agentMessageTime"].exists)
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
        captureGroupedInbox(app, theme: "light")
        tap(app.buttons["Workspace directory"], in: app)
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
        try await expectReadState(control, earliest: true, specific: nil)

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
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Growing final")).firstMatch.waitForExistence(timeout: 10))
        _ = try await fixture(control, "late-inbox-final")
        let preview = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Specific Inbox destination")).firstMatch
        XCTAssertTrue(preview.waitForExistence(timeout: 12), "A foreground poll replaces the group's preview")
        try await expectReadState(control, earliest: true, specific: true)
        tap(preview, in: app)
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

        tap(app.buttons["First unread"], in: app)
        let first = final("Earliest final stays unread", in: app)
        XCTAssertTrue(first.isHittable, "First unread jumps to the earliest reply, not the most recent notification")
        let firstMarker = app.staticTexts.matching(identifier: "unreadReply").firstMatch
        XCTAssertTrue(firstMarker.isHittable)
        XCTAssertGreaterThanOrEqual(firstMarker.frame.minY, timeline.frame.minY)
        XCTAssertLessThan(firstMarker.frame.midY, first.frame.midY, "The first reply's badge is visible above its body")
        try await expectReadState(control, earliest: false, specific: false)
        XCTAssertTrue(app.buttons["First unread"].isHittable)
        capture("27-first-unread-after-receipt", app: app)

        swipeBackFromLeftEdge(in: app)
        XCTAssertTrue(app.staticTexts["Inbox"].waitForExistence(timeout: 10), "Back returns to the opening Inbox")
        XCTAssertFalse(app.staticTexts["threadHeading"].exists)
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
        captureGroupedInbox(app, theme: "dark")
        captureOverview(app, theme: "dark")
    }

    func testCategoryDirectoryAndComposer() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        try XCTSkipUnless(env["IOS_NOISE_TEST_CATEGORY"] != nil, "Requires the disposable category fixture")
        let control = try XCTUnwrap(env["IOS_NOISE_TEST_CATEGORY"].flatMap(URL.init(string:)))
        let app = XCUIApplication()
        app.launchArguments = ["-appearance", "Light"]
        app.launchEnvironment["ROTHCOLD_TEST_PRIVACY_PHASE"] = "1"
        app.launch()
        selectServer(app, address: try XCTUnwrap(env["IOS_NOISE_TEST_ADDRESS"]), pin: try XCTUnwrap(env["IOS_NOISE_TEST_PIN"]))
        enroll(app, owner: try XCTUnwrap(env["IOS_NOISE_TEST_OWNER"]), label: "Simulator Category")

        XCTContext.runActivity(named: "Workspace navigation on synthetic category and thread") { _ in
            checkWorkspaceBackMotion(in: app)
        }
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
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        swipeBackFromLeftEdge(in: app)
        XCTAssertTrue(keyboard.exists, "An edge pan while editing must not leave the thread")
        tap(app.buttons["Dismiss keyboard"], in: app)
        XCTAssertTrue(keyboard.waitForNonExistence(timeout: 5))

        checkCategoryEdgeBack(in: app, row: row, rowY: rowY)
        tap(app.buttons["Project notes"], in: app)
        XCTAssertTrue(start.waitForExistence(timeout: 10))
        XCTAssertEqual(editor.value as? String, "/status ")
        XCTAssertEqual(files.label, "Attached files: 1")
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

    func testHostedOfficialAccountIntegrationHistoryAndPasswordChange() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        try XCTSkipUnless(env["IOS_HOSTED_TEST_CONTROL"] != nil, "Requires the disposable hosted fixture")
        let control = try XCTUnwrap(env["IOS_HOSTED_TEST_CONTROL"].flatMap(URL.init(string:)))
        let username = try XCTUnwrap(env["IOS_HOSTED_TEST_USERNAME"])
        let password = try XCTUnwrap(env["IOS_HOSTED_TEST_PASSWORD"])
        let newPassword = try XCTUnwrap(env["IOS_HOSTED_TEST_NEW_PASSWORD"])
        let finalPassword = try XCTUnwrap(env["IOS_HOSTED_TEST_FINAL_PASSWORD"])
        let peerID = try XCTUnwrap(env["IOS_HOSTED_TEST_PEER"])
        let seeded = try await fixture(control, "seed/48/timed-first")
        let chat = try XCTUnwrap(JSONDecoder().decode([String: String].self, from: seeded)["chat"])
        let app = XCUIApplication()
        for key in ["ROTHCOLD_IOS_TEST_OFFICIAL_ENDPOINT", "ROTHCOLD_IOS_TEST_OFFICIAL_PIN"] {
            app.launchEnvironment[key] = try XCTUnwrap(env[key])
        }
        app.launch()
        let account = app.textFields["accountUsername"]
        XCTAssertTrue(account.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Noise server identity verified."].exists)
        XCTAssertFalse(app.textFields["serverAddress"].exists)
        XCTAssertFalse(app.textViews["serverPin"].exists)
        XCTAssertFalse(app.textFields["serverPin"].exists)
        XCTAssertFalse(app.secureTextFields["Owner token"].exists)
        XCTAssertTrue(app.buttons["Use self-hosted server"].exists)
        capture("40-hosted-signin-light", app: app)

        // Trimming the fixture password must fail; using exactly the original bytes must work.
        hostedSignIn(app, username: username, password: password.trimmingCharacters(in: .whitespacesAndNewlines))
        assertHostedMessage("Sign-in denied", in: app)
        hostedSignIn(app, username: username, password: password)
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))
        let signedIn = try await hostedStats(control)
        app.terminate()
        app.launch()
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10), "Restore the official device from Keychain")
        let restored = try await hostedStats(control)
        XCTAssertEqual(restored["password_logins"], signedIn["password_logins"])
        XCTAssertEqual(restored["owner_logins"], 0)

        try await hostedAgentPairing(app, control: control)
        try await hostedHistory(app, control: control, chat: chat)
        try await hostedPasswordChanges(app, control: control, peerID: peerID, username: username,
                                        password: password, newPassword: newPassword, finalPassword: finalPassword)
    }

    private func checkWorkspaceBackMotion(in app: XCUIApplication) {
        let topBarHome = app.buttons["workspaceHome"]
        let homeFrame = topBarHome.frame
        let search = app.textFields["directorySearch"]
        let general = app.buttons["General"]
        let categoryBack = app.buttons["categoryBack"]
        let row = app.buttons["Category file source"]
        let heading = app.staticTexts["threadHeading"]
        let editor = app.textViews["messageEditor"]

        tap(general, in: app)
        XCTAssertTrue(categoryBack.waitForExistence(timeout: 5))
        XCTAssertFalse(search.exists, "The underlying directory must not be accessible")
        tap(categoryBack, in: app)
        XCTAssertTrue(search.waitForExistence(timeout: 5))
        XCTAssertEqual(topBarHome.frame, homeFrame)

        tap(general, in: app)
        tap(row, in: app)
        XCTAssertTrue(heading.waitForExistence(timeout: 5))
        let rest = heading.frame
        edgeBackDrag(in: app, byX: 42, hold: 0.22)
        XCTAssertEqual(heading.frame, rest, "A short edge drag settles at the same position without leaving")
        XCTAssertFalse(row.exists, "A cancelled preview must not expose the previous pane to accessibility")
        XCTAssertEqual(app.textViews.matching(identifier: "messageEditor").count, 1)
        XCTAssertEqual(topBarHome.frame, homeFrame)

        tap(app.buttons["Back"], in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 5), "Button Back reveals the opening category")
        XCTAssertFalse(heading.exists)
        XCTAssertEqual(editor.label, "First message")
        tap(row, in: app)
        swipeBackFromLeftEdge(in: app)
        XCTAssertTrue(row.waitForExistence(timeout: 5), "Edge Back reveals the same category as the button")
        XCTAssertFalse(heading.exists)
        XCTAssertEqual(topBarHome.frame, homeFrame)
        tap(row, in: app)
    }

    private func checkCategoryEdgeBack(in app: XCUIApplication, row: XCUIElement, rowY: CGFloat) {
        let heading = app.staticTexts["threadHeading"]
        edgeBackDrag(in: app, fromX: 100, byX: 180)
        XCTAssertEqual(heading.label, "Project note 08", "A center swipe is not Back")
        edgeBackDrag(in: app, byX: 24)
        XCTAssertEqual(heading.label, "Project note 08", "A short edge drag is not Back")

        tap(app.buttons["Manage thread"], in: app)
        let done = app.buttons["Done"]
        XCTAssertTrue(done.waitForExistence(timeout: 5))
        swipeBackFromLeftEdge(in: app)
        if done.isHittable { tap(done, in: app) }
        XCTAssertTrue(done.waitForNonExistence(timeout: 5))
        XCTAssertEqual(heading.label, "Project note 08", "A sheet must block Back even from the dimmed area")
        swipeBackFromLeftEdge(in: app)
        let start = app.buttons["Start thread"]
        let editor = app.textViews["messageEditor"]
        let files = app.buttons["draftAttachments"]
        XCTAssertTrue(start.waitForExistence(timeout: 10), "Back returns to the opening category")
        XCTAssertEqual(editor.value as? String, "/status ")
        XCTAssertEqual(files.label, "Attached files: 1")
        XCTAssertTrue(row.isHittable)
        XCTAssertEqual(row.frame.minY, rowY, accuracy: 8, "Back restores the category reading position")

        edgeBackDrag(in: app, byX: 0, byY: 145)
        XCTAssertTrue(start.exists, "A vertical pan from the edge must stay in the category")
        XCTAssertGreaterThan(row.frame.minY, rowY + 35, "The vertical edge pan still scrolls the category")
        swipeBackFromLeftEdge(in: app)
        let search = app.textFields["directorySearch"]
        XCTAssertTrue(search.waitForExistence(timeout: 10), "Back from a category opens the directory")
        let rootFrame = search.frame
        swipeBackFromLeftEdge(in: app)
        XCTAssertTrue(search.isHittable, "The root directory has no Back gesture")
        XCTAssertEqual(search.frame, rootFrame, "An edge drag at root does not shift content")
    }

    private func swipeBackFromLeftEdge(in app: XCUIApplication) {
        edgeBackDrag(in: app, byX: 185)
    }

    private func edgeBackDrag(in app: XCUIApplication, fromX: CGFloat = 2, byX: CGFloat, byY: CGFloat = 0,
                              hold: TimeInterval = 0) {
        let left = app.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0.37))
        let start = left.withOffset(CGVector(dx: fromX, dy: 0))
        let end = left.withOffset(CGVector(dx: fromX + byX, dy: byY))
        start.press(forDuration: 0.05, thenDragTo: end, withVelocity: .slow, thenHoldForDuration: hold)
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
        let privateCategory = app.buttons["Planning"]
        XCTAssertTrue(privateCategory.waitForExistence(timeout: 5))
        XCTAssertTrue(privateCategory.isHittable, "The fixture category is exposed in the active Move sheet")
        let center = CFNotificationCenterGetDarwinNotifyCenter()
        let toggle = CFNotificationName("org.rothcold.agent.ios.test.togglePrivacy" as CFString)
        CFNotificationCenterPostNotification(center, toggle, nil, nil, true)
        XCTAssertTrue(privateCategory.waitForNonExistence(timeout: 5), "The inactive Move sheet must hide private category names")
        CFNotificationCenterPostNotification(center, toggle, nil, nil, true)
        XCTAssertTrue(privateCategory.waitForExistence(timeout: 5), "The same Move sheet is visible again when active")
        tap(privateCategory, in: app)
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

    private func expectReadState(_ control: URL, earliest: Bool, specific: Bool?) async throws {
        var actual: [String: Bool] = [:]
        var expected = ["earliest": earliest, "initial": false]
        expected["specific"] = specific
        for _ in 0..<10 {
            actual = try JSONDecoder().decode([String: Bool].self, from: try await fixture(control, "read-state"))
            if actual == expected { break }
            try await Task.sleep(for: .milliseconds(400))
        }
        XCTAssertEqual(actual, expected, "Only replies seen in the timeline may get receipts")
    }

    private func captureGroupedInbox(_ app: XCUIApplication, theme: String) {
        tap(app.buttons["Inbox"], in: app)
        XCTAssertTrue(app.staticTexts["LATEST BY THREAD"].waitForExistence(timeout: 10))
        let reading = app.staticTexts.matching(identifier: "Timeline reading")
        XCTAssertTrue(reading.firstMatch.waitForExistence(timeout: 10))
        XCTAssertEqual(reading.count, 1)
        XCTAssertLessThan(reading.firstMatch.frame.minY, app.staticTexts["Timeline overview"].frame.minY)
        XCTAssertLessThan(app.staticTexts["Timeline overview"].frame.minY, app.staticTexts["Release notes"].frame.minY)
        XCTAssertEqual(app.staticTexts.matching(identifier: "General").count, 3)
        XCTAssertTrue(app.staticTexts.matching(identifier: "Read").firstMatch.exists)
        if theme == "light" {
            XCTAssertTrue(app.staticTexts["9 unread"].exists)
            XCTAssertTrue(app.staticTexts["1 unread"].exists)
            XCTAssertFalse(app.staticTexts["Earliest final stays unread off-screen."].exists)
        }
        let preview = theme == "light" ? "Initial long final" : "Later Inbox fixture final."
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", preview)).firstMatch.exists)
        capture("28-grouped-inbox-\(theme)", app: app)
    }

    private func captureOverview(_ app: XCUIApplication, theme: String) {
        tap(app.buttons["Workspace directory"], in: app)
        tap(app.buttons["General"], in: app)
        tap(app.buttons["Timeline overview"], in: app)
        let reply = final("Final via the fixture adapter.", in: app)
        XCTAssertTrue(reply.waitForExistence(timeout: 10))
        let timeline = app.scrollViews["threadTimeline"]
        XCTAssertLessThan(reply.frame.minY, timeline.frame.midY, "Short history starts below the header, not at the bottom")
        let unread = theme == "light" // the visible reply was read before the second visit
        XCTAssertEqual(app.staticTexts["unreadReply"].exists, unread)
        XCTAssertEqual(app.buttons["First unread"].exists, unread)
        capture(theme == "light" ? "21-thread-light" : "23-thread-dark", app: app)
        XCTAssertTrue(app.staticTexts["ownerMessageTime"].exists)
        XCTAssertTrue(app.staticTexts["agentMessageTime"].exists)
        tap(app.buttons["Activity (1)"], in: app)
        XCTAssertTrue(app.staticTexts["activityTime"].waitForExistence(timeout: 5))
        tap(app.buttons[unread ? "First unread" : "Activity (1)"], in: app)
        XCTAssertTrue(app.staticTexts["activityTime"].waitForNonExistence(timeout: 5))
        XCTAssertTrue(reply.isHittable)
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
        let offline = app.staticTexts["Offline. Reconnecting automatically…"]
        XCTAssertTrue(offline.waitForExistence(timeout: 10))
        XCTAssertTrue(editor.exists)
        _ = try await fixture(control, "online")
        XCTAssertTrue(offline.waitForNonExistence(timeout: 15))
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
        if !connect.isHittable && keyboard.exists { scrollAboveKeyboard(in: app) }
        tap(connect, in: app)
    }

    private func scrollAboveKeyboard(in app: XCUIApplication) {
        let keyboard = app.keyboards.firstMatch
        guard keyboard.exists else { return }
        // The keyboard’s accessibility frame excludes its suggestions bar.
        let origin = app.coordinate(withNormalizedOffset: .zero)
        let startY = keyboard.frame.minY - app.frame.minY - 80
        origin.withOffset(CGVector(dx: 10, dy: startY)).press(forDuration: 0.05,
            thenDragTo: origin.withOffset(CGVector(dx: 10, dy: startY - 180)))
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
        XCTAssertTrue(app.staticTexts["01 / Connection"].exists)
        XCTAssertTrue(app.staticTexts["02 / Appearance"].exists)
        tap(app.buttons["Settings sections"], in: app)
        XCTAssertFalse(app.buttons["04 / Connect agent"].exists)
        XCTAssertTrue(app.buttons["07 / Device sessions"].exists)
        tap(app.buttons["03 / Profile"], in: app)
        verifyIdentityImages(app, agent: "Kite Fixture", customOwner: true)
        jumpToSection("01 / Connection", in: app)
        app.swipeDown(velocity: .fast)
        capture("35-settings", app: app)
        tap(app.buttons["View owner avatar"], in: app)
        XCTAssertTrue(app.images["Image preview"].waitForExistence(timeout: 10))
        tap(app.buttons["Done"], in: app)
        jumpToSection("02 / Appearance", in: app)
        tap(appearance, in: app)
        capture("38-appearance-options", app: app)
        tap(app.buttons["Dark"], in: app)
        jumpToSection("03 / Profile", in: app)
        verifyIdentityImages(app, agent: "Kite Fixture", customOwner: true)
        jumpToSection("01 / Connection", in: app)
        app.swipeDown(velocity: .fast)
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

    private func jumpToSection(_ title: String, in app: XCUIApplication) {
        let index = app.buttons["Settings sections"]
        for _ in 0..<8 where !index.isHittable { app.swipeDown(velocity: .fast) }
        tap(index, in: app)
        tap(app.buttons[title], in: app)
        XCTAssertTrue(app.staticTexts[title].isHittable)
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
        let screenshot = app.screenshot()
        if ProcessInfo.processInfo.environment["IOS_MULTI_AGENT_TEST"] == "1" {
            let file = URL.documentsDirectory.appending(path: name + ".png")
            XCTAssertNoThrow(try screenshot.pngRepresentation.write(to: file))
        }
        let attachment = XCTAttachment(screenshot: screenshot)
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
private extension IOSWorkspaceUITests {
    func hostedSignIn(_ app: XCUIApplication, username: String, password: String) {
        let account = app.textFields["accountUsername"]
        XCTAssertTrue(account.waitForExistence(timeout: 10))
        replace(account, with: username)
        let field = app.secureTextFields["accountPassword"]
        assertPasswordCleared(field)
        tap(field, in: app)
        field.typeText(password)
        tapHostedFormControl(app.buttons["Sign in"], in: app)
    }
    func assertHostedMessage(_ prefix: String, in app: XCUIApplication) {
        XCTAssertTrue(app.staticTexts.matching(identifier: "workspaceMessage")
            .matching(NSPredicate(format: "label BEGINSWITH %@", prefix)).firstMatch.waitForExistence(timeout: 10))
        XCTAssertTrue(app.textFields["accountUsername"].exists)
        XCTAssertFalse(app.buttons["Settings"].exists)
        assertPasswordCleared(app.secureTextFields["accountPassword"])
    }
    func assertPasswordCleared(_ field: XCUIElement) {
        XCTAssertTrue(field.exists)
        let value = field.value as? String
        XCTAssertTrue(value == nil || value == "" || value == field.placeholderValue, "Password field was not cleared")
    }
    func hostedStats(_ control: URL) async throws -> [String: Int] {
        let (bytes, response) = try await URLSession.shared.data(from: control.appending(path: "stats"))
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        return try JSONDecoder().decode([String: Int].self, from: bytes)
    }
    func hostedAgentPairing(_ app: XCUIApplication, control: URL) async throws {
        tap(app.buttons["Settings"], in: app)
        jumpToSection("04 / Connect agent", in: app)
        let connect = app.buttons["Connect Hermes"]
        XCTAssertTrue(connect.waitForExistence(timeout: 10))
        tap(connect, in: app)
        let command = app.staticTexts["hermesConnectCommand"]
        XCTAssertTrue(command.waitForExistence(timeout: 5))
        XCTAssertEqual(command.label, "/mimir-connect")
        let code = app.textFields["hermesConnectionCode"]
        tap(code, in: app)
        code.typeText("abcd\n")
        XCTAssertTrue(app.staticTexts["pairingCodeError"].waitForExistence(timeout: 5))
        _ = try await fixture(control, "pair-code/QRST-6789/fixture-host")
        tap(code, in: app)
        code.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: 4) + "qrst6789\n")
        let allow = app.buttons["Allow connection"]
        XCTAssertTrue(allow.waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts.containing(NSPredicate(format: "label CONTAINS %@", "Hermes · fixture-host")).firstMatch.exists)
        tap(allow, in: app)
        XCTAssertTrue(app.buttons["Cancel pairing"].waitForExistence(timeout: 10))
        _ = try await fixture(control, "pair-activate")
        XCTAssertTrue(app.buttons["Send your first task"].waitForExistence(timeout: 15))
        tap(app.buttons["Manage agent connection"], in: app)
        XCTAssertTrue(app.staticTexts["agentPresence"].waitForExistence(timeout: 10))
        tap(app.buttons["Done"], in: app)
        _ = try await fixture(control, "contact")
        let connected = app.staticTexts.matching(NSPredicate(format: "identifier == %@ AND label == %@", "agentPresence", "Connected"))
        XCTAssertTrue(connected.firstMatch.waitForExistence(timeout: 15), "Settings polls the agent connection without manual refresh")
        capture("41-hosted-settings-light", app: app)
        setHostedAppearance("Dark", in: app)
        jumpToSection("04 / Connect agent", in: app)
        capture("42-hosted-settings-dark", app: app)
        tap(app.buttons["Disconnect"], in: app)
        XCTAssertTrue(app.buttons["Keep agent"].waitForExistence(timeout: 5))
        tap(app.buttons["Keep agent"], in: app)
        XCTAssertFalse(app.buttons["Confirm disconnect"].exists)
        tap(app.buttons["Disconnect"], in: app)
        tap(app.buttons["Confirm disconnect"], in: app)
        XCTAssertTrue(app.staticTexts["agentConnectionNotice"].waitForExistence(timeout: 10))
        XCTAssertEqual(app.staticTexts["agentConnectionNotice"].label, "Agent disconnected.")
        XCTAssertTrue(app.buttons["Connect Hermes"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.buttons["Workspace directory"].exists)
    }
    func setHostedAppearance(_ theme: String, in app: XCUIApplication) {
        jumpToSection("02 / Appearance", in: app)
        tap(app.buttons["appearancePicker"], in: app)
        tap(app.buttons[theme], in: app)
        XCTAssertTrue(waitUntil { app.buttons["appearancePicker"].value as? String == theme })
    }
    func openHostedThread(_ app: XCUIApplication) {
        tap(app.buttons["Workspace directory"], in: app)
        tap(app.buttons["General"], in: app)
        tap(app.buttons["Fixture 48"], in: app)
    }
    func hostedHistory(_ app: XCUIApplication, control: URL, chat: String) async throws {
        let first = "00000000-0000-4000-a000-00000000bb81" // Fixture turn 48_001.
        let cachedTarget = "00000000-0000-4000-a000-00000000bba8" // Fixture turn 48_040.
        _ = try await fixture(control, "activity/\(chat)/\(first)")
        _ = try await fixture(control, "unknown/\(chat)/\(cachedTarget)")
        let beforeCold = try await hostedStats(control)
        openHostedThread(app)
        let timeline = app.scrollViews["threadTimeline"]
        let newest = final("Reply 48", in: app)
        let loadEarlier = app.buttons["loadEarlierHistory"]
        assertAtEnd(newest, timeline: timeline)
        XCTAssertFalse(app.staticTexts["Turn 1"].exists)
        XCTAssertTrue(loadEarlier.exists)
        let ownerTime = app.staticTexts.matching(identifier: "ownerMessageTime")
        let coldViewport = timeline.frame
        XCTAssertTrue(ownerTime.allElementsBoundByIndex.reversed().contains { coldViewport.contains($0.frame.origin) })
        let cold = try await hostedStats(control)
        XCTAssertEqual(cold["turn_updates"], beforeCold["turn_updates"])
        XCTAssertEqual(cold["latest_history"], (beforeCold["latest_history"] ?? 0) + 1)
        capture("44-hosted-history-dark", app: app)

        tap(app.buttons["Settings"], in: app)
        setHostedAppearance("Light", in: app)
        openHostedThread(app)
        assertAtEnd(newest, timeline: timeline)
        capture("43-hosted-history-light", app: app)

        try await checkCachedInboxReply(app, control: control, chat: chat, target: cachedTarget, timeline: timeline)
        openHostedThread(app)
        assertAtEnd(newest, timeline: timeline)
        scrollToEarlierButton(loadEarlier, in: timeline)
        let anchorTurn = app.staticTexts["Turn 29"]
        XCTAssertTrue(timeline.frame.contains(anchorTurn.frame.origin), "The first turn of the original window is visible")
        let beforeY = anchorTurn.frame.minY
        loadEarlier.tap()
        XCTAssertTrue(app.staticTexts["Turn 28"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Turn 1"].exists)
        _ = waitUntil { abs(anchorTurn.frame.minY - beforeY) <= 8 }
        XCTAssertEqual(anchorTurn.frame.minY, beforeY, accuracy: 8, "Earlier-page prepends preserve the reading offset")
        XCTAssertFalse(timeline.frame.contains(newest.frame.origin))
        XCTAssertFalse(timeline.frame.contains(app.staticTexts["Turn 9"].frame.origin))

        _ = try await fixture(control, "final/\(chat)/\(first)")
        tap(app.buttons["Manage thread"], in: app)
        tap(app.buttons["Refresh conversation"], in: app)
        XCTAssertTrue(loadEarlier.waitForExistence(timeout: 10))
        XCTAssertFalse(app.staticTexts["Turn 1"].exists)
        XCTAssertFalse(final("Fixture late final", in: app).exists, "A late final on an unloaded turn must not append")
        scrollToEarlierButton(loadEarlier, in: timeline)
        loadEarlier.tap()
        let oldest = app.staticTexts["Turn 1"]
        let lateFinal = final("Fixture late final", in: app)
        XCTAssertTrue(oldest.waitForExistence(timeout: 10))
        XCTAssertTrue(lateFinal.exists)
        for _ in 0..<8 where !oldest.isHittable { timeline.swipeDown(velocity: .fast) }
        XCTAssertTrue(oldest.isHittable)
        XCTAssertTrue(app.staticTexts["turnState-released"].exists)
        let oldestFrame = oldest.frame, finalFrame = lateFinal.frame
        XCTAssertTrue(ownerTime.allElementsBoundByIndex.contains { (0..<30).contains(oldestFrame.minY - $0.frame.maxY) })
        XCTAssertTrue(app.staticTexts.matching(identifier: "agentMessageTime").allElementsBoundByIndex.contains {
            let frame = $0.frame
            return frame.minY > oldestFrame.maxY && frame.maxY < finalFrame.minY
        })
        let beforeActivity = try await hostedStats(control)
        XCTAssertFalse(app.staticTexts["activityTime"].exists)
        XCTAssertEqual(beforeActivity["turn_updates"], cold["turn_updates"])
        tap(app.buttons["Activity"], in: app)
        XCTAssertTrue(app.staticTexts["Fixture activity"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["activityTime"].exists)
        let afterActivity = try await hostedStats(control)
        XCTAssertGreaterThan(afterActivity["turn_updates"] ?? 0, beforeActivity["turn_updates"] ?? 0)

        tap(app.buttons["Latest message"], in: app)
        assertAtEnd(newest, timeline: timeline)
        let editor = app.textViews["messageEditor"]
        tap(editor, in: app)
        XCTAssertTrue(app.keyboards.firstMatch.waitForExistence(timeout: 5))
        let text = "Receipt-backed simulator reply"
        editor.typeText(text)
        tap(app.buttons["Send reply"], in: app)
        let sent = app.staticTexts[text]
        XCTAssertTrue(sent.waitForExistence(timeout: 5))
        let sentTop = sent.frame.minY
        XCTAssertTrue(ownerTime.allElementsBoundByIndex.reversed().contains { (0..<30).contains(sentTop - $0.frame.maxY) })
        let afterSend = try await hostedStats(control)
        XCTAssertEqual(afterSend["sends"], (cold["sends"] ?? 0) + 1)
        if app.buttons["Dismiss keyboard"].isHittable { app.buttons["Dismiss keyboard"].tap() }
    }
    private func checkCachedInboxReply(_ app: XCUIApplication, control: URL, chat: String, target: String,
                                       timeline: XCUIElement) async throws {
        tap(app.buttons["Workspace directory"], in: app)
        _ = try await fixture(control, "final/\(chat)/\(target)")
        tap(app.buttons["Inbox"], in: app)
        let reply = "Fixture recovered final"
        let entry = app.buttons.containing(.staticText, identifier: reply).firstMatch
        _ = try await fixture(control, "storage-history-changes")
        let before = try await hostedStats(control)
        tap(entry, in: app)
        XCTAssertTrue(app.staticTexts.matching(identifier: "workspaceMessage")
            .matching(NSPredicate(format: "label == %@", "Fixture history temporarily unavailable")).firstMatch.waitForExistence(timeout: 10))
        let release = app.buttons["Stop waiting for this turn"]
        XCTAssertTrue(release.exists)
        XCTAssertFalse(release.isEnabled, "Cached unknown turn cannot be released before verification")
        let finalReply = final(reply, in: app)
        XCTAssertFalse(finalReply.exists, "Cached row predates the final")
        tap(app.buttons["Manage thread"], in: app)
        tap(app.buttons["Refresh conversation"], in: app)
        XCTAssertTrue(waitUntil { finalReply.isHittable && (0...80).contains(finalReply.frame.midY - timeline.frame.minY) },
                      "The verified delta final scrolls into view for the retained Inbox target")
        let after = try await hostedStats(control)
        XCTAssertEqual(after["latest_history"], before["latest_history"], "Cached Inbox jump reconciles with deltas, not a new latest page")
    }

    func scrollToEarlierButton(_ button: XCUIElement, in timeline: XCUIElement) {
        for _ in 0..<12 where !button.isHittable { timeline.swipeDown(velocity: .fast) }
        XCTAssertTrue(button.isHittable && button.isEnabled)
        XCTAssertGreaterThanOrEqual(button.frame.height + 0.001, 44)
    }
    func waitUntil(_ predicate: @escaping () -> Bool) -> Bool {
        let expectation = XCTNSPredicateExpectation(predicate: NSPredicate { _, _ in predicate() }, object: nil)
        return XCTWaiter.wait(for: [expectation], timeout: 5) == .completed
    }
    func hostedPasswordChanges(_ app: XCUIApplication, control: URL, peerID: String, username: String,
                               password: String, newPassword: String, finalPassword: String) async throws {
        tap(app.buttons["Settings"], in: app)
        jumpToSection("06 / Password", in: app)
        let before = try await hostedStats(control)
        let peerBefore = try await fixture(control, "device-live/\(peerID)")
        XCTAssertEqual(try JSONDecoder().decode([String: Bool].self, from: peerBefore)["live"], true)
        enterPasswordChange(app, current: password, new: newPassword, confirm: finalPassword)
        assertPasswordError("The new passwords do not match.", in: app)
        let mismatch = try await hostedStats(control)
        XCTAssertEqual(mismatch["password_changes"], before["password_changes"], "Confirmation is client-side")

        enterPasswordChange(app, current: newPassword, new: newPassword, confirm: newPassword)
        assertPasswordError("Current password did not match", in: app)
        enterPasswordChange(app, current: password, new: newPassword, confirm: newPassword)
        assertHostedMessage("Password changed. Sign in with your new password.", in: app)
        let peerAfter = try await fixture(control, "device-live/\(peerID)")
        XCTAssertEqual(try JSONDecoder().decode([String: Bool].self, from: peerAfter)["live"], false)
        hostedSignIn(app, username: username, password: password)
        assertHostedMessage("Sign-in denied", in: app)
        hostedSignIn(app, username: username, password: newPassword)
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))

        tap(app.buttons["Settings"], in: app)
        jumpToSection("06 / Password", in: app)
        let beforeDrop = try await hostedStats(control)
        _ = try await fixture(control, "drop-password")
        enterPasswordChange(app, current: newPassword, new: finalPassword, confirm: finalPassword)
        assertHostedMessage("The password change was not confirmed and was not retried.", in: app)
        hostedSignIn(app, username: username, password: finalPassword)
        XCTAssertTrue(app.staticTexts["Workspace"].waitForExistence(timeout: 10))
        let afterDrop = try await hostedStats(control)
        XCTAssertEqual(afterDrop["password_changes"], (beforeDrop["password_changes"] ?? 0) + 1)
    }
    func enterPasswordChange(_ app: XCUIApplication, current: String, new: String, confirm: String) {
        let currentField = app.secureTextFields["currentPassword"]
        let scroll = app.scrollViews.firstMatch
        for _ in 0..<5 where !currentField.isHittable && app.buttons["Change password"].isHittable {
            scroll.swipeDown(velocity: .slow)
        }
        for (id, value) in [("currentPassword", current), ("newPassword", new), ("confirmPassword", confirm)] {
            let field = app.secureTextFields[id]
            assertPasswordCleared(field)
            tapHostedFormControl(field, in: app)
            field.typeText(value)
        }
        tapHostedFormControl(app.buttons["Change password"], in: app)
    }
    func tapHostedFormControl(_ element: XCUIElement, in app: XCUIApplication,
                              file: StaticString = #filePath, line: UInt = #line) {
        for _ in 0..<4 where !element.isHittable && app.keyboards.firstMatch.exists {
            scrollAboveKeyboard(in: app)
        }
        tap(element, in: app, file: file, line: line)
    }
    func assertPasswordError(_ detail: String, in app: XCUIApplication) {
        XCTAssertTrue(app.staticTexts.matching(identifier: "passwordChangeError")
            .matching(NSPredicate(format: "label == %@", detail)).firstMatch.waitForExistence(timeout: 10))
        for id in ["currentPassword", "newPassword", "confirmPassword"] { assertPasswordCleared(app.secureTextFields[id]) }
        XCTAssertTrue(app.buttons["Workspace directory"].exists, "An invalid change must keep the device signed in")
    }
}
