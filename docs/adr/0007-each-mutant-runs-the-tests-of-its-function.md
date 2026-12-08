# 7. Each mutant runs only the tests that ran its function, each under its own timeout

## Context

Under cargo-mutants' defaults a mutant run first runs the unmutated suite,
then every test on every mutant under one suite-wide timeout. On a
factorium change of 17 mutants that took 274s, 78% of it three hanging
mutants waiting out that timeout; with the choices below, the same
verdicts took 69s.

## Decision

- **The test run records which lines and functions each test ran**, from
  a coverage profile per test beside the merged one, which stays unchanged.
- **Each mutant runs the tests that ran its function.** slimfit stands in
  for `cargo-nextest` and passes the real one only those tests. A mutant
  whose function no test ran runs none, and is missed once built.
- **Never fewer tests than a mutant may need.** A test that never runs the
  mutated function cannot fail on it; wherever that is not known, every
  test runs, so the verdicts stay those of every test.
- **Except a test the suite keeps out.** A test of a resource shared with
  the user's own runs (a device pool, a real account) must not run a
  mutated binary. slimfit sets `SLIMFIT_MUTANT` for the mutants run alone;
  `test_args` or the test itself reads it. Not a setting holding a nextest
  filterset: only the Rust preset could read it, and `test_args`, expanded
  for each run, already hold one. A mutant left with no test is missed.
- **A test kills a mutant only if it passes without it, in the same copy.**
  The test run was green in the tree; the copy has no git, nor always the
  gate's environment. Only tests that failed on a mutant run there
  unmutated, each once per run. If none can (a setup script fails), the
  check fails. Not taken: the test run's archived binaries, built in the
  tree: they may start the mutated program.
- **Each test under its own timeout**, a floor plus a factor of its own
  duration: a hanging mutant costs one test's timeout, and the margin
  keeps a test that is only slowed alive.
- **No baseline run, no cold first build.** The test run already showed
  the tree green, and each mutant builds into the test run's own target
  directory, the same path and flags, so only the mutated crates compile.
  Not taken: copying `target` to a new path, which recompiles every crate
  with a build script and those above it; and `--in-place`, as cold, with
  no way to tell the mutant from the suite's files, and a mutation left in
  the tree if the run is killed.

## Consequences

- A mutant costs its build plus the tests that ran its function, at most
  the whole suite; a function nearly every test runs gains nothing.
- The test run pays a profile per test process and an export per test.
- A repository whose own target runner wins over slimfit's records no
  reach, and every mutant runs every test.
- The mutants share the test run's target directory, so they build one
  at a time, and the next test run recompiles the workspace crates.
- An unviable mutant still costs a build; one caught by tests not yet
  seen to pass in the copy, one more.
