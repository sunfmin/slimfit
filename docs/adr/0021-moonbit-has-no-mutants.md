# 21. MoonBit's suite runs no mutants: there is no mutation tool for it

Superseded by `0023-moonbit-mutants-are-turtles-driven-as-cargo-mutants.md`:
the MoonBit preset drives turtles. What it says of moon's tests and
coverage still holds.

## Context

Mutants run only on a change, each picked by name (ADR 0006, 0008). The
MoonBit toolchain (`moon` 0.1.20261126) ships tests, coverage
(`moon coverage`) and benchmarks, and no mutation testing; none is
published for it either. The Go and Swift presets have slimfit's own
mutators (ADR 0018, 0020), each a program in the language it mutates.

## Decision

- The MoonBit preset sets no `mutants_command`, `mutants_diff_flag` or
  `mutants_pick_flag`. A MoonBit suite is then a suite whose tool cannot
  list a change's mutants: `slimfit check --mutants` refuses it, naming
  the suite; `slimfit check --sample` leaves it out, with a note; a plain
  `slimfit check` and the gate's record of a change's mutants do not ask
  for its mutants.
- No mutator is written here. One like Go's (token swaps on the lines a
  diff adds, run by name in a copy) is its own change.
- moon writes no JUnit: its tests are read from `moon test -v`, a line
  per test (the `moon-test` format), with no time per test. Its coverage
  is `moon coverage report -f cobertura`, read by a Cobertura reader.

## Consequences

- No surviving-mutant task, and no mutants record, for MoonBit code.
- No test has a time of its own: the run's CPU time is shared evenly
  among its tests, so a slow-test task cannot tell one MoonBit test from
  another.
- A suite's own `mutants_command` and flags in `slimfit.toml` still run, as
  for any preset.
