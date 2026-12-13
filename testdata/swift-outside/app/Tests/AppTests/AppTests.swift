import XCTest
@testable import App

final class AppTests: XCTestCase {
    func testQuadruples() {
        XCTAssertEqual(quadruple(3), 12)
    }
}
