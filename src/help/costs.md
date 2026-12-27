What each command costs, and how to measure that before placing slimfit in a repo's gates.

| Command | Cost |
|---|---|
| `slimfit check`, `slimfit next`, `slimfit ratchet`, `slimfit report` | one instrumented test run, about 1.5× a plain one (Go's, which also runs each top-level test on its own, more: see below); none while the working tree is unchanged since the last measurement (`--fresh` measures again) |
| `slimfit record-rethink` | reads the scopes and their records without a build or test run |
| `slimfit keep` | the measurement of this tree, cached or one instrumented test run, as above; no mutant |
| `slimfit report --lines-only` | no test run and no build: it reads HEAD's files, and those of the history's points, from git |
| `slimfit doctor` | no test run and no build: it reads `slimfit.toml`, the baseline and factorium's gates, and finds the tools by name |
| `slimfit init` | one instrumented test run, always; no mutant |
| `slimfit check --mutants` (no name) | no test run and no build: the mutation tool lists the change's mutants from its diff (under a second on slimfit), in a Rust suite after its own names for the files (1.0s more on a large workspace); a change that removes tests also measures the tree it starts from, once (one instrumented test run, its build cold, in a tree made for it and removed once measured), then reuses that measurement |
| `slimfit check --sample <N> --target <mutants_target>` | the check's run, plus the mutation tool's listing of the promotion's range, its first build, and a build and a test run per drawn mutant it builds, N viable ones of {const:SAMPLE_DRAWN} × N drawn, in one run: at a promotion only, at background priority (see [the sample](help:sample)); on slimfit, {const:SAMPLE_COST} |
| `slimfit check --mutants <name>...` | the test run (none when this tree's test run is cached), plus the mutation tool's first build, then a build and a test run per pick, as many as the picker sized to the change ({const:DIFF_LIMITED}); a suite whose tool cannot run a mutant by name is left out (see [mutants scope](help:mutants-scope)). {const:REACHED}: the test run is only the tests that ran the mutant's function, none when no test did, and the mutation tool runs no unmutated baseline first. The first build is the one cost that does not follow the number of picks (see below) |

`next`, `ratchet`, `report` and `keep` run no mutant: they read the cached `check --mutants <name>...` of the same tree, which is the one way mutants run. `next` lists the change's mutants for a pick-mutants task, as `check --mutants` with no name does.

No command mutates the whole codebase or every mutant of a change: what a mutants run costs grows with the picks, never with the size of the codebase or of the change. A test run stops at a mutant's first failing test, so a caught mutant costs less than a missed one.

With [automatic rethink](help:rethink) enabled, the first listing that includes rethink and each explicit `next --more-scenarios` can also run up to {const:LISTED_PER_KIND} selected MoonBit tests per suite, each with its own coverage report. These runs are outside the suite timing. No eligible scenario costs an extra run until listed.

A suite's test run is its `build_command`, then its `test_command`, once each ([config](help:config) says what a preset's run); the suites of a repo run one after another, never side by side, so their times add up.

## One measurement, in another worktree too

{const:CACHE_PITFALL}

Neither file names the directory it was measured in. So a gate's measurement stands for idle work's, or any other run's, in another worktree or clone of the same files:

- Copy `.slimfit/out/timed.json` alone. It is reused wherever every file git does not ignore, `.slimfit/` left out, has the same path, contents and mode, and `slimfit.toml` (one of them) so names the same suites; the commit may differ. `next`, `check`, `ratchet` and `report` then run no test. It brings no mutants: those are in `measurement.json`, which needs the same HEAD too.
- Copy it out after the gate is green, and in before the command that would measure. A `timed.json` of other files is passed over and the tests run, so a copy of another tree costs time, not a wrong answer.
- Keep it under a name that holds what slimfit does not see: the versions of slimfit and of the toolchain.

On a repo with a MoonBit and a Swift suite, `slimfit next --all` in a fresh worktree took 1953s, and 2s with its gate's `timed.json` copied in, for the same tasks.

## Each test's own run

Redundant-test tasks need the lines each test ran. Rust's test run records them as it runs (nextest runs each test in a process of its own). Go's runs every package once, as `go test` does, then each top-level test again on its own, from its package's test binary built with coverage, packages in parallel at background priority: its coverprofile is the test's lines, and its CPU time the test's own (so a package's setup, `TestMain` and `init`, counts in each of its tests). Measured at host load 20-25 on 18 cores, wall seconds of the plain run (`go test -count=1 -json -coverprofile ./...`, before the preset counted every package's lines with `-coverpkg=./...`) against the preset's whole test command:

| Repo | Tests | Plain | Plain and each test | CPU: the plain run's `go test` → the tests' own runs, summed |
|---|---|---|---|---|
| slimfit's Go sample | 4 | 0.80-1.27s | 1.72-1.92s | 0.33 → 0.01s |
| cobra 1.8.0 | 259 | 0.33-0.36s | 4.17-4.60s | 0.58 → 1.52s |
| excelize 2.10.1 | 424 | 23.3-32.3s | 84.2-94.6s | 25.5 → 46.8s |

Excelize's tests are all in one package, so its runs of each test are one after another. Each test's binary is built with coverage of every package of the suite (`-coverpkg=./...`), so a test's lines include those it runs in other packages. Against binaries that counted their own package only, at host load 23-32 on 18 cores, the preset's whole test command took on cobra (2 packages) 8.58-9.37s against 6.40-7.95s, the tests' own runs 2.56-2.96 CPU seconds against 2.16-2.72s; on slimfit's Go sample 1.83-2.17s against 1.97-2.27s; on excelize (one package: nothing more to count) 99.5s against 127.6s, one run each. Python's test run records them as it runs: coverage.py keeps each line with the tests that ran it (`--cov-context=test`), read once after pytest exits; on slimfit's Python sample (4 tests, at host load 8-11) the preset's test command took 0.89-1.12s against a plain `uv run pytest`'s 0.71-0.97s. Time `slimfit init` on the repo before placing `slimfit check` in a gate.

Swift's runs each test again too, in a package with Swift Testing tests ([config](help:config) says how). On rollmind (439 tests, 18 cores, host load 27-33) those runs took 8-15s beside a plain `swift test` of 9-20s, and about 60 CPU seconds, some 0.05 of them each process's start. On a sample of 6 tests, one of which works for 0.6s and the others wait, the whole test command took 5-7s against 3-6s for `swift test` and the coverage alone.

## The first build

A mutation tool builds its mutants in a copy of the tree. Its first build compiles whatever that copy cannot reuse; each later mutant recompiles only what it changed (on factorium 1-5s; about 20s for the first that compiles, which links the test binaries).

- Rust: cargo-mutants' copy has no `target`, so its first build compiled every dependency: 94-115s on factorium, half of a 226s run of 17 mutants. The preset builds each mutant as the test run built (`cargo llvm-cov show-env`) into the test run's own target directory, so only the mutated crates compile: 9-11s, and the run took 126-136s. Copying `target` into the copy (`--copy-target`) gains nothing, since a target directory at a new path recompiles every crate with a build script; mutating in place (`--in-place`) builds cold too, and leaves the shim no unmutated tree to find the mutant by, so every mutant runs every test (335s). The next test run then recompiles the workspace's own crates once (35s on factorium), as it would after any edit. cargo-mutants copies only the suite's `root`, and rewrites to absolute only the paths of that root manifest's own `[dependencies]`, `[patch]` and `[replace]`; so when a manifest of a suite whose root is not the repository's (`root = "cli"`) names a path dependency outside that root anywhere else (a member's `path = "../../modules/x"`, or `[workspace.dependencies]`), slimfit has cargo-mutants make its copy beside the root, in the root's parent (its `TMPDIR`), so each such path reaches the same crate at the same path as in the test run, which stays fresh in the warm target. While the run lasts the copy, `cargo-mutants-<root>-*.tmp`, sits in that directory, and each mutant's tests get that directory as their `TMPDIR`; a run killed before it ends can leave it there, to delete by hand. A suite at the repository's root whose path dependencies leave the repository is copied as before, and its mutants cannot build. When such a crate outside the root reaches back into it (`../modules/m` naming `../../cli/crates/abi`), a copy of the root, beside it or not, would hold a second `abi` beside the one `m` still reaches, and cargo refuses the two: slimfit then makes `tree` in the suite's run directory, which stands for the repository: the root and each crate outside it that the workspace reaches copied at their places (the files git lists, and the root's `Cargo.lock`), every other entry a link to the repository's own (a workspace's manifest, data a test reads by `../`); the build keeps the test run's target directory (`CARGO_TARGET_DIR`, `target` in the root unless set), and cargo-mutants mutates that copy in place (`--in-place`), so `m` builds against the mutated `abi`. Those crates rebuild at their new path, once per run. A mutant whose build nextest ends because cargo could not load the workspace (its exit 102: a lockfile or manifest error) fails the run with cargo's error, rather than count it unviable.
- Python: mutmut builds nothing; the driver copies the tree's files and mutmut runs the picks there, each with only the tests that ran its function, after one run of every test (its stats) and one of those the picks need. On slimfit's Python sample, `slimfit check --mutants` with two picks took 2.2s, and its listing alone 0.3s (no test runs).
- Go: slimfit's mutator is built from source on each run (cached by `go` after the first), and each pick builds its package with the mutant through `go test -overlay`, then runs only the tests that ran its function, without copying the tree. On slimfit's Go sample at host load 13-15, `slimfit check --mutants` with two picks took 1.5s, and its listing alone 0.3-0.8s (no test runs; the first builds the mutator).
- Swift: slimfit's mutator is compiled on each run (about 1s), and the picks run in a copy of the package kept under `.slimfit/out/`, refreshed before each run, so its build stays warm from run to run: its first build is cold. That copy, `swift-mutants-tree` in the suite's run directory, stands for the repository (git's top level, or the root outside git), so what the suite reaches outside its root resolves as in the test run: the root's files (without `.build`, `.git`, `.slimfit`) are copied at the root's own path under the repository's own name, and every other entry on the way is a link to the repository's own. A `../<pkg>` path dependency in `Package.swift` and a link out of the root (`Sources/X` to `../../../other/Sources/X`) reach the same files, and SwiftPM, which names a path package by its directory, names the root's package as in the test run (a package inside the root that depends on `../..`). A path that leaves the repository is not linked. Each run first runs every test unmutated, then builds each pick and runs every test on it (Swift's test run records no test's functions), each under 5× the unmutated run's time, at least 30s. On slimfit's Swift sample at host load 8-12, `slimfit check --mutants` with two picks took 18-21s, the copy's first build included, and its listing alone 0.7s (no test runs).
- The other presets' first builds are not measured: time one `slimfit check --mutants <name>` on a small change.

## A test that fails on a mutant

A Rust, MoonBit or Go test kills a mutant only once it has failed on it twice and passed where the mutants run with no mutant (see [mutants scope](help:mutants-scope)). cargo-mutants' baseline, which would run every Rust test there first, stays skipped: only the tests that failed on a mutant run again, on it and then with the mutant taken out. The numbers below were taken before the second run on the mutant, which every mutant a test fails on now costs too: no build, and the failed tests once more, a hanging one to its timeout again (in MoonBit their packages, unless one alone failed; in Go one `go test` of each).

- Unmutated, a killed mutant costs one more build and the tests that failed on it again; nothing when one of them already passed unmutated in this run. A mutant no test fails on costs nothing more. On slimfit, at host load 117-199, three killed picks in a 131s run added 29s (1.0s of build, and its slowest test again, 27.4s), 2s and 0s.
- The first Rust mutant that a test fails on with or without it costs two more builds, and the tests not yet run on it; later mutants leave that test out.
- A killed MoonBit mutant costs one more build and one failed test alone, of the mutant's own package when one failed there; the packages of the failed tests too when that one does not pass; nothing more when a failed test already passed unmutated in this run. When moon ends with no failed test named (a test program that crashes, a run past its limit), every test runs once more unmutated; later such mutants cost nothing more once that run has ended by itself. On trot-cli (96 tests), five picks, four of them killed and one of those naming no test, took 397 CPU seconds against 359 without the rule, nearly all of it that one.
- A killed Go mutant costs a `go list` of its package and one `go test` without the overlay of each failed test alone, until one passes; only the `go list` when a failed test already passed so in this run. The first that a test fails on with or without it costs another `go test` on the mutant, of the tests not yet run on it. On regexp2 (a copy of v1.11.2), five picks, three of them killed, took 9.3-10.3s, the test run included, against 8.9-9.7s without the rule, at host load 26-43.

## A mutant that hangs

A mutant can make a test loop forever (`+=` to `*=` in a loop). Such a mutant counts as caught, but it costs whatever ends the test:

- Without a timeout per test, the mutation tool's own timeout for the whole test run: cargo-mutants sets it from its unmutated baseline run (5× that run; 71s on factorium, so 3 hanging mutants were 213s of a 274s run), or 300s when that run is skipped.
- {const:REACHED}: each test has its own timeout, {const:TIMEOUT_FLOOR}s plus {const:TIMEOUT_FACTOR}× its duration in the test run (`seconds` in the tests report), and the hanging test is ended then: on factorium 20-24s (tests of about 3.4s) instead of 71s, for the same verdicts. Only the tests that ran the mutant's function run at all, so a hang in one costs that test's timeout, not the suite's. Go's mutator gives its one `go test` of them the sum of their timeouts.

## A mutant that allocates without end

A mutant that allocates as it loops could take the host's memory before its time is up. In a Rust, MoonBit or Go suite, a mutant's tests may together hold `mutants_memory` MiB (in the suite's table in `slimfit.toml`; {const:MUTANTS_MEMORY} unless set): the test tool's builds are not counted, what a test or a setup script builds itself is. Past it, they and all they started are ended, within a fraction of a second, and the mutant counts as caught, as one that hangs does. The suite's `mutants.log` (cargo-mutants' own logs in a Rust suite, `mutants.out/log/`) says `past the suite's mutants_memory`.

- The same tests then run once more with no mutant. If they pass the bound there too, the memory is the tests' own: the mutant survives, and `failing_unmutated` names `the test run itself (exit {const:MEMORY_EXIT}, …)`. Raise `mutants_memory` then.
- Python and Swift suites have no such bound, nor does a Rust suite with no `cargo-nextest` for slimfit to stand before: there only the time bounds a mutant.
- Reading their memory takes about 0.005 CPU seconds per second the tests run (20 processes, on an Apple M5 Max).

## Before adopting slimfit on a repo

Time `slimfit init` (one instrumented test run; it runs no mutant). Then place slimfit from that number: `slimfit check` in the gate in place of the project's own test run; `slimfit check --mutants <name>...` run by the agent on its picks of its own change, at background priority, before it ratchets; never in a gate, not as idle work (see [mutants scope](help:mutants-scope)). A change's picks cost the first build plus their count (the picker's, sized to the diff: see [the picker](help:picker)) × one build and one test run (a test run is at most `test_seconds`, and only the tests that ran the mutant's function). [Setting up in factorium](help:factorium) shows one such placement.

## Don't compete with other heavy work

Measure on a quiet host, or at background priority (`nice -n 19 slimfit ...`; in factorium, `factorium worker exclusive --background -- slimfit ...`) so builds, gates and other projects' mutants go first. See [host load](help:host-load).
