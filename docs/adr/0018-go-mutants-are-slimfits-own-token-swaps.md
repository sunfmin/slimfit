# 18. Go's mutants are slimfit's own token swaps, run by name through `go test -overlay`

## Context

Mutants run only on a change, each picked by name (ADR 0006, 0008). The Go
preset ran gremlins, which can do neither: it takes a git ref rather than a
diff, it cannot run one mutant, and its listing (`--dry-run`) first runs
every test with coverage. It names no function or replacement, and its
code is `internal/`, so no driver can import it. go-mutesting runs every
mutant of a file and cannot run one by name either.

## Decision

- The Go preset's mutants tool is slimfit's own, `crates/slimfit-service/src/presets/go-mutants.go`,
  standard library only, built with `go` on each run. It takes
  cargo-mutants' flags and writes its shapes, as the Python driver does
  (ADR 0017).
- It lists, on the lines a diff adds, the token swaps gremlins makes by
  default (arithmetic, comparison boundary and negation, `++`/`--`, unary
  minus), with no test run.
- It runs each pick through `go test -overlay`, so the tree is never
  written: a pick that does not build is unviable, then it runs the tests
  of the pick's function from slimfit's plan (ADR 0007). Go's coverage
  names no function, so a function's tests are those that ran one of its
  lines.
- A test kills a mutant only if it passes without the overlay (ADR 0007):
  slimfit stands before `go` on PATH, as before `cargo-nextest`.
- Not gremlins under a driver: it would only list, at the cost of a test
  run, and the driver would still need gremlins' swaps to apply a pick.

## Consequences

- The mutator has no third-party code. It depends on the Go toolchain,
  from the version `GO_MUTANTS_GO` in `crates/slimfit-service/src/tools.rs` sets, and
  `slimfit doctor` names `go` for it.
- Its swaps change no type, so a swap the types refuse (`+` on strings)
  is listed, and is unviable if picked.
- A mutant's tests run in one test binary, under the sum of their
  timeouts, not one each.
