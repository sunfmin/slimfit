// The Swift preset's mutants command, driven as slimfit drives cargo-mutants
// (ADR 0006-0008, 0020). Foundation only: it scans the Swift files a diff
// adds lines to and lists, on those lines, the token swaps muter makes
// (relational operators: `==`/`!=`, `<=`/`>=`, `<`/`>`; logical
// connectors: `&&`/`||`) and the arithmetic ones Go's mutator makes
// (`+`/`-`, `*`/`/`, `%` to `*`), each named as cargo-mutants names a mutant,
// `<file>:<line>:<column>: replace <old> with <new> in <function>`.
// `--list --json` prints them in cargo-mutants' list shape, each with its
// function's span. Otherwise the listed mutants a `-F` (an anchored
// regular expression) names run, one at a time, in a copy of the package
// kept beside `--output` (its build kept warm from run to run, refreshed
// from the package first): an unmutated test run first (its time sets each
// mutant's timeout), then per mutant a build (one that fails is unviable)
// and every test. Their outcomes go to `--output` in cargo-mutants'
// outcomes.json shape. A build and a test run are SwiftPM's, or the shell
// commands `--build` and `--test` give (the Xcode preset's `xcodebuild`).
// Usage: swift-mutants --output <file> --in-diff <diff> [--list --json] [-F <re>]...
//        [--build <sh> --test <sh>]
import Foundation

struct Mutant {
    let file: String
    let line: Int
    let column: Int
    let offset: Int
    let old: String
    let new: String
    var function: Frame?

    var name: String {
        let at = "\(file):\(line):\(column): replace \(old) with \(new)"
        return function.map { "\(at) in \($0.name)" } ?? at
    }

    var json: [String: Any] {
        var f: [String: Any] = ["function_name": function?.name ?? ""]
        if let fn = function {
            f["span"] = ["start": ["line": fn.start], "end": ["line": fn.end]]
        }
        return [
            "name": name, "file": file,
            "span": ["start": ["line": line, "column": column], "end": ["line": line]],
            "function": f, "replacement": new, "genre": "SwiftMutants",
        ]
    }
}

/// A function's body: its name, a method's with its types' (`T.m`), and its lines.
final class Frame {
    let name: String
    let start: Int
    var end: Int
    init(name: String, start: Int) { self.name = name; self.start = start; self.end = start }
}

/// The swaps, by the operator each replaces. Those of one character only
/// with space on both sides, as a binary operator is written: not a
/// generic's `<`, nor a prefix `-`.
let swaps: [String: String] = [
    "==": "!=", "!=": "==", "<=": ">=", ">=": "<=", "<": ">", ">": "<", "&&": "||", "||": "&&",
    "+": "-", "-": "+", "*": "/", "/": "*", "%": "*",
]

let operatorBytes = Set("/=-+!*%<>&|^~?".utf8)
let identBytes = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$".utf8)
func byte(_ c: Character) -> UInt8 { c.asciiValue! }

/// Scans one file's code: comments, strings (their interpolations as code)
/// and raw strings skipped; braces tracked to name each operator's function.
final class Scanner {
    let src: [UInt8]
    let file: String
    let lines: Set<Int>
    var i = 0, line = 1, lineStart = 0
    var out: [Mutant] = []
    // Open braces: a frame for a function's or a type's body, nil for any other.
    var braces: [(frame: Frame?, type: String?)] = []
    var pendingFunction: (name: String, line: Int)?
    // A property whose `{` on its line opens its getter or its observers.
    var pendingProperty: (name: String, line: Int)?
    var pendingType: String?
    var previous = ""  // the last word or punctuation seen
    var depth = 0  // open `(` and `[`
    var signature = 0  // `depth` where the pending function's name was seen

    init(src: [UInt8], file: String, lines: Set<Int>) { self.src = src; self.file = file; self.lines = lines }

