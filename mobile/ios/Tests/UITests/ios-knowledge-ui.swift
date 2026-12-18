import XCTest

/// Captures the Mimir knowledge screens against the synthetic hosted fixture, in light and dark.
/// Simulator screenshots are layout evidence only, not physical-iPhone acceptance.
@MainActor
final class IOSKnowledgeUITests: XCTestCase {
    func testKnowledgeScreensLight() async throws { try await knowledgeScreens(appearance: "Light", prefix: "7") }
    func testKnowledgeScreensDark() async throws { try await knowledgeScreens(appearance: "Dark", prefix: "8") }

    private func knowledgeScreens(appearance: String, prefix: String) async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        try XCTSkipUnless(env["IOS_HOSTED_TEST_CONTROL"] != nil, "Requires the disposable hosted fixture")
        let control = try XCTUnwrap(env["IOS_HOSTED_TEST_CONTROL"].flatMap(URL.init(string:)))
        try await post(control, "knowledge/reset")
        try await post(control, "capabilities/knowledge")
        let app = XCUIApplication()
        for key in ["ROTHCOLD_IOS_TEST_OFFICIAL_ENDPOINT", "ROTHCOLD_IOS_TEST_OFFICIAL_PIN"] {
            app.launchEnvironment[key] = try XCTUnwrap(env[key])
        }
        app.launchArguments = ["-appearance", appearance]
        app.launch()
        let account = app.textFields["accountUsername"]
        if account.waitForExistence(timeout: 10) {
            account.tap()
            account.typeText(try XCTUnwrap(env["IOS_HOSTED_TEST_USERNAME"]))
            let password = app.secureTextFields["accountPassword"]
            password.tap()
            password.typeText(try XCTUnwrap(env["IOS_HOSTED_TEST_PASSWORD"]))
            if app.keyboards.firstMatch.exists { password.typeText("\n") }
            tap(app.buttons["Sign in"], in: app)
        }
        let knowledge = app.buttons["Knowledge"]
        XCTAssertTrue(knowledge.waitForExistence(timeout: 15), "Knowledge entry follows knowledge_base_v1")
        tap(knowledge, in: app)
        XCTAssertTrue(app.staticTexts["Knowledge"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Hermes · atlas-test"].waitForExistence(timeout: 10))
        capture("\(prefix)0-knowledge-libraries", app: app)

        try await importLimits(app, control, prefix)
        try await readerScreens(app, control, prefix)
        try await offlineReader(app, control, prefix)
        try await searchLimits(app, control, prefix)
        try await pendingScreens(app, control, prefix)
        try await keyScreens(app, control, prefix)
        app.terminate()
    }

    private func readerScreens(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        try await post(control, "knowledge/rebuilding")
        tap(app.buttons["Browse Global"], in: app)
        XCTAssertTrue(app.buttons["Folder work"].waitForExistence(timeout: 10))
        tap(app.buttons["Folder archive"], in: app)
        tap(app.buttons["Folder work"], in: app)
        let document = app.staticTexts["knowledgeDocument"]
        let checklist = app.buttons["knowledgePage:work/release-checklist.md"]
        let work = app.buttons["knowledgePage:work/README.md"]
        XCTAssertTrue(checklist.waitForExistence(timeout: 5))
        app.swipeUp(velocity: .slow)
        let rowY = work.frame.minY
        tap(checklist, in: app)
        XCTAssertTrue(document.waitForExistence(timeout: 10))
        XCTAssertEqual(document.label.split(separator: "\n"), ["Checklist", "1. Tag the release.", "2. Watch staging for 24 hours."])
        tap(app.buttons["knowledgeTree"], in: app)
        XCTAssertTrue(checklist.waitForExistence(timeout: 5))
        XCTAssertTrue(checklist.isSelected)
        XCTAssertEqual(work.frame.minY, rowY, accuracy: 2, "File tree retains the scroll offset")
        XCTAssertTrue(app.buttons["knowledgePage:archive/README.md"].exists)
        capture("\(prefix)0g-knowledge-pages", app: app)
        tap(work, in: app)
        let text = app.textViews["knowledgeText"]
        XCTAssertTrue(document.waitForExistence(timeout: 10))
        XCTAssertFalse(text.exists)
        capture("\(prefix)0f-knowledge-reader", app: app)
        XCTAssertEqual(document.label.split(separator: "\n"), [
            "Release work", "Gate", "• Run the regression suite.", "• Staging must pass.", "See checklist",
        ])
        tap(app.buttons["knowledgeHistory"], in: app)
        XCTAssertTrue(app.staticTexts["Recent commits"].waitForExistence(timeout: 10))
        capture("\(prefix)0h-knowledge-history", app: app)
        tap(app.buttons["Close"], in: app)
        tap(app.buttons["knowledgeEdit"], in: app)
        XCTAssertTrue(text.waitForExistence(timeout: 10))
        XCTAssertTrue(app.descendants(matching: .any)["knowledgeRebuilding"].firstMatch.waitForExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Attachment references · 0000002"].exists)
        capture("\(prefix)0b-knowledge-rebuilding", app: app)
        try await post(control, "knowledge/ready")
        tap(app.buttons["knowledgeRefreshLinks"], in: app)
        XCTAssertTrue(app.descendants(matching: .any)["knowledgeRebuilding"].firstMatch.waitForNonExistence(timeout: 5))
        // Place the attachment on the final blank line instead of splitting the Markdown heading.
        text.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.88)).tap()
        text.typeText("\n")
        app.swipeDown(velocity: .fast)
        XCTAssertTrue(app.keyboards.firstMatch.waitForNonExistence(timeout: 5))
        try await attachments(app, control, prefix)
        text.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.9)).tap()
        text.typeText("\nRecord the sign off in the thread.\n")
        XCTAssertTrue(app.staticTexts["Unpublished"].waitForExistence(timeout: 5))
        try checkKeyboard(app)
        capture("\(prefix)1-knowledge-editor-unpublished", app: app)
        try await post(control, "knowledge/save-limit")
        tap(app.buttons["knowledgeSave"], in: app)
        let problem = app.descendants(matching: .any)["knowledgeSaveError"].firstMatch
        XCTAssertTrue(problem.waitForExistence(timeout: 5))
        XCTAssertEqual(problem.label, "Workspace limit exceeded Nothing was published.")
        XCTAssertTrue(app.staticTexts["Unpublished"].exists)
        XCTAssertFalse(app.buttons["Retry save"].exists)
        capture("\(prefix)1b-knowledge-save-limit", app: app)
        let draft = text.value as? String
        tap(app.buttons["knowledgeTree"], in: app)
        tap(app.buttons["knowledgePage:archive/README.md"], in: app)
        XCTAssertTrue(document.waitForExistence(timeout: 5))
        XCTAssertTrue(document.label.contains("Archived release notes"))
        XCTAssertFalse(text.exists)
        tap(app.buttons["knowledgeTree"], in: app)
        tap(work, in: app)
        tap(app.buttons["knowledgeEdit"], in: app)
        XCTAssertTrue(text.waitForExistence(timeout: 5))
        XCTAssertEqual(text.value as? String, draft)
        XCTAssertTrue(problem.exists)
        tap(app.buttons["knowledgeSave"], in: app)
        XCTAssertTrue(document.waitForExistence(timeout: 10))
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label BEGINSWITH %@", "Published · commit"))
            .firstMatch.waitForExistence(timeout: 10))
        capture("\(prefix)2-knowledge-editor-published", app: app)
        XCTAssertTrue(app.staticTexts["mimir-note.txt"].waitForExistence(timeout: 5))
        capture("\(prefix)2b-knowledge-links", app: app)

        XCTAssertFalse(text.exists)
    }

    private func offlineReader(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        try await post(control, "knowledge/offline")
        tap(app.buttons["knowledgeHistory"], in: app)
        tap(app.buttons["Close"], in: app)
        let offline = app.staticTexts["Offline. Reconnecting automatically…"]
        XCTAssertTrue(offline.waitForExistence(timeout: 8))
        tap(app.buttons["Dismiss"], in: app)
        tap(app.buttons["knowledgeEdit"], in: app)
        let text = app.textViews["knowledgeText"]
        XCTAssertTrue(text.waitForExistence(timeout: 5))
        text.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.90)).tap()
        text.typeText("\nOffline note.\n")
        XCTAssertFalse(app.buttons["knowledgeSave"].isEnabled)
        try checkKeyboard(app)
        capture("\(prefix)2c-knowledge-offline-editor", app: app)
        let draft = text.value as? String
        tap(app.buttons["knowledgeTree"], in: app)
        app.terminate()
        app.launch()
        XCTAssertTrue(offline.waitForExistence(timeout: 15))
        tap(app.buttons["Dismiss"], in: app)
        tap(app.buttons["Browse Global"], in: app)
        tap(app.buttons["Folder work"], in: app)
        tap(app.buttons["knowledgePage:work/README.md"], in: app)
        let document = app.staticTexts["knowledgeDocument"]
        XCTAssertTrue(document.waitForExistence(timeout: 8))
        XCTAssertTrue(document.label.contains("Offline note"))
        capture("\(prefix)2d-knowledge-offline-reader", app: app)
        try await post(control, "knowledge/advance")
        try await post(control, "knowledge/online")
        let changed = app.descendants(matching: .any)["knowledgeVersionChanged"].firstMatch
        XCTAssertTrue(changed.waitForExistence(timeout: 35))
        tap(app.buttons["knowledgeEdit"], in: app)
        XCTAssertEqual(text.value as? String, draft)
        XCTAssertTrue(app.buttons["knowledgeSave"].isEnabled)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "Offline note.")).firstMatch
            .waitForExistence(timeout: 5))
        capture("\(prefix)2e-knowledge-newer-version", app: app)
        try await post(control, "knowledge/saves/2")
        // Both appearances use the same enrolled device. Discard through the UI, not by deleting its cache.
        tap(app.buttons["Cancel"], in: app)
        tap(app.buttons["Discard changes"], in: app)
        XCTAssertTrue(changed.waitForNonExistence(timeout: 8))
        XCTAssertTrue(document.waitForExistence(timeout: 5))
        XCTAssertFalse(document.label.contains("Offline note"))
        tap(app.buttons["knowledgeActions"], in: app)
        XCTAssertTrue(app.buttons["Move"].waitForExistence(timeout: 5))
        XCTAssertTrue(app.buttons["Delete file"].exists)
        capture("\(prefix)2f-knowledge-actions", app: app)
        tap(app.buttons["Move"], in: app)
        XCTAssertTrue(app.textFields["knowledgePath"].waitForExistence(timeout: 5))
        capture("\(prefix)2g-knowledge-move", app: app)
        tap(app.buttons["Cancel"], in: app)
        tap(app.buttons["knowledgeActions"], in: app)
        tap(app.buttons["All libraries"], in: app)
    }

    private func checkKeyboard(_ app: XCUIApplication) throws {
        let keyboard = app.keyboards.firstMatch
        XCTAssertTrue(keyboard.waitForExistence(timeout: 5))
        let text = app.textViews["knowledgeText"]
        XCTAssertLessThanOrEqual(text.frame.maxY, keyboard.frame.minY + 1, "The software keyboard must not cover the editor")
        XCTAssertLessThanOrEqual(app.buttons["knowledgeSave"].frame.maxY, text.frame.minY)
    }

    private func pick(_ filename: String, in app: XCUIApplication) {
        let stem = (filename as NSString).deletingPathExtension
        let file = app.staticTexts.matching(NSPredicate(format: "label == %@ OR label == %@", filename, stem)).firstMatch
        if !file.waitForExistence(timeout: 3) {
            let browse = app.buttons["Browse"].firstMatch
            if browse.waitForExistence(timeout: 5) { browse.tap() }
            let local = app.buttons["On My iPhone"].firstMatch
            let label = app.staticTexts["On My iPhone"].firstMatch
            if local.waitForExistence(timeout: 2) { local.tap() }
            else if label.exists { label.tap() }
        }
        XCTAssertTrue(file.waitForExistence(timeout: 5))
        let center = file.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
        // In the Files grid the caption and the selectable icon have separate hit targets.
        center.withOffset(CGVector(dx: 0, dy: -48)).tap()
        let open = app.buttons["Open"].firstMatch
        if open.waitForExistence(timeout: 1) { open.tap() }
    }

    private func importLimits(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        try await post(control, "knowledge/import-limit")
        tap(app.buttons["Import"].firstMatch, in: app)
        pick("mimir-notes.zip", in: app)
        let error = app.descendants(matching: .any)["knowledgeImportError"].firstMatch
        XCTAssertTrue(error.waitForExistence(timeout: 6))
        XCTAssertFalse(app.buttons["knowledgeConfirmImport"].exists)
        app.swipeDown(velocity: .fast)
        capture("\(prefix)0c-knowledge-import-limit", app: app)
        tap(app.buttons["Import"].firstMatch, in: app)
        pick("mimir-notes.zip", in: app)
        XCTAssertTrue(app.buttons["knowledgeConfirmImport"].waitForExistence(timeout: 8))
        capture("\(prefix)0d-knowledge-import-preview", app: app)
        try await diskLimit(app, control, action: "knowledgeConfirmImport", shot: "\(prefix)0e-knowledge-confirm-limit")
        tap(app.buttons["Cancel"], in: app)
    }

    private func attachments(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        try await post(control, "knowledge/attachment-limit")
        tap(app.buttons["knowledgeAttach"], in: app)
        pick("mimir-note.txt", in: app)
        let error = app.descendants(matching: .any)["knowledgeAttachmentError"].firstMatch
        XCTAssertTrue(error.waitForExistence(timeout: 8))
        XCTAssertEqual(error.label, "Workspace limit exceeded")
        if !error.isHittable { app.swipeUp(velocity: .slow) }
        capture("\(prefix)1c-knowledge-attachment-limit", app: app)
        tap(app.buttons["knowledgeAttach"], in: app)
        pick("mimir-note.txt", in: app)
        XCTAssertTrue(error.waitForNonExistence(timeout: 5))
        XCTAssertTrue(app.staticTexts["Unpublished"].waitForExistence(timeout: 5))
    }

    private func searchLimits(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        let search = app.textFields["knowledgeSearch"]
        let alert = app.descendants(matching: .any)["knowledgeSearchError"].firstMatch
        let empty = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "No file name")).firstMatch
        for (code, notice) in [("timeout", "The search took too long. Use more specific words."),
                               ("rate", "Too many searches. Wait a moment and try again.")] {
            try await post(control, "knowledge/search-\(code)")
            tap(search, in: app)
            search.typeText(code == "timeout" ? "release\n" : "\n")
            XCTAssertTrue(alert.waitForExistence(timeout: 5))
            XCTAssertEqual(alert.label, notice)
            XCTAssertEqual(search.value as? String, "release")
            XCTAssertFalse(empty.exists)
            capture("\(prefix)3-knowledge-search-\(code)", app: app)
        }
        tap(search, in: app)
        search.typeText("\n")
        XCTAssertTrue(app.staticTexts["work/release-checklist.md"].waitForExistence(timeout: 10))
        XCTAssertFalse(alert.exists)
        capture("\(prefix)3-knowledge-search", app: app)
        tap(app.staticTexts["work/release-checklist.md"], in: app)
        tap(app.buttons["knowledgeTree"], in: app)
        let page = app.buttons["knowledgePage:work/release-checklist.md"]
        XCTAssertTrue(page.waitForExistence(timeout: 5) && page.isSelected && page.isHittable)
        app.swipeDown(velocity: .fast)
        tap(app.buttons["knowledgeBack"], in: app)
    }

    private func pendingScreens(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        tap(app.buttons["knowledgePending"], in: app)
        XCTAssertTrue(app.staticTexts["Pending"].waitForExistence(timeout: 10))
        capture("\(prefix)4-knowledge-pending", app: app)
        let proposal = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Proposal from")).firstMatch
        tap(proposal, in: app)
        XCTAssertTrue(app.buttons["knowledgeApprove"].waitForExistence(timeout: 10))
        capture("\(prefix)5-knowledge-proposal", app: app)
        try await diskLimit(app, control, action: "knowledgeApprove", shot: "\(prefix)5b-knowledge-approval-limit")
        tap(app.buttons["knowledgeApprove"], in: app)
        XCTAssertTrue(proposal.waitForNonExistence(timeout: 5))
        let conflict = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Change by")).firstMatch
        tap(conflict, in: app)
        tap(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "work/gate.md")).firstMatch, in: app)
        XCTAssertTrue(app.buttons["This change"].waitForExistence(timeout: 10))
        tap(app.buttons["This change"].firstMatch, in: app)
        tap(app.buttons["knowledgeSaveDraft"], in: app)
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "Step 10 by the Agent")).firstMatch
            .waitForExistence(timeout: 10), "The server-built draft is shown")
        try await Task.sleep(for: .seconds(1))
        capture("\(prefix)6-knowledge-conflict", app: app)
        tap(app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "archive/README.md")).firstMatch, in: app)
        tap(app.buttons["Keep deletion"], in: app)
        try await diskLimit(app, control, action: "knowledgePreviewResolution", shot: "\(prefix)6c-knowledge-preview-limit")
        tap(app.buttons["knowledgePreviewResolution"], in: app)
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "Merged automatically")).firstMatch
            .waitForExistence(timeout: 10), "The preview lists b.md")
        try await Task.sleep(for: .seconds(1))
        capture("\(prefix)6b-knowledge-merge-preview", app: app)
        try await diskLimit(app, control, action: "knowledgePublishResolution", shot: "\(prefix)6d-knowledge-publish-limit")
        tap(app.buttons["knowledgePublishResolution"], in: app)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Resolution published as")).firstMatch
            .waitForExistence(timeout: 5))
    }

    private func diskLimit(_ app: XCUIApplication, _ control: URL, action: String, shot: String) async throws {
        try await post(control, "knowledge/disk-full")
        tap(app.buttons[action], in: app)
        let alert = app.descendants(matching: .any)["workspaceMessage"].firstMatch
        XCTAssertTrue(alert.waitForExistence(timeout: 5))
        XCTAssertEqual(alert.label, "Workspace limit exceeded Nothing was published.")
        app.swipeDown(velocity: .fast)
        capture(shot, app: app)
        try await post(control, "knowledge/disk-ready")
    }

    private func keyScreens(_ app: XCUIApplication, _ control: URL, _ prefix: String) async throws {
        try await post(control, "knowledge/full-keys")
        tap(app.buttons["Settings"], in: app)
        let index = app.buttons["Settings sections"]
        XCTAssertTrue(index.waitForExistence(timeout: 10))
        tap(index, in: app)
        tap(app.buttons["10 / Git keys"], in: app)
        let key = app.textViews["gitPublicKey"]
        XCTAssertTrue(key.waitForExistence(timeout: 10))
        let alert = app.descendants(matching: .any)["gitKeyError"].firstMatch
        XCTAssertTrue(alert.waitForExistence(timeout: 5))
        XCTAssertEqual(alert.label, "You can add up to 10 keys. Remove one first.")
        XCTAssertFalse(app.buttons["addGitKey"].isEnabled)
        capture("\(prefix)7-settings-keys-full", app: app)
        tap(app.buttons["Choose .pub file"], in: app)
        pick("mimir-key.txt", in: app)
        XCTAssertEqual(alert.label, "This is a private key. Upload only the .pub public key.")
        XCTAssertTrue((key.value as? String ?? "").isEmpty, "Private file input must be cleared")
        XCTAssertFalse(app.buttons["addGitKey"].isEnabled, "A private key cannot be sent")
        try await post(control, "knowledge/key-adds/0")
        capture("\(prefix)7-settings-git-keys", app: app)
    }

    private func post(_ endpoint: URL, _ action: String) async throws {
        var request = URLRequest(url: endpoint.appending(path: action), timeoutInterval: 15)
        request.httpMethod = "POST"
        let (_, response) = try await URLSession.shared.data(for: request)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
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
