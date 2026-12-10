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
            tap(app.buttons["Sign in"], in: app)
        }
        let knowledge = app.buttons["Knowledge"]
        XCTAssertTrue(knowledge.waitForExistence(timeout: 15), "Knowledge entry follows knowledge_base_v1")
        tap(knowledge, in: app)
        XCTAssertTrue(app.staticTexts["Knowledge"].waitForExistence(timeout: 10))
        XCTAssertTrue(app.staticTexts["Hermes · atlas-test"].waitForExistence(timeout: 10))
        capture("\(prefix)0-knowledge-libraries", app: app)

        tap(app.buttons["Browse Global"], in: app)
        XCTAssertTrue(app.buttons["Folder work"].waitForExistence(timeout: 10))
        tap(app.buttons["Folder work"], in: app)
        tap(app.buttons["File README.md"], in: app)
        let text = app.textViews["knowledgeText"]
        XCTAssertTrue(text.waitForExistence(timeout: 10))
        text.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.6)).tap()
        text.typeText("Record the sign off in the thread.\n")
        XCTAssertTrue(app.staticTexts["Unpublished"].waitForExistence(timeout: 5))
        app.swipeDown(velocity: .fast)
        capture("\(prefix)1-knowledge-editor-unpublished", app: app)
        tap(app.buttons["knowledgeSave"], in: app)
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Published · commit")).firstMatch
            .waitForExistence(timeout: 10))
        capture("\(prefix)2-knowledge-editor-published", app: app)

        tap(app.buttons["knowledgeBack"], in: app)
        tap(app.buttons["knowledgeBack"], in: app)
        tap(app.buttons["knowledgeBack"], in: app)
        let search = app.textFields["knowledgeSearch"]
        XCTAssertTrue(search.waitForExistence(timeout: 10))
        search.tap()
        search.typeText("release\n")
        XCTAssertTrue(app.staticTexts["work/release-checklist.md"].waitForExistence(timeout: 10))
        capture("\(prefix)3-knowledge-search", app: app)
        tap(app.buttons["knowledgeBack"], in: app)

        tap(app.buttons["knowledgePending"], in: app)
        XCTAssertTrue(app.staticTexts["Pending"].waitForExistence(timeout: 10))
        capture("\(prefix)4-knowledge-pending", app: app)
        let proposal = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Proposal from")).firstMatch
        if proposal.waitForExistence(timeout: 3) {
            tap(proposal, in: app)
            XCTAssertTrue(app.buttons["knowledgeApprove"].waitForExistence(timeout: 10))
            capture("\(prefix)5-knowledge-proposal", app: app)
            tap(app.buttons["knowledgeBack"], in: app)
        }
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
        tap(app.buttons["knowledgePreviewResolution"], in: app)
        XCTAssertTrue(app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", "Merged automatically")).firstMatch
            .waitForExistence(timeout: 10), "The preview lists b.md")
        try await Task.sleep(for: .seconds(1))
        capture("\(prefix)6b-knowledge-merge-preview", app: app)

        tap(app.buttons["Settings"], in: app)
        let index = app.buttons["Settings sections"]
        XCTAssertTrue(index.waitForExistence(timeout: 10))
        tap(index, in: app)
        tap(app.buttons["10 / Git keys"], in: app)
        let key = app.textViews["gitPublicKey"]
        XCTAssertTrue(key.waitForExistence(timeout: 10))
        for _ in 0..<10 where (key.value(forKey: "hasKeyboardFocus") as? Bool) != true {
            key.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.15)).tap()
            try await Task.sleep(for: .milliseconds(500))
        }
        key.typeText("-----BEGIN OPENSSH PRIVATE KEY-----")
        XCTAssertTrue(app.staticTexts["This is a private key. Upload only the .pub public key."].waitForExistence(timeout: 5))
        XCTAssertFalse(app.buttons["addGitKey"].isEnabled, "A private key cannot be sent")
        try await Task.sleep(for: .seconds(1))
        capture("\(prefix)7-settings-git-keys", app: app)
        app.terminate()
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
