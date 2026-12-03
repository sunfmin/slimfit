# 18. A trend is read against two weeks back, and a risen level can be accepted

Amends the `rising-trend` rule of ADR 0001 and ADR 0009 (points 1 and 4):
how a run of rises in `uncovered_lines` or `test_seconds`, which no bound
holds, becomes a task.

## Context

A `rising-trend` task read only the last `TREND_LANDINGS` (5) landings,
first to last, `test_seconds` past `TIME_NOISE` (60%) of the first. Load
moves CPU time nearly that far on an unchanged tree (ADR 0010: 51% the
most seen), so the threshold cannot come down; a slow climb then never
crosses it inside five landings. factorium's measured `test_seconds`
went from 203-211 s (its first five landings that measured it, 11-20) to
376-398 s (its last five, 12-03), 153 landings, with no `test_seconds`
task and no five-landing window past 60% (`git log --first-parent -- .slimfit/baseline.json`, each
landing's `measured.rust.test_seconds`).

## Decision

- **Two reads, either one a task.** Over the last five landings, first to
  last, as before; and from a reference to now, each the median of five
  landings: now the last five, the reference the five from `TREND_DAYS`
  (14) days before the newest landing (the first five that measured the
  metric from the last landing that old; from the oldest, in a shorter
  history). A median of five takes out a single landing measured under
  load, so the noise thresholds stay as they are (`TIME_NOISE`,
  `coverage_slack`). On factorium at 959e1d9bb6df: 206 s against 379 s,
  84%, a task; the last five alone, 377 -> 398 s, are not.
- **14 days**: the span of the evidence (factorium 11-19 to 12-03, its fast
  gate's daily means 194 s -> 376 s); long enough to hold many landings of a busy
  repo, short enough that a person still remembers what the climb bought.
  The reference moves forward with the landings, so a climb read once
  stops being one 14 days after it stops.
- **A person accepts a risen level**: `slimfit keep <suite>:<metric> --kind
  rising-trend --reason "<what it bought>"` keeps in the baseline's
  `kept_levels` the level the task reads now (the higher of the last five's
  median and the last landing's value). Both reads then compare against
  the higher of their own start and that level, so the task stays away
  until the trend rises past the level by its noise, then comes back.
- **`slimfit report` shows the reference** beside `history`'s `measured`:
  `trends`, per suite and metric, `reference`, the landings it is the
  median of, `now`, `accepted` and `past` (what `now` must pass).

## Options not taken

- **Lower `TIME_NOISE`.** Load on an unchanged tree reaches 51%; a lower
  threshold over five single landings files tasks on load.
- **The ratcheted best as the reference.** It is the lowest time ever
  measured, often under the least load: noise at one end only, and a
  level a person accepted could never stand in for it without a second
  record anyway.
- **Every landing in 14 days, regressed.** One `git show` per landing, and
  a slope is no easier to judge than two medians.

## Consequences

- A slow climb is a task within 14 days of passing the noise, naming the
  reference landings, so its reader can `git log` between them.
- An accepted level holds until the trend passes it; nothing expires it.
  A trend that falls back and climbs again within the level is not shown.
- Reading the reference costs up to five more `git show`s per `next`.
