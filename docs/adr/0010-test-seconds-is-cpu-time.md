# 10. test_seconds is the tests' CPU time

Supersedes `0003-test-seconds-normalised-by-load.md`.

## Context

`test_seconds` was the tests' wall time, divided by how much a probe thread saw the host's load slow it (ADR 0003). On a host shared with agents the probe missed most of what load does to tests, and unchanged trees failed. CPU time (user + sys) is the work the tests do: waiting for a core does not add to it.

## Decision

`test_seconds` is the CPU time of the tests' own processes, summed, the build left out. It is a trend and a task source and bounds nothing (ADR 0009, point 1): each test's share ranks the slow-test and redundant-test tasks.

- **Per test, where the test command records it.** The Rust preset's runner (ADR 0007) runs each test as a child of its shell and writes the shell's `times`; the build runs outside it. The Go preset does so around its run of each top-level test alone; a package's setup counts in each of its tests, as in a nextest process. The Swift preset does so in a package with Swift Testing tests, less what a process that runs no test spends.
- **Otherwise, the test command's process tree, after a separate build.** slimfit takes `getrusage(RUSAGE_CHILDREN)` around the test command, and a preset whose test command would build has a `build_command` run before it. Gradle runs without its daemon, which is no child of ours. The tree's time is shared out to the tests by their reported durations.

A test's `seconds` stays its wall time: a mutant's timeout per test (ADR 0007) is wall time.

## Options not taken

- **Keep the probe and raise the busy threshold.** The probe's miss grows with load; no threshold holds at the load such a host runs at.
- **Tree CPU with the build in it.** How much of the build a run repeats depends on the cache: a false rise from a cold cache instead of from load.
- **Keep it a hard bound.** Where a host has fast and slow cores, the same work costs more CPU time on a slow one, and load moves work there: an unchanged tree took 12.005 s against a baseline of 8.816 s at a load of 22 (Apple M5 Max, 2026-11-20, `slimfit check`).

- **Swift Testing's tests one at a time in its process** (`SWT_EXPERIMENTAL_MAXIMUM_PARALLELIZATION_WIDTH=1`). Their durations still hold their own waits, so a test that sleeps outranks one that works, and a suite of 439 tests took 38-98 s where it takes 9-20 s.

## Consequences

- A test that waits (sleeps, network, a child it does not wait for) costs no CPU, so `test_seconds` does not show it; the slow-test steps still name sleeps.
- A run at background priority runs on the slow cores, so a test run inside `--mutants` is `untimed`: its time is never recorded.
- Where the tree is measured, the sum is right and a test's share of it follows wall time.
