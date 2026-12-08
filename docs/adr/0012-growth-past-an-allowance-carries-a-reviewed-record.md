# 12. Growth past an allowance carries a record a second agent judged; the gate holds the record, never the number

## Context

Nothing in a change's loop asked whether its growth was needed, and repos grew without anyone deciding they should. The owner, 2026-11-21, of a repo at about 113k source and 99k test lines: 「guild 现在有了 22 万行代码。我觉得太多了。不知道他做了什么」.

A hard line bound is refused by ADR 0009, point 1: lines can be gamed (denser code). Its point 3 allows what is wanted instead: slimfit checks that a step was taken, not that it was right. And as with picking mutants (ADR 0008), an agent asked whether its own code was needed says yes.

## Decision

Invariant: **no change that adds more than `[check] growth_allowance` source lines net reaches the target without a growth record that names a reviewer other than its author.**

- **Net source lines**: those of the files the change (ADR 0008) touches, now, less theirs where it starts, over all suites. Code it deletes pays for what it adds. Test lines are not counted: fewer, stronger tests are the other tasks' business.
- **The allowance** defaults to 50. Of slimfit's first 73 landings the median added 22 net and 21 (29%) more than 50: a fix needs no record, and about one landing in three pays one more agent call.
- **A second agent judges**, after the change and before its record, given only the goal (`slimfit help reviewer`, its one home) and the diff. It answers `as-is` with its why, or what to cut, which the author cuts or answers.
- **The record** is a file in `.slimfit/growth/` that `slimfit record-growth` writes, named by the hash of its contents, so branches merge without a conflict.
- **The gate.** `check` fails with `unrecorded_growth`, never loosened, until the change adds a record whose `reviewer` and `author` are given and differ. It reads nothing else of it: not the verdict, the cuts, nor which lines it covers.
- **Drift shows as a trend.** `slimfit report` counts the records by verdict beside its line counts: lines that keep climbing while every record says `as_is` are a review kept in form only.

## Options not taken

- **A hard line budget per crate, in a repo's own gate.** It is the bound ADR 0009 refuses.
- **One record for both second agents.** The mutants record and the growth record answer different questions, so a change may owe both.

## Consequences

- The ids are not verified, and a reviewer can wave anything through: the step is held, not its rightness.
- A change split into landings under the allowance passes without a record. Each is seen in `report`'s history; a record per landing would cost more than it would catch.
- Without a target, `check` holds no growth, as with mutants (`doctor` finds `no_target`).
