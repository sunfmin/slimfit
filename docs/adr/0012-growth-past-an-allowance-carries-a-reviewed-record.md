# 12. Growth past an allowance carries a record a second agent judged; the gate holds the record, never the number

## Context

Nothing in a change's loop asked whether its growth was needed, and repos grew without anyone deciding they should. The owner, 2026-11-21, of a repo at about 113k source and 99k test lines: 「guild 现在有了 22 万行代码。我觉得太多了。不知道他做了什么」.

Line counts can be gamed (ADR 0009). An author tends to find its own additions necessary (ADR 0008). Two ids alone give no evidence of a decision.

## Decision

**Growth past `[check] growth_allowance` requires a complete second-agent review.**

- **Net source lines** count additions less deletions in touched files across all suites (ADR 0008). Tests are excluded.
- **The allowance** defaults to 50. Of slimfit's first 73 landings the median added 22 net and 21 (29%) more than 50: a fix needs no record, and about one landing in three pays one more agent call.
- **A second agent judges**, after the change and before its record, given only the goal (`slimfit help reviewer`, its one home) and the diff. It answers `as-is` with its why, or what to cut, which the author cuts or answers.
- **A complete record** gives the source `tree`, integer net `lines` at review time, `serves`, `considered`, distinct `reviewer` and `author` ids, and exactly one verdict, either an `as_is` reason or both `cut` and `answer`. Every text field occupies one nonblank line. Ids are compared after trimming.
- **The gate.** `slimfit record-growth` writes a complete record under `.slimfit/growth/`, named by its contents so branches merge cleanly. Until the change adds at least one such record, `next` asks for `justify-growth` and `check` fails with `unrecorded_growth`, never loosened. Both distinguish missing records from invalid ones. Completeness is objective (ADR 0009). Later edits may change the tree and line count without invalidating the review.
- **Drift.** `slimfit report` counts only complete records by verdict, now and in history. Steady growth with only `as_is` can signal perfunctory review.

## Options not taken

- **A hard line budget per crate, in a repo's own gate.** It is the bound ADR 0009 refuses.
- **One record for both second agents.** The mutants record and the growth record answer different questions, so a change may owe both.

## Consequences

- The existing format needs no migration. At `7c8edaac`, `git ls-tree -r HEAD .slimfit/growth | wc -l` finds 19 files and `slimfit report --lines-only --points 1` counts all 19 (4 `as_is`, 15 `cut`).
- The ids are not verified, and a reviewer can wave anything through: the step is held, not its rightness.
- A change split into landings under the allowance passes without a record. Each is seen in `report`'s history; a record per landing would cost more than it would catch.
- Without a target, `check` holds no growth, as with mutants (`doctor` finds `no_target`).
