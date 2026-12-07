# 23. MoonBit's mutants are turtles', driven as cargo-mutants

Supersedes `0021-moonbit-has-no-mutants.md`.

## Context

Mutants run only on a change, each picked by name (ADR 0006, 0008). ADR
0021 found no mutation tool for MoonBit, so a MoonBit suite ran none, and
with no picks no promotion ratchets its baseline. turtles (mooncakes'
`f4ah6o/turtles`) now mutates MoonBit on the syntax tree of
`moonbitlang/parser` and lists a diff's mutants (`--list --in-diff`), each
with a stable id, without a build. It runs no mutant by name: only by
file, by diff or by operator group.

## Decision

- The MoonBit preset's mutants tool is turtles, at the version `TURTLES`
  in `src/tools.rs` pins, driven by `src/presets/moonbit-mutants.py` (run
  with `uv`) as slimfit drives cargo-mutants, as Python's driver drives
  mutmut (ADR 0017).
- The driver lists through turtles and names each mutant as cargo-mutants
  does, its turtles id last; a mutant in a test is left out.
- It runs the picks itself, as Swift's mutator does (ADR 0020): in a copy
  of the module kept warm under `$SLIMFIT_OUT`, refreshed by `rsync`, an
  unmutated test run first, then per pick the span turtles listed
  replaced, `moon check` (failing: unviable) and every test under 5× the
  unmutated run's time (at least 30s).
- Not slimfit's own token swaps, as Go's and Swift's: turtles' mutants come
  from MoonBit's own grammar, so fewer are junk. If turtles gains a run by
  id, the driver may use it.

## Consequences

- A MoonBit suite is pickable: `check --mutants` lists and runs its
  change's mutants, `check --sample` draws from it, and its promotions
  ratchet as any suite's.
- `slimfit doctor` names `turtles` (and `uv`) for a MoonBit suite; the driver
  refuses a turtles at another version, naming the `moon install` that
  fixes it.
- Each pick runs every test (`mutants_tests = "all"`): moon records no
  test's functions.
- turtles' listing format is read as text; a change to it is a change to
  the driver, held by the pinned version.
