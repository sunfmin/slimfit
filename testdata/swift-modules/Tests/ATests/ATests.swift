import XCTest
@testable import A

final class HalfTests: XCTestCase {
    func testHalf() {
        XCTAssertEqual(half(6), 3)
    }
}
