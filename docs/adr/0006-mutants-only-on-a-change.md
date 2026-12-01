# 6. Mutants only on a change; redundant tests from per-test coverage

## Context

A run over every mutant cannot finish on a codebase of any size: on
factorium a full `slimfit check --mutants` had 1960 mutants, each running
all 213 tests, and was killed after hours. A change's mutants take minutes
(389s and 511s on two real changes). The owner decided (control
session, 2026-11-18 and 2026-11-19): slimfit loses the ability to run all
mutants, keeps only what finishes fast, and finds redundant tests another
way, with no mutants.

## Decision

- **No run mutates the whole codebase.** The only mutants run are a
  change's, in the lines it adds and the lines its removed tests ran, and
  of those only the ones a second agent picks (ADR 0008). Their number
  follows the change, never the codebase, so no mutant count is kept.
- **No kill matrix.** Nothing reads which tests killed a mutant, so the
  test run of a mutant stops at its first failure and only each mutant's
  status is read.
- **Coverage proposes.** Coverage alone is too coarse (many tests reaching
  only what another reaches still check a branch of their own), and a
  model judging from test text alone over-flags. So slimfit proposes, from
  each test's covered lines (ADR 0007), a test whose lines are a subset of
  another's, or overlap another's heavily once the lines most tests of its
  binary run (shared setup) are left out.
- **The agent decides each candidate on its assertions.** It maps each of
  the candidate's assertions to one that checks the same outcome on the
  same setup, then deletes it (all map), merges it into the other test
  (setups compatible, so the setup is paid once), or keeps it (setups
  conflict, or a merge would hide which behaviour failed). A delete or
  merge owes picks over the lines the test ran (ADR 0008).
- **A keep is recorded with the test's hash**, so any edit to the test
  brings it back as a candidate.

## Consequences

- No command can run for hours on a codebase's size. A large change still
  costs its own picked mutants.
- What a deleted test killed in unchanged code is seen through the picks
  over the lines it ran, not every mutant of them. A test changed in place
  is not seen by the mutants of unchanged code.
- A suite whose tool cannot be given a diff and a mutant's name runs no
  mutants; a preset without per-test lines gets no redundant-test task.
