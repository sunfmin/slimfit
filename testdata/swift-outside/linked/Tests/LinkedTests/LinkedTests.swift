import XCTest
@testable import Linked

final class LinkedTests: XCTestCase {
    func testSextuples() {
        XCTAssertEqual(sextuple(2), 12)
    }
}
