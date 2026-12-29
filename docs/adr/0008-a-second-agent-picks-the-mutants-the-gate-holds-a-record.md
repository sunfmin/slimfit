# 8. A second agent picks the mutants; the gate holds a record that names it

## Context

Mutants run only on a change (ADR 0006), so they must run on each change
that adds source, and a written rule alone was not followed: landings went
without a run. Running every mutant of a change costs too much, since most
of a listing cannot build, and holding each added line to a measured
mutant turned proving red and disagreed between clones. So a few mutants
are picked (ADR 0016 sizes them), and the guarantee that no mutant of the
change survives is given up on purpose.

Who picks matters. The agent that wrote a change picks what its own tests
already hold: none of authors' picks across four repositories survived,
where runs of every mutant had found survivors that mattered.

## Decision

Invariant: **no change that has mutants to pick, or removes tests, reaches
the target without a record of its mutants that names a picker other than
its author**: the picks a second agent made, why, and their outcomes; or
that agent's reason none is worth one. Mutants never run in a gate (ADR
0006).

- **A removed test counts as changed lines.** A deleted or merged test may
  have been the only one to notice a fault on lines others run too, so the
  lines it ran are the change's, and their mutants run against the tests
  left.
- **The picker sees the change, not the author's reasoning**: the diff,
  the candidates and its goal, at the same point in the loop as ever,
  after the change and before landing; never as idle work, which commits
  nothing.
- **The gate reads only the record's two ids**, both given and different.
  It does not judge a pick, ask who the ids are, or which lines a record
  covers: it checks that the step was taken (ADR 0009), from git alone.
- **Nothing to pick needs no record.** Where a change adds source lines and
  no record, the gate lists the change's mutants (nothing builds) and passes
  when there is none, saying so. A failed listing, or one that left out
  mutants it cannot run alone, is not empty. Size excuses no change: picks on
  small ones survive too. (The owner: 「按照你的推荐改。」)
- **Drift shows as a trend.** `slimfit report` tallies the picks' first
  outcomes by who picked beside the unbiased sample's (ADR 0011), so a
  hollow step shows as a picker rate far below the sample's.

## Consequences

- A mutant nobody picked is not run; its survival is not seen. That is the
  price of the decision, paid on purpose; the sample (ADR 0011) measures
  what it misses.
- Each change with mutants to pick costs one more agent call, to read a
  diff and a listing: no build, no test run. One that removes tests also costs,
  on its first listing, a test run of the tree it starts from.
- An author that names itself under two ids passes the gate; only the
  trend shows it.
- A change that only deletes code, or only adds or edits tests, needs no
  record.

How it runs, and the exact rules of the change, the removed tests and the
gate: `slimfit help mutants-scope` and `slimfit help picker`.
