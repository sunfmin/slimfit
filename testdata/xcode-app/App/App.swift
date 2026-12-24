import AppKit

@main struct AppMain {
    static func main() {
        _ = NSApplication.shared
        NSApplication.shared.run()
    }
}

public func appAdd(_ a: Int, _ b: Int) -> Int {
    return a + b
}

public func appUnused(_ x: Int) -> Int {
    return x * 2
}