    func at(_ k: Int) -> UInt8 { i + k < src.count ? src[i + k] : 0 }
    func starts(_ s: String) -> Bool { src[i...].starts(with: s.utf8) }
    func advance() {
        if src[i] == byte("\n") { line += 1; lineStart = i + 1 }
        i += 1
    }

    /// Code until the `)` that closes an interpolation (`depth` > 0) or the end.
    func code(interpolation: Bool) {
        var parens = 0
        while i < src.count {
            let c = src[i]
            if (c == byte("/") && at(1) == byte("/")) || starts("#if ") || starts("#elseif ") {
                // A comment, or a compilation condition: no operator of the program's.
                while i < src.count && src[i] != byte("\n") { advance() }
            } else if c == byte("/") && at(1) == byte("*") {
                comment()
            } else if c == byte("\"") || (c == byte("#") && (at(1) == byte("\"") || at(1) == byte("#"))) {
                string()
            } else if identBytes.contains(c) {
                word()
            } else if operatorBytes.contains(c) {
                op()
            } else {
                switch c {
                case byte("("), byte("["): parens += 1; depth += 1
                case byte(")"), byte("]"):
                    if interpolation && parens == 0 { advance(); return }
                    parens -= 1; depth -= 1
                case byte("{"): open()
                case byte("}"): close()
                case byte(";"): pendingFunction = nil; pendingType = nil; pendingProperty = nil
                case byte("\n"): pendingProperty = nil
                default: break
                }
                if c != byte(" ") && c != byte("\t") && c != byte("\n") { previous = String(UnicodeScalar(c)) }
                advance()
            }
        }
    }

    func comment() {
        var depth = 0
        repeat {
            if src[i] == byte("/") && at(1) == byte("*") { depth += 1; advance() }
            else if src[i] == byte("*") && at(1) == byte("/") { depth -= 1; advance() }
            advance()
        } while i < src.count && depth > 0
    }

    func string() {
        var hashes = 0
        while at(0) == byte("#") { hashes += 1; advance() }
        let multi = at(0) == byte("\"") && at(1) == byte("\"") && at(2) == byte("\"")
        for _ in 0..<(multi ? 3 : 1) { advance() }
        let closing: [UInt8] = Array(repeating: byte("\""), count: multi ? 3 : 1) + Array(repeating: byte("#"), count: hashes)
        while i < src.count {
            if src[i] == byte("\\") && Array(src[(i + 1)..<min(i + 1 + hashes, src.count)]) == Array(repeating: byte("#"), count: hashes) {
                for _ in 0...hashes { advance() }
                if at(0) == byte("(") { advance(); code(interpolation: true) } else if i < src.count { advance() }
            } else if Array(src[i..<min(i + closing.count, src.count)]) == closing {
                for _ in 0..<closing.count { advance() }
                previous = "\""
                return
            } else {
                advance()
            }
        }
    }

    func word() {
        let start = i
        while i < src.count && identBytes.contains(src[i]) { advance() }
        let w = String(decoding: src[start..<i], as: UTF8.self)
        defer { previous = w }
        if previous == "." { return }
        if pendingFunction?.name == "" {
            pendingFunction = (w, pendingFunction!.line)
            return
        }
        if pendingProperty?.name == "" {
            pendingProperty = (w, pendingProperty!.line)
            return
        }
        if pendingType == "" {
            if ["func", "var", "let", "subscript", "init"].contains(w) { pendingType = nil } else { pendingType = w }
            if pendingType == nil, w == "func" { pendingFunction = ("", line); signature = depth }
            return
        }
        switch w {
        case "var": pendingFunction = nil; pendingProperty = ("", line)
        case "let", "case", "typealias", "associatedtype", "import": pendingFunction = nil
        case "func": pendingFunction = ("", line); signature = depth
        case "init", "deinit", "subscript": pendingFunction = (w, line); signature = depth
        case "class", "struct", "enum", "extension", "actor", "protocol": pendingType = ""
        default: break
        }
        // An extension's dotted name: `Foo.Bar`.
        if let t = pendingType, t != "", src.count > i, src[i] == byte("."), identBytes.contains(at(1)) {
            advance()
            let rest = i
            while i < src.count && identBytes.contains(src[i]) { advance() }
            pendingType = t + "." + String(decoding: src[rest..<i], as: UTF8.self)
        }
    }

