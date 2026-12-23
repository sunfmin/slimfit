import Foundation

/// Spends `seconds` of CPU time, and answers how often it looked at the clock.
public func burn(_ seconds: Double) -> Int {
    let start = clock()
    var n = 0
    while Double(clock() - start) / Double(CLOCKS_PER_SEC) < seconds { n += 1 }
    return n
}
