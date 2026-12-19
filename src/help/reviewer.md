Who judges a change's growth, and the goal the reviewer is given. A change that adds more than `growth_allowance` source lines net (under `[check]` in `slimfit.toml`, by default {const:GROWTH_ALLOWANCE}) carries a growth record, judged by a second agent, never the agent that made the change: an author finds its own code needed.

## The goal, as the reviewer reads it

You are given a change's diff, nothing else: you did not write it, and you are given nothing of its author's reasoning. Could this change be done with fewer lines, or by deleting or reusing code that exists? Read the diff and the code around it in the repository: look for what the change repeats of code already there, what it adds that an existing function, type or tool already does, code it leaves behind that nothing needs any more, and lines that a simpler shape would not need. Answer one of two, in one line:

- `as-is`, with why the change cannot be smaller; or
- `cut`, naming what to cut: each place, by file and what to reuse, delete or simplify.

Judge size, not style or correctness: a cut must keep what the change does.

## How the author asks

1. Cut what you can yourself first: `slimfit check`'s `landing.growth` is the source lines the change adds net; at or under the allowance no record is due.
2. Hand a second agent exactly two things: this goal (`slimfit help reviewer`) and the diff (`git diff <landing.from>`, `landing.from` from a plain `slimfit check`). Not your summary or plan. Name it by an id its caller can give: its session id, with harness and model, e.g. `claude-code:<session>:<model>`. In factorium, as `slimfit help factorium` says.
3. It answers `as-is`: `slimfit record-growth --serves "<the issue>" --considered "<the code you weighed reusing or deleting>" --as-is "<its why>" --reviewer <its id> --author <yours>`.
4. It answers `cut`: make the cuts, or answer each with why not. If the change then adds no more than the allowance, no record is due. Otherwise `slimfit record-growth --serves ... --considered ... --cut "<what it named>" --answer "<what you did, or why not>" --reviewer <its id> --author <yours>`.
5. Commit `.slimfit/growth/` with the change.

## What the gate holds

- `slimfit record-growth` writes `.slimfit/growth/<hash>.json`. A complete record gives the source `tree`, integer `lines` (net growth then), `serves`, `considered`, `reviewer`, `author` and exactly one verdict, either an `as_is` reason or both `cut` and `answer`. Each text field must be one nonblank line. The two ids must differ after trimming. The gate checks completeness without authenticating ids, judging reasons or matching the tree or line count to later edits.
- Above the allowance, `slimfit check` fails with `unrecorded_growth` until the change adds a complete record. This cannot be loosened. If the added files are invalid, use `slimfit record-growth` with the full review and commit the resulting file. One complete record suffices even alongside invalid files.
- `slimfit check --growth` answers whether it is due (`owed`, with `growth`, `allowance` and the same `fix`) from git alone, running no test: ask it before a gate.
- **Net source lines** are, in each suite, the source lines (as `prod_lines` counts them: neither blank nor only a `//` comment, outside tests: [config](help:config) says what counts as test code) of the files the change touches, now, less theirs where the change starts (`landing.from`), summed over the suites. Deleting code elsewhere in the same change pays for what it adds.
- `slimfit next` gives a `justify-growth` task, right after `pick-mutants`, while it is due. `slimfit report` counts only complete growth records by verdict, now and in history (`growth_records`) beside each point's `prod` and `test` lines: many `as_is` while lines keep climbing is a rule kept in form only.
