import XCTest

@MainActor final class IOSOnboardingUITests: XCTestCase {
    // The operator completes system GitHub consent with a fresh test identity. Do not submit a username.
    func testGitHubFirstLoginLegalLinksOnSignedDevice() throws {
#if targetEnvironment(simulator)
        throw XCTSkip("Requires a separately authorized signed iPhone and the real associated domain")
#else
        try XCTSkipUnless(ProcessInfo.processInfo.environment["IOS_M3_MANUAL_GITHUB"] == "1",
                          "Opt in only on a dedicated signed test device and approved staging Host")
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.staticTexts["Choose a site username"].waitForExistence(timeout: 180),
                      "Complete first GitHub authentication and stop at the site username screen")
        XCTAssertTrue(app.textFields["Site username"].exists)
        XCTAssertTrue(app.buttons["Create workspace"].exists)
        for name in ["Privacy policy", "Terms of service"] {
            XCTAssertTrue(app.links[name].isHittable, "\(name) must be available before creating the account")
        }
#endif
    }

    func testHostedOnboardingEntryPoints() throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["IOS_M3_FIXTURE"] == "1", "Requires disposable M3 Host")
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        func reveal(_ element: XCUIElement, line: UInt = #line) {
            XCTAssertTrue(element.waitForExistence(timeout: 10), line: line)
            for _ in 0..<6 where !element.isHittable {
                let keyboard = app.keyboards.firstMatch
                if keyboard.exists {
                    let origin = app.coordinate(withNormalizedOffset: .zero)
                    let start = keyboard.frame.minY - app.frame.minY - 80
                    origin.withOffset(CGVector(dx: 10, dy: start)).press(forDuration: 0.05,
                        thenDragTo: origin.withOffset(CGVector(dx: 10, dy: start - 180)))
                } else { app.swipeUp(velocity: .slow) }
            }
            XCTAssertTrue(element.isHittable, line: line)
        }
        func capture(_ name: String) {
            let image = XCTAttachment(screenshot: app.screenshot())
            image.name = name
            image.lifetime = .keepAlways
            add(image)
        }
        XCTAssertTrue(app.buttons["Continue with GitHub"].waitForExistence(timeout: 10))
        let forgot = app.buttons["Forgot password?"]
        reveal(forgot); forgot.tap()
        print("M3 UI checkpoint: recovery entry")
        let email = app.textFields["Verified email address"]
        reveal(email); email.tap(); email.typeText("not-registered@example.test")
        let send = app.buttons["Request recovery code"]
        reveal(send); send.tap()
        XCTAssertTrue(app.textFields["Recovery code"].waitForExistence(timeout: 10))
        XCTAssertFalse(app.buttons["Reset password"].isEnabled)
        capture("52-password-recovery")
        print("M3 UI checkpoint: recovery challenge")
        reveal(app.buttons["Back to sign in"]); app.buttons["Back to sign in"].tap()
        let create = app.buttons["Create an account"]
        reveal(create); create.tap()
        XCTAssertTrue(app.textFields["Email address"].exists)
        XCTAssertTrue(app.links["Privacy policy"].exists)
        XCTAssertTrue(app.links["Terms of service"].exists)
        XCTAssertFalse(app.buttons["Send verification code"].isEnabled)
        capture("50-signup")
        print("M3 UI checkpoint: signup")
        app.buttons["Back to sign in"].tap()
        let username = app.textFields["accountUsername"], password = app.secureTextFields["accountPassword"]
        username.tap(); username.typeText("FIRST@example.test")
        password.tap(); password.typeText("recovered fixture password")
        let login = app.buttons["Sign in"]
        reveal(login); login.tap()
        print("M3 UI checkpoint: submitted sign-in")
        let settings = app.buttons["Settings"]
        reveal(settings); settings.tap()
        reveal(app.textFields["New email address"])
        XCTAssertTrue(app.staticTexts["first@example.test"].exists)
        capture("51-email-settings")
        print("M3 UI checkpoint: settings")
    }
}
