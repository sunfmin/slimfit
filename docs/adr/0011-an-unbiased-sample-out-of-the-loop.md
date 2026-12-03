# 11. An unbiased sample of landed changes' mutants, out of the loop

## Context

Picks made by the agent that wrote a change lean toward what its tests
already hold: of 110 such picks across four repositories, 0 survived,
where runs of every mutant found survivors (ADR 0008). Even a second
agent's picks are a judgment, and need a measure beside them. ADR 0009
says where a check of verdicts belongs: outside the loop, in what
`report` shows over time. The owner asked for one (slimfit#55).

## Decision

- **Where it runs.** At a promotion of a repo that sets `mutants_target`
  (ADR 0015), where the mutants of a range already run and `.slimfit/` is
  committed: `slimfit check --sample <N> --target <mutants_target>`,
  beside the promotion's picks, at their background priority. Refused
  without `mutants_target` or against another branch: such a repo has no
  sample. Felix approved this on 2026-12-03 ("都按照你的改法改"); a sample
  on the idle line, whose record needed an issue of its own to reach git,
  cost more than it found (evidence: slimfit#172, comment "Evidence of
  slimfit#172").
- **The draw.** From the mutants of the source lines of the range
  (`--target`'s change: from HEAD's merge base with the branch, never
  before `mutants_from`). Names a record added in the range picked, and
  those the same run picks, are left out, compared without their line and
  column. The draw is uniform, by SplitMix64 seeded with the hash of HEAD's
  commit: the same tip draws the same, so nobody can draw again for a
  better result.
- **The run.** The drawn mutants run as picks run (ADR 0007: each with its
  function's tests). 2N are drawn and run in one run; the sample is the
  draw's first N that build, with those before them that did not, and the
  shim builds none once N drawn before it have built. Where no shim runs,
  the first N run alone, none replaced.
- **Field deletions.** cargo-mutants 27 runs every field deletion on the
  lines of its `--in-diff`, whatever `-F` says, so a run is given one line
  of each mutant it runs, one no other field deletion touches, and a
  mutant with no such line is not drawn.
- **What it answers.** `check`'s `sampled`: each survivor as a
  `surviving-mutant` task with `evidence.source = "sampled"`, which the
  promotion's worker answers as a pick's (a fast test, simpler code, or
  `keep --mutant` when equivalent). `slimfit ratchet --target` writes the
  record to `.slimfit/samples/<tip>.json`, committed with the promotion's
  record of mutants. `next --sample` draws nothing and says so in `notes`,
  so an idle line that gives it runs unchanged.
- **Never a bound.** No bound reads a sample, and no record's verdict is
  re-decided (ADR 0006, 0008, 0009 stand).
- **The tally.** Each `report` history point has `mutants_survival`, a
  map from the source that chose the mutants to `{ran, survived, rate,
  unviable}`, over the records and samples committed by then: `picker`,
  `author` and `sampled`.

## Consequences

- A repo without `mutants_target` has no sample; one that wants it sets
  `mutants_target`.
- The sample costs no issue of its own: it lands with the promotion.
- The sample is a set of names drawn at one tip, run once there: a run of
  the same tip again answers its first run.
