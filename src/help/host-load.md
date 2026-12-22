On a busy host everything runs slower by the wall clock: a gate, a mutants run, each mutant's tests. `test_seconds` is CPU time (the `test_seconds` row in `slimfit check --help` says what it counts): waiting for a core does not add to it, but on a host with fast and slow cores (Apple silicon) more of the work lands on the slow ones under load, where the same work takes more CPU time. On one such host the same tree measured 12.0 s at a 1-minute load of 22, against the 8.8 s its baseline kept. So `test_seconds` is a trend and the source of `slow-test` tasks, not a bound: `slimfit check` answers it beside the baseline and never fails on it.

`slimfit doctor` finds `host_busy` when the 1-minute load average (`uptime`) is above {const:BUSY_LOAD} per core (cores: `sysctl -n hw.ncpu` on macOS, `nproc` on Linux). Wall times taken then run high: a gate's, the test command's (`command_seconds` per suite in `.slimfit/out/measurement.json`), and the costs [costs](help:costs) tells you to time.

## A test run inside `--mutants`

`slimfit check --mutants` runs at background priority (rule 2). On a host with fast and slow cores (Apple silicon) such a process runs on the slow ones, where the same work takes more CPU time. It reuses a test run of the same files at a gate's priority, kept in `.slimfit/out/` whatever HEAD is: a gate's run before you commit the change counts. When it finds none it runs the tests itself, and that run's `test_seconds` is not what a gate measures: it holds the run's coverage, failures and which tests ran which function, but not its time. Its `check` answers the suite in `time_unchecked`, not in `test_seconds`. `slimfit ratchet` then times the tests again, at its own priority, keeping the mutants, as a plain `slimfit check` of the same tree does: `test_seconds` is answered, ratcheted and kept in the baseline's `measured` only from such a run. A `measured` with no `test_seconds` says why in `untimed`; one from before baselines said so dropped the time unsaid.

## The limit on a MoonBit suite's unmutated run

turtles first builds and tests a copy of the module with no mutant, and ends each command of that run (`moon check`, and `moon test` twice) at 10 times its `--timeout`. No setting names it: slimfit gives the largest of

- 60 s, turtles' default, so a limit of 600 s at least;
- 60 s times the 1-minute load per core, as the mutants run starts: the copy's build is cold, and slows with the host;
- 3 times what the suite's test command took (`command_seconds` in `.slimfit/out/measurement.json`), so a limit of 30 times that.

A run past it fails the check with no mutant tested, and the fault gives the limit and the command it ended. That is no failing test: run the mutants again when the host is less busy, or with `--fresh`, which times the suite under the load there is now. Each mutant's own limit comes from the unmutated run's time, whatever this one is.