    func op() {
        let start = i
        while i < src.count && operatorBytes.contains(src[i]) && !(src[i] == byte("/") && (at(1) == byte("/") || at(1) == byte("*"))) {
            advance()
        }
        let o = String(decoding: src[start..<i], as: UTF8.self)
        defer { previous = o }
        // An operator function's name: `static func == (…)`.
        if pendingFunction?.name == "" { pendingFunction = (o, pendingFunction!.line); return }
        if o == "=" { pendingProperty = nil }
        // None in a declaration before its body: a `where` clause, a default value.
        guard let new = swaps[o], lines.contains(line), pendingType == nil, pendingFunction == nil else { return }
        let space = { (b: UInt8) in b == byte(" ") || b == byte("\t") || b == byte("\n") }
        if o.count == 1 {
            guard start > 0, space(src[start - 1]), i < src.count, space(src[i]) else { return }
        }
        let fn = braces.last(where: { $0.frame != nil })?.frame
        out.append(Mutant(file: file, line: line, column: start - lineStart + 1, offset: start, old: o, new: new, function: fn))
    }

    func open() {
        if let f = pendingFunction, f.name != "", depth > signature {
            // A closure in its signature (a default value): not its body.
            braces.append((nil, nil))
            return
        } else if let f = pendingFunction ?? pendingProperty, f.name != "" {
            let types = braces.compactMap { $0.type }
            braces.append((Frame(name: (types + [f.name]).joined(separator: "."), start: f.line), nil))
        } else if let t = pendingType, t != "" {
            braces.append((nil, t))
        } else {
            braces.append((nil, nil))
        }
        pendingFunction = nil
        pendingType = nil
        pendingProperty = nil
    }

    func close() {
        if let b = braces.popLast() { b.frame?.end = line }
        // A closure in a signature leaves its function pending.
        if depth <= signature { pendingFunction = nil }
        pendingType = nil
    }
}

/// The lines a unified diff adds, per file.
func added(_ diff: String) -> [String: Set<Int>] {
    var out: [String: Set<Int>] = [:]
    var file = "", at = 0
    for line in diff.components(separatedBy: "\n") {
        if line.hasPrefix("+++ ") {
            file = String(line.dropFirst(4))
            if file.hasPrefix("b/") { file = String(file.dropFirst(2)) }
        } else if line.hasPrefix("@@ ") {
            let plus = line.components(separatedBy: " +")[1].components(separatedBy: " ")[0]
            at = Int(plus.components(separatedBy: ",")[0]) ?? 0
        } else if line.hasPrefix("+") {
            out[file, default: []].insert(at)
            at += 1
        } else if line.hasPrefix(" ") {
            at += 1
        }
    }
    return out
}

func mutants(_ file: String, _ lines: Set<Int>) throws -> [Mutant] {
    guard file.hasSuffix(".swift"), file != "Package.swift" else { return [] }
    let data = try Data(contentsOf: URL(fileURLWithPath: file))
    let s = Scanner(src: [UInt8](data), file: file, lines: lines)
    s.code(interpolation: false)
    return s.out
}

func fail(_ why: String) -> Never {
    FileHandle.standardError.write("swift-mutants: \(why)\n".data(using: .utf8)!)
    exit(2)
}

func say(_ what: String) { FileHandle.standardError.write("swift-mutants: \(what)\n".data(using: .utf8)!) }

