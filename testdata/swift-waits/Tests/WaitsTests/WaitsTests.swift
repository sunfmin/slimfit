import Testing
import XCTest

@testable import Waits

/// One test that works and many that only wait: run at once, each reports a
/// duration that holds the others.
@Suite struct WaitsTests {
    @Test func burns() { #expect(burn(0.6) > 0) }
    @Test(arguments: 0..<20) func waits(_ i: Int) async throws { try await Task.sleep(for: .milliseconds(100)) }
    @Test func waitsLong() async throws { try await Task.sleep(for: .milliseconds(1500)) }
    @Test func waitsShort() async throws { try await Task.sleep(for: .milliseconds(300)) }
}

@Test func `a / free one`() async throws { try await Task.sleep(for: .milliseconds(300)) }

final class OldTests: XCTestCase {
    func testOld() { XCTAssertGreaterThan(burn(0.1), 0) }
}
