# 9. Hard bounds only for what is cheap and objective; judgment is an agent's, and slimfit checks it was made, not that it is right

Each change to slimfit is weighed against this decision.

## Context

slimfit's users are AI agents, and the tests they keep are AI-written.
Some of what slimfit asks is a number one measurement gives; the rest is
judgment. Certainty about a judgment is not available, and checking each
verdict against ground truth costs more than the loop can pay. A rule that
is only text is not followed at all, and a judgment by the agent whose
work it judges leans toward that work (ADR 0008's context).

The owner, in a control session on 2026-11-19: accept the AI's uncertainty, as long as
it moves things the right way most of the time, not every time. On
2026-11-20: a hard bound is not friendly to an AI, which drills into it
or cheats.

## Decision

1. **Hard bounds only for what is cheap and objective:** a number one
   measurement gives without judgment, the same on the same tree and
   host, and that cannot be raised without the gain it stands for. A
   number the host's load moves (test time, ADR 0010) or one an agent can
   game (uncovered lines: a test that runs lines and asserts nothing, ADR
   0001; line counts: denser code) is a trend and a task source, never a
   bound.
2. **Judgment is an agent's, and its uncertainty is accepted.** Which test
   is redundant and what to do with it (ADR 0006), what to deepen: the
   agent in the loop decides. Which mutants run: a second agent (ADR
   0008). No routine run checks a verdict against ground truth.
3. **slimfit checks that the step was taken, not that it was right:**
   cheaply and mechanically, from a record the change carries or a task
   `next` gives first. Who decided is the caller's word, compared as
   given; slimfit never re-decides a verdict a record holds.
4. **Drift is watched as a trend, not per verdict:** `slimfit report`
   shows what the judgments add up to, and what is measured but not
   bounded, so a person can see whether the codebase is heading the right
   way.

The help's opening says it to the agent: "Your judgment calls are yours;
slimfit checks that you made them, not that they were right."

## Consequences

- A proposed bound on a judgment is refused; what can be held is that the
  judgment was recorded, and, where the author's own leans, that another
  agent made it.
- A proposed check of verdicts belongs outside the loop, in what `report`
  shows over time (ADR 0011).
- Some wrong verdicts land. They are paid for by the trend, not by every
  landing.