/// Runs `args` in `dir`, its output to stderr: whether it exited 0, nil
/// when `limit` seconds passed first (it and its children are ended then).
@discardableResult
func run(_ args: [String], in dir: String, limit: Double? = nil, log: FileHandle = .standardError) -> Bool? {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    p.arguments = args
    p.currentDirectoryURL = URL(fileURLWithPath: dir)
    p.standardOutput = log
    p.standardError = log
    do { try p.run() } catch { say("\(args[0]): \(error)"); return false }
    var late = false
    if let limit = limit {
        let deadline = Date().addingTimeInterval(limit)
        while p.isRunning && Date() < deadline { Thread.sleep(forTimeInterval: 0.1) }
        if p.isRunning {
            late = true
            let kill = Process()
            kill.executableURL = URL(fileURLWithPath: "/usr/bin/pkill")
            kill.arguments = ["-KILL", "-P", String(p.processIdentifier)]
            try? kill.run()
            kill.waitUntilExit()
            p.terminate()
        }
    }
    p.waitUntilExit()
    return late ? nil : p.terminationStatus == 0
}

var diffPath = "", output = "", listing = false
var build = ["swift", "build", "--build-tests"], test = ["swift", "test", "--skip-build"]
var picks: [NSRegularExpression] = []
var args = Array(CommandLine.arguments.dropFirst())
while !args.isEmpty {
    let a = args.removeFirst()
    func next() -> String {
        if args.isEmpty { fail("\(a) needs a value") }
        return args.removeFirst()
    }
    switch a {
    case "--in-diff": diffPath = next()
    case "--output": output = next()
    case "-F":
        let re = next()
        guard let r = try? NSRegularExpression(pattern: "^(?:\(re))$") else { fail("-F: not a regular expression: \(re)") }
        picks.append(r)
    case "--list": listing = true
    case "--json": break
    case "--build": build = ["sh", "-c", next()]
    case "--test": test = ["sh", "-c", next()]
    default: fail("no such argument \"\(a)\"")
    }
}
if diffPath == "" || output == "" {
    fail("--output <file> and --in-diff <diff> are needed: nothing mutates the whole codebase")
}
guard let diff = try? String(contentsOfFile: diffPath, encoding: .utf8) else { fail("cannot read \(diffPath)") }
let lines = added(diff)
var kept: [Mutant] = []
for f in lines.keys.sorted() {
    let ms: [Mutant]
    do { ms = try mutants(f, lines[f]!) } catch { fail("\(f): \(error.localizedDescription)") }
    for m in ms {
        let n = m.name
        if listing || picks.contains(where: { $0.firstMatch(in: n, range: NSRange(n.startIndex..., in: n)) != nil }) {
            kept.append(m)
        }
    }
}

func write(_ value: Any, to path: String?) {
    guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) else {
        fail("cannot write JSON")
    }
    if let path = path {
        do { try (data + Data("\n".utf8)).write(to: URL(fileURLWithPath: path), options: .atomic) } catch { fail("\(path): \(error)") }
    } else {
        FileHandle.standardOutput.write(data + Data("\n".utf8))
    }
}

if listing {
    write(kept.map { $0.json }, to: nil)
    exit(0)
}
try? FileManager.default.removeItem(atPath: output)
if kept.isEmpty { exit(0) }

