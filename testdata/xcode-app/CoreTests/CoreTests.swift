import XCTest
import Core

final class CoreTests: XCTestCase {
    func testCoreMul() {
        XCTAssertEqual(coreMul(2, 3), 6)
    }
}
