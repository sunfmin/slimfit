# 24. MoonBit coverage counts only `moon test`'s own processes, and its uncovered task says so

## Context

A MoonBit suite's coverage is `moon test --enable-coverage`'s (ADR 0021).
Some MoonBit tests reach code by building the program (`moon build
--target native cmd/main`) and running it, as a user would. The lines that
run only there were reported as running under no test, and an uncovered
task asked for a second test of what was tested.

An instrumented MoonBit program writes no coverage file. On exit it prints
its counters into its own stdout, between `----- BEGIN MOONBIT COVERAGE
-----` and `----- END MOONBIT COVERAGE -----`. `moon test` reads that block
from the stdout of its own test processes (`core/coverage/coverage.mbt`'s
`end`; a `moon build --target native --enable-coverage` program, run with
moon 0.1.20261126, printed the block and left no file). To count a program a test
starts, slimfit would have to:

- get the program built instrumented, though the test runs a plain `moon
  build` itself, which slimfit cannot change without changing the repo's
  tests, and
- take the block out of the program's stdout before the test reads it.
  The tests that start the program parse that stdout (one JSON object), so
  the block breaks every one of them.

## Decision

- The preset does not try to count those runs. Its coverage stays
  `moon test`'s, its report and its `uncovered_lines` unchanged.
- `Preset::coverage_misses_programs_tests_start` holds that fact, true for
  MoonBit alone. For such a suite, an `uncovered` task's summary says the
  span "runs in no test's own process", not "runs under no test". Its steps
  start by looking for a test that starts the built program and asserts
  what the lines decide. Where there is one, the span is kept, naming that
  test. Where there is none, the steps are the same as every other
  suite's.
- Every other preset's task words are unchanged.

## Consequences

- An agent on such a span reads the program's tests before writing a new
  one, and a kept span names the test that holds it.
- MoonBit's `uncovered_lines` still counts these lines. Only a kept span
  takes one out of the tasks.
- If moon ever writes a running program's counters somewhere other than
  its stdout (a file, an environment variable naming one), this decision is
  revisited.
