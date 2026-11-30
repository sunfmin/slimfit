# 3. test_seconds is normalised by the host's load, measured by a probe

Superseded by `0010-test-seconds-is-cpu-time.md`: `test_seconds` is the
tests' CPU time, and the probe is gone.

## Context

`test_seconds` was the sum of the tests' wall times. On a host shared with
other agents' builds and cargo-mutants, the same suite measured up to twice
its baseline: a red gate said how busy the host was, not that tests got
slower.

Invariant: `test_seconds` flags tests that got slower, not a busy host.

## Decision

While the test command ran, a probe thread spun and compared its wall time
with its own CPU time. The ratio, at least 1, was how much load stretched a
CPU-bound thread; each test's duration was divided by it.

Above a 1-minute load of 0.5 per core the correction was not trusted: a
suite over its bound was reported unchecked, neither violated nor passed.

## Options not taken

- **CPU time of the test command's process tree.** Every preset's test
  command builds first, so it would count the build, and how much depends
  on the cache: a false red from a cold cache instead of from load. ADR 0010
  answers this with a separate build.
- **A probe that sleeps between short slices.** Schedulers raise the
  priority of a thread that has just woken, so it saw a third of the
  slowdown a busy thread did.
- **Re-measure once when over the bound, keep the lower.** Under sustained
  load the second run is as slow as the first.
- **Normalise by the load average.** It counts runnable threads, not the
  share of a core each gets; turning it into a factor needs a model of the
  scheduler.

## Consequences

The probe saw one thread's CPU share, not what load does to tests that run
many threads, spawn processes and spill onto slower cores. On this host,
under the load it runs at most of the day, the correction missed, and so
ADR 0010 replaced it.
