# 11. An unbiased sample of landed changes' mutants, out of the loop

## Context

Picks made by the agent that wrote a change lean toward what its tests already hold: of 110 such picks across four repositories, 0 survived, where runs of every mutant found survivors (ADR 0008). A second agent's picks are a judgment too, and need a measure beside them. ADR 0009 puts a check of verdicts outside the loop, in what `report` shows over time.

## Decision

- **Where it runs.** At a promotion of a repo that sets `mutants_target` (ADR 0015), beside the promotion's picks: `slimfit check --sample <N> --target <mutants_target>`. Any other repo has no sample. Felix approved this on 2026-12-03 ("都按照你的改法改").
- **The draw.** Uniform, from the mutants of the source lines of the promotion's range, less those picked in it, seeded with the hash of HEAD's commit: the same tip draws the same, so nobody can draw again for a better result.
- **Which mutant was picked.** The one picked, not its look-alikes: leaving out every mutant of its file and change hides the mutants beside a pick from the measure. A record's pick is followed by git from its record's commit; where its line was rewritten since, its look-alikes are left out, and the answer names them.
- **The run.** As picks run (ADR 0007). 2N are drawn, and the sample is the first N that build, with those before them that did not; where no shim can stop the builds there, the first N run and none is replaced.
- **Field deletions.** cargo-mutants 27 runs every field deletion on the lines it is given, whatever its name filter says. So a run is given one line of each mutant, one no other field deletion touches, and a mutant with no such line is not drawn.
- **What it answers.** Each survivor is a `surviving-mutant` task the promotion's worker answers as a pick's. `slimfit ratchet --target` writes the record to `.slimfit/samples/<tip>-<from>.json`, named by both ends of its range, since two ranges may end at one tip, committed with the promotion's record of mutants.
- **Never a bound.** No bound reads a sample, and no record's verdict is re-decided. `report` sets the sample's survival beside the picks' (`mutants_survival`).

## Options not taken

- **A sample as idle work.** Idle work commits nothing, so each record needed an issue of its own to reach git: 83 such issues in two weeks took about 37 hours, and 80 of them landed only `.slimfit/` (2026-12-03, `git diff --numstat` of each landing).

## Consequences

- The sample costs no issue of its own: it lands with the promotion.
- A run of the same tip again answers its first run.
