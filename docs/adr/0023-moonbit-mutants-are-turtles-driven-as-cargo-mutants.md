# 23. MoonBit's mutants are turtles', driven as cargo-mutants

Supersedes `0021-moonbit-has-no-mutants.md`.

## Context

Mutants run only on a change, each picked by name (ADR 0006, 0008). ADR
0021 found no mutation tool for MoonBit, so a MoonBit suite ran none, and
with no picks no promotion ratchets its baseline. turtles (mooncakes'
`f4ah6o/turtles`) mutates MoonBit on the syntax tree of
`moonbitlang/parser` and lists a diff's mutants (`--list --in-diff`), each
with a stable id, without a build. Its 0.5.1 runs no mutant by id; our
fork, sunfmin/turtles.mbt, does (`--only`), proposed upstream as
gpui-mbt/turtles.mbt#55.

## Decision

- The MoonBit preset's mutants tool is our fork of turtles, at the commit
  `TURTLES` in `crates/slimfit-service/src/tools.rs` pins (a `moon install` of its git source),
  driven by its moonbit-mutants.py (run with `uv`) as slimfit
  drives cargo-mutants, as Python's driver drives mutmut (ADR 0017).
- The driver lists through turtles and names each mutant as cargo-mutants
  does, its turtles id last; a mutant in a test is left out.
- turtles runs the picks, by id (`--only`), one at a time (`--jobs 1`),
  each against every test (no `--affected`), under 5× the unmutated run's
  time: it owns the copy of the module, the unmutated run (twice, to find
  unstable tests), `moon check` (failing: unviable) and `moon test`. The
  driver keeps only the listing and the map of turtles' outcomes to
  cargo-mutants'.
- That costs a third more CPU than the driver's own run of the picks did
  (5 picks on trot-cli: 140s against 104s, `/usr/bin/time` over the
  driver), for no source written by slimfit and turtles' double
  baseline. Parallel picks cost the most CPU, the host's bottleneck.
- A test kills a mutant only if it passes without it in the same copy
  (ADR 0007): turtles' unmutated run is in another. slimfit stands
  before `moon` on PATH, as before `cargo-nextest`.
- Not slimfit's own token swaps, as Go's and Swift's: turtles' mutants come
  from MoonBit's own grammar, so fewer are junk.
- When upstream releases `--only`, the pin may move to a mooncakes version.

## Consequences

- A MoonBit suite is pickable: `check --mutants` lists and runs its
  change's mutants, `check --sample` draws from it, and its promotions
  ratchet as any suite's.
- `slimfit doctor` names `turtles` (and `uv`) for a MoonBit suite, and a
  turtles whose `--help` lacks `TURTLES_BUILD` (every build's `--version`
  is 0.5.1); the driver refuses one, naming the `moon install` that fixes it.
- slimfit finds `moon` and `turtles` where their installers put them, after
  PATH (`Preset::tool_dirs`), not each repo's gate or a daemon's PATH: a
  promotion's listing is run with no line of the repo's to set one.
- turtles removes its copies in /tmp as it ends, but not when it is killed:
  slimfit removes those whose maker has ended, before and after each
  command that runs turtles, and keeps a running one's.
- Each pick runs every test (`mutants_tests = "all"`): moon records no
  test's functions.
- turtles' listing format and report are read as text and JSON; a change
  to them is a change to the driver, held by the pinned commit.
- turtles' `killed_by` goes only to the driver's log: cargo-mutants'
  outcomes hold none.
