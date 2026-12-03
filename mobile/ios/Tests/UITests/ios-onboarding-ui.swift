import XCTest

@MainActor final class IOSOnboardingUITests: XCTestCase {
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
        let create = app.buttons["Create an account"]
        reveal(create); create.tap()
        XCTAssertTrue(app.textFields["Email address"].exists)
        XCTAssertFalse(app.buttons["Send verification code"].isEnabled)
        capture("50-signup")
        app.buttons["Back to sign in"].tap()
        let username = app.textFields["accountUsername"], password = app.secureTextFields["accountPassword"]
        username.tap(); username.typeText("ios-m3")
        password.tap(); password.typeText("fixture password only")
        let login = app.buttons["Sign in"]
        reveal(login); login.tap()
        let settings = app.buttons["Settings"]
        reveal(settings); settings.tap()
        reveal(app.textFields["New email address"])
        XCTAssertTrue(app.staticTexts["first@example.test"].exists)
        capture("51-email-settings")
    }
}