// The copy stands for the repository, so what the suite reaches outside its
// root resolves as in the test run: the root's files (without its build, its
// git or slimfit's own) copied at the root's own path in it, under the
// repository's own name, so SwiftPM names each package as there (it takes a
// path package's identity from its directory); every other entry on the way a
// link to the repository's own, so a `../<pkg>` path dependency or a link
// out of the root reaches the same files. Its own build is kept, so only
// what changed since recompiles.
func real(_ path: String) -> String {
    guard let r = realpath(path, nil) else { return path }
    defer { free(r) }
    return String(cString: r)
}
let here = real(FileManager.default.currentDirectoryPath)
let outDir = real(URL(fileURLWithPath: output).deletingLastPathComponent().path)
/// The repository: git's top level, or the root itself outside git.
func repository() -> String {
    let p = Process(), pipe = Pipe()
    p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    p.arguments = ["git", "rev-parse", "--show-toplevel"]
    p.currentDirectoryURL = URL(fileURLWithPath: here)
    p.standardOutput = pipe
    p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { return here }
    let said = pipe.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    let top = real(String(decoding: said, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines))
    return p.terminationStatus == 0 && (here == top || here.hasPrefix(top + "/")) ? top : here
}
let repo = repository()
let unlinked: Set<String> = [".build", ".git", ".slimfit"]
let fm = FileManager.default
let trees = outDir + "/swift-mutants-tree"
let repoName = URL(fileURLWithPath: repo).lastPathComponent
var tree = trees + "/" + repoName
for stale in (try? fm.contentsOfDirectory(atPath: trees)) ?? [] where stale != repoName {
    try? fm.removeItem(atPath: trees + "/" + stale)
}
for step in here.dropFirst(repo.count).split(separator: "/").map(String.init) {
    let mirrored = repo + tree.dropFirst(trees.count + 1 + repoName.count)
    try? fm.createDirectory(atPath: tree, withIntermediateDirectories: true)
    for gone in (try? fm.contentsOfDirectory(atPath: tree)) ?? [] where gone != step {
        try? fm.removeItem(atPath: tree + "/" + gone)
    }
    for entry in (try? fm.contentsOfDirectory(atPath: mirrored)) ?? [] where entry != step && !unlinked.contains(entry) {
        guard (try? fm.createSymbolicLink(atPath: tree + "/" + entry, withDestinationPath: mirrored + "/" + entry)) != nil else {
            fail("cannot link \(mirrored)/\(entry) into \(tree)")
        }
    }
    tree += "/" + step
}
var excluded = ["/.build", "/.git", "/.slimfit"]
if outDir.hasPrefix(here + "/") {
    excluded.append("/" + outDir.dropFirst(here.count + 1).components(separatedBy: "/")[0])
}
try? fm.createDirectory(atPath: tree, withIntermediateDirectories: true)
guard run(["rsync", "-a", "--delete"] + excluded.flatMap { ["--exclude", $0] } + ["./", tree + "/"], in: here) == true else {
    fail("cannot copy the package to \(tree)")
}

var outcomes: [[String: Any]] = []
func finish() -> Never {
    write(["outcomes": outcomes], to: output)
    exit(0)
}

// The unmutated tests: when they fail, no mutant is tested.
let log = output + ".baseline.log"
guard FileManager.default.createFile(atPath: log, contents: nil), let logged = FileHandle(forWritingAtPath: log) else {
    fail("cannot write \(log)")
}
let built = run(build, in: tree, log: logged) == true
let began = Date()
guard built, run(test, in: tree, log: logged) == true else {
    say("the tests fail on the unmutated copy \(tree)")
    outcomes.append(["scenario": "Baseline", "summary": "Failure", "log_path": log])
    finish()
}
let limit = max(30, 5 * Date().timeIntervalSince(began))
outcomes.append(["scenario": "Baseline", "summary": "Success"])

for m in kept {
    let path = tree + "/" + m.file
    guard let original = FileManager.default.contents(atPath: m.file) else { fail("cannot read \(m.file)") }
    var text = [UInt8](original)
    text.replaceSubrange(m.offset..<(m.offset + m.old.utf8.count), with: Array(m.new.utf8))
    guard FileManager.default.createFile(atPath: path, contents: Data(text)) else { fail("cannot write \(path)") }
    let summary: String
    if run(build, in: tree) != true {
        say("\(m.name): does not build")
        summary = "Unviable"
    } else {
        say("\(m.name): every test runs, under \(Int(limit))s")
        switch run(test, in: tree, limit: limit) {
        case nil: summary = "Timeout"
        case false?: summary = "CaughtMutant"
        case true?: summary = "MissedMutant"
        }
    }
    _ = FileManager.default.createFile(atPath: path, contents: original)
    say("\(m.name): \(summary)")
    outcomes.append(["scenario": ["Mutant": m.json], "summary": summary])
}
finish()
