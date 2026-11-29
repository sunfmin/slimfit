# 1. Coverage is a trend and a task source, not a bound; its noise is absorbed by a slack

## Context

`uncovered_lines` is not always a function of the code: when a suite's tests spawn a binary under llvm-cov, which run reaches a line can depend on timing, so an unchanged tree measures a line apart from run to run. A hard bound on it also rewards a test that runs lines without asserting anything, which only a mutant a second agent picks (ADR 0008) tells apart from a real one; what a hard bound holds is what is cheap and objective (ADR 0009). An AI author drills into such a bound or games it.

## Decision

`uncovered_lines` is a trend and a task source, not a bound: `check` never fails on it, but names the spans a change leaves uncovered for its author to judge; `uncovered` tasks say what a fix is (a fast test that asserts what the lines decide, or deleting them); `ratchet` records it, only tightens it, and refuses to loosen it.

`[check] coverage_slack` (lines, default 1) is the noise band of that trend: a drop counts as an improvement, and is locked in, only past it. The default is 1 because `slimfit init` must hold on a fresh repository with no hand-tuned config, and 1 is the flap seen on an unchanged tree. A suite that flaps more sets a larger value; a deterministic one can set 0.

## Alternatives rejected

- **Keep the bound:** it is what an agent games, and what it rewards is only told apart by a mutant.
- **Measure N times and take the worst:** multiplies the cost of the coverage run, the slow part of a gate, to fix a few lines.
- **Exclude lines seen to flap:** needs per-line history across runs and fresh worktrees, lost when a line moves with an edit. Much more state for the same result.

## Consequences

New uncovered lines land when their author judges them fine, and stay `uncovered` tasks until a test asserts what they decide or they are deleted. Since the baseline keeps the lowest count, a run of rises shows in what each landing measured (`slimfit report`, and a `rising-trend` task), never in a failing check. A real gain within `coverage_slack` is locked in only with the next gain that clears the band.
