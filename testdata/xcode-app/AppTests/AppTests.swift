import XCTest
@testable import MyApp

final class AppTests: XCTestCase {
    func testAppAdd() {
        XCTAssertEqual(appAdd(2, 3), 5)
    }
}
