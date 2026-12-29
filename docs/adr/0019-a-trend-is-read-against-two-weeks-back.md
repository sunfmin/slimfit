# 19. A trend is read against two weeks back, and a risen level can be accepted

Amends the `rising-trend` rule of ADR 0001 and ADR 0009 (points 1 and 4).

## Context

A `rising-trend` task read only the last five landings, first to last,
`test_seconds` past `TIME_NOISE` (60%) of the first. Load moves CPU time
nearly that far on an unchanged tree (ADR 0010: 51%), so the threshold
cannot come down, and a slow climb never crosses it inside five landings.

factorium's measured `test_seconds` went from 203-211 s (its first five
landings that measured it, 11-20) to 376-398 s (its last five, 12-03), with
no `test_seconds` task (`git log --first-parent -- .slimfit/baseline.json`).

## Decision

- **Two reads, either one a task.** The last five landings, first to last,
  as before; and the median of the last five against a reference, the
  median of the five from `TREND_DAYS` (14) days before the newest landing
  (from the oldest that measured, in a shorter history). A median takes out
  a landing measured under load, so the thresholds stay. On factorium at
  959e1d9bb6df: 206 s against 379 s, a task; the last five alone are not.
- **14 days**: the span of the evidence (its fast gate's daily means,
  194 s on 11-19, 376 s on 12-03); short enough that a person still
  remembers what the climb bought. A climb stops being one 14 days after
  it stops.
- **A person accepts a risen level**: `slimfit keep <suite>:<metric> --kind
  rising-trend` keeps in `kept_levels` the level the task reads now (the
  higher of the last five's median and the last value). Both reads compare
  against the higher of their start and that level: the task comes back
  once the trend rises past it by its noise.
- **`slimfit report` shows the reference** beside `measured`: `trends`.
- **`slimfit check` compares with it too** (the owner, 2026-12-29: 「按照你的推荐改。」,
  to 「趋势改成和上一次比」). Each trend of its verdict carries `last`, the last
  landing's level, and `reference`, beside `baseline` and `current`: the
  ratcheted best is always passed in a repo that grew, which hides a real
  change. Neither fails a check (ADR 0009).

## Options not taken

- **Lower `TIME_NOISE`.** Over single landings it files tasks on load.
- **The ratcheted best as the reference.** The lowest time ever measured,
  under the least load: noise at one end only.
- **A slope over every landing in 14 days.** A `git show` per landing, and
  no easier to judge than two medians.

## Consequences

- A slow climb is a task within 14 days, naming the reference landings.
- An accepted level never expires; a fall and a climb back within it is
  not shown.
