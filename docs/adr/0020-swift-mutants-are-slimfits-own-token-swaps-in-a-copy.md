# 20. Swift's mutants are slimfit's own token swaps, run by name in a kept copy

## Context

Mutants run only on a change, each picked by name (ADR 0006, 0008). The
Swift preset ran muter, which can do neither: version 16 takes a list of
files, not lines, has no listing that runs no test, and runs every mutant
of those files. Its operators are not addressable one by one, so no driver
can run one mutant through it.

## Decision

- The Swift preset's mutants tool is slimfit's own,
  `crates/slimfit-service/src/presets/swift-mutants.swift`, Foundation only, compiled with
  `swiftc` on each run. It takes cargo-mutants' flags and writes its
  shapes, as Go's mutator does (ADR 0018).
- It lists, on the lines a diff adds, muter's relational and logical swaps
  (`==`/`!=`, `<=`/`>=`, `<`/`>`, `&&`/`||`) and the arithmetic swaps Go's
  mutator makes, with no build. It reads Swift's tokens itself, skipping
  comments, strings and compilation conditions; a swap of one character
  needs space on both sides, so a generic's `<` and a prefix `-` are not
  swapped.
- It runs the picks in a copy of the package kept under `$SLIMFIT_OUT`,
  refreshed by `rsync` before each run, so the copy's build stays warm and
  the package is never written: an unmutated test run first (failing, no
  mutant is tested), then per pick a build (failing: unviable) and a test
  run under 5× the unmutated one's time (at least 30s).
- Not muter under a driver: the driver would have to make muter's
  mutants itself to list or pick one, and then muter adds nothing.

## Consequences

- The mutator has no third-party code. It depends on the Swift toolchain,
  in the language mode `SWIFT_MUTANTS_SWIFT` in `crates/slimfit-service/src/tools.rs` sets, and
  `slimfit doctor` names `swiftc` for it.
- Swift's test run records no test's functions, so each mutant runs every
  test (`mutants_tests = "all"`), not those of its function (ADR 0007).
- The copy's first build is cold. The copy stands for the repository: the
  root copied at its own path under the repository's name, every other
  entry linked to the repository's own. So a relative path dependency
  (`.package(path: "../x")`), a link out of the root, and the root's
  directory name, which SwiftPM takes as a path package's identity,
  resolve as in the test run; a path that leaves the repository does not.
- Its swaps change no type, so a swap the types refuse (`+` on strings) is
  listed, and is unviable if picked.
