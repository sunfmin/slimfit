What `slimfit.toml` sets, what each language's preset fills in, and what the test run then runs. `slimfit init` writes the file; every field past `name` and `preset` is optional, and one you set replaces the preset's whole value. A field this page does not name, a misspelt one included, is ignored without a word. `slimfit init --dry-run` answers each suite with its preset filled in (`suites`, its scripts in full), at the cost of a test run.

```toml
[check]
target = "origin/main"

[[suite]]
name = "cli"
preset = "rust"
root = "cli"
test_args = "--profile ci"

[[suite]]
name = "server"
preset = "go"
root = "server"
```

## `[check]`

| Field | What it sets |
|---|---|
| `coverage_slack` | the lines `uncovered_lines` may fall by and still count as unchanged, so `slimfit ratchet` locks in no line whose coverage comes and goes with timing (default {const:COVERAGE_SLACK}) |
| `target` | the branch changes land on (unset: found as [mutants scope](help:mutants-scope) says) |
| `growth_allowance` | the source lines a change may add net without a growth record (default {const:GROWTH_ALLOWANCE}; see [the reviewer](help:reviewer)) |
| `mutants_target` | the branch the record of mutants is held at, in place of `target` (see [what the gate holds](help:mutants-scope)) |
| `before_make` | the command that makes the tree a change that removes tests starts from (see [mutants scope](help:mutants-scope)) |
| `before_remove` | the command that removes that tree |

## `[[suite]]`

`inline_tests` is the preset's alone: `slimfit init` answers it, `slimfit.toml` does not set it.

| Field | What it sets |
|---|---|
| `name` | the suite's name, its own: the key of its numbers, and its directory in `.slimfit/out/` |
| `preset` | its language, as the presets below name it |
| `root` | its directory in the repository (default `.`): its commands run there, and its globs and relative report paths start there |
| `setup` | a shell line each of its commands runs first, in the same shell, such as `". scripts/moon-path"` to put the repo's own toolchain on PATH (default empty: none); see below |
| `sources` | globs of its source files |
| `tests` | globs of its test files; a file both match is a test |
| `excludes` | globs of files it counts as neither: vendored, generated, fixtures |
| `inline_tests` | whether tests sit inside source files (Rust's `#[cfg(test)]` items, MoonBit's `test` blocks) |
| `build_command` | run first, so the tests' CPU time leaves the build out; empty when the test command builds for itself |
| `test_command` | runs the tests once, with coverage, and writes the reports below |
| `test_args` | arguments to the test runner, such as a profile, a filterset or a feature; only the {const:TEST_ARGS_READERS} presets read them, see below |
| `tests_report` | the tests and their outcomes: a `format` (`junit`, `go-test-json`, `moon-test` or `xcresult-tests`) and a `path` |
| `coverage_report` | the lines that ran: a `format` (`lcov`, `go-cover`, `jacoco` or `cobertura`) and a `path` |
| `reach_report` | which functions and lines each test ran, where the test run records it; an empty `path` when it does not |
| `mutants_command` | the mutation tool's command, to which slimfit adds its flags |
| `mutants_report` | the mutants' outcomes: a `format` and a `path` |
| `mutants_diff_flag` | the flag that limits the mutation tool to the lines of a diff; empty when it has none |
| `mutants_pick_flag` | the flag that runs one mutant by name; empty when it has none (a suite lacking either flag runs no mutant and owes no record of them) |
| `mutants_tests` | `"reached"`: a mutant runs only the tests that ran its function; `"all"`: every test (see [mutants scope](help:mutants-scope), which also says how to keep a test that touches a shared resource out of mutant runs only) |
| `mutants_memory` | the MiB a mutant's tests may hold together (default {const:MUTANTS_MEMORY}; see [costs](help:costs)) |
| `mutants_copy_vcs` | `true`: the copy a MoonBit suite's mutants run in is a git checkout of its files, for tests that read the repo through git (default `false`: the copy has no git; see MoonBit below) |

A suite's `setup` runs in the shell of each of its commands, before it: the build, the test run, the mutants listing and every mutants run (in the copy where they run, when slimfit makes one); its tools, for `slimfit doctor` and for the shims that stand before them, are looked for on the PATH it leaves. A setup that exits non-zero, or ends the shell, fails the command with a fault naming it; `slimfit doctor` names it as `setup_fails`. Set it rather than copying a preset's commands to change the tools they find.

Commands run with `sh -c` in the suite's `root`, with the environment slimfit was started with, less `$FACTORIUM_MERGED_ONTO` (see [setting up in factorium](help:factorium)), and:

- `$SLIMFIT_OUT`: the suite's directory, `.slimfit/out/<suite>/`, emptied before each test run. A report's `path` may start with it. Each command's output is there: `build.log`, `test.log`, `mutants.log`.
- `$SLIMFIT_TEST_ARGS`: the suite's `test_args`.
- `$SLIMFIT_MUTANTS_COPY_VCS`: `1` when the suite sets `mutants_copy_vcs`, else empty.
- `$SLIMFIT_MUTANT`: `1` in a mutants run, unset in any other.
- `$SLIMFIT_SUITE_SECONDS`: in a mutants run, the wall-clock seconds the suite's `test_command` took.

A `test_command` of your own writes `tests_report` and `coverage_report` where the suite says, whether or not tests fail: its exit status is not read, only its reports. Without the preset's `reach_report` the suite has no redundant-test tasks, and each mutant runs every test. For a profile, a filter or a feature, set `test_args` and keep the preset's command.

## The presets

`slimfit init` makes a suite of each directory that holds a marker file, but of none inside another suite's of the same language, in `node_modules` or in `testdata`. Each preset's globs, from the suite's `root`:

{const:PRESETS}; in MoonBit, `**/_build/**` too. {const:DIFF_LIMITED} suites run mutants; the others run none, with nothing to set.

## What counts as test code

Test code is every file the suite's `tests` globs match, and the inline tests in its source files; the rest of its `sources` is source. `prod_lines`, coverage, a change's growth and its mutants are all of source lines alone: neither blank nor only a `//` comment, outside tests. `slimfit report --lines-only` answers the counts at HEAD in seconds.

In a Rust suite these are test code too:

- An item under `#[cfg(test)]`, written exactly so: `#[cfg(any(test, feature = "x"))]` is source.
- The file of each module declared under `#[cfg(test)]`, its own or an inline module's around it: in `#[cfg(test)] mod t { mod x; }`, the file of `x`. Put the attribute where the module is declared, not inside its file.
- Every file of a workspace crate that other members of the workspace at the suite's root reach only through `[dev-dependencies]` (none through `[dependencies]` or `[build-dependencies]`) and that builds no binary (a binary target, such as a server its tests start, is code they run): read from the Cargo manifests, never declared again in `slimfit.toml`.

For a layout this misses, add globs to the suite's `tests`: list the preset's too, since yours replace them.

## Rust

The test run is two commands, neither of them `cargo test`:

1. `cargo llvm-cov nextest-archive --workspace`, with `test_args`' build flags, builds the tests, instrumented, under `target/llvm-cov-target/`, and archives them.
2. `cargo nextest run --archive-file <the archive> --no-fail-fast`, with the rest of `test_args`, runs them from the archive's copy in `$SLIMFIT_OUT`, each in a process of its own. Its doctests do not run: a gate keeps `cargo test --doc` beside `slimfit check`.

The toolchain is the repo's own (its `rust-toolchain.toml`, else rustup's default), of any channel `cargo llvm-cov` supports: no nightly is needed. It needs the component `llvm-tools` (`rustup component add llvm-tools`, or list it under `components` in `rust-toolchain.toml`): `llvm-profdata` and `llvm-cov` are read from it, or from `$LLVM_TOOLS` when that is set.

What the run leaves in `$SLIMFIT_OUT`, gitignored with `.slimfit/out/` and rewritten each run, never a file to commit or edit: `nextest.toml` (the JUnit setting below, passed as `--tool-config-file slimfit:$SLIMFIT_OUT/nextest.toml`), `tests.tar.zst` and its copy in `bin/`, each test's raw profiles in `profiles/`, their merge `run.profdata` and its `lcov.info` (the coverage), and each test's own `reach-<n>.profdata` (what that test ran). A test that fails still writes its profile when its process exits, so its lines count as covered and its reach is known; a test killed before it exits (a timeout, a signal, an abort) leaves none, and is then taken to run every function: a mutant's run never leaves it out, and it is never proposed as redundant. Each mutant's run writes a `nextest-<pid>.toml` of its own beside its plan, with that JUnit setting and each test's timeout.

The repo's `.config/nextest.toml` holds in it, as in a plain `cargo nextest run`: its overrides, test groups, setup scripts and default filter, under the profile `default` unless `test_args` names another. slimfit adds only the JUnit report, `junit.xml`, beneath the repo's settings: a repo that sets a `junit` `path` of another name gets no report slimfit finds, and `check` refuses with `no tests_report`. Take that `path` out, or set the suite's `tests_report`, e.g. `{ format = "junit", path = "target/nextest/*/mine.xml" }`.

`test_args` make the tests run as the repo's own gate runs them, with no `test_command` of the repo's own:

- They are in the shell's syntax, expanded each time a command runs, so a list kept in a file is read from it then and lives nowhere else: `test_args = '--profile fast -E "not ($(cat .config/slow-tests))"'`. The JUnit report is then read from that profile's directory (`target/nextest/fast/`). They go to each mutant's test run too.
- cargo's build flags among them (`--features <list>` or `-F <list>`, `--all-features`, `--no-default-features`, before any `--`) go instead to every build of the tests: the archive's, and each mutant's build and test run (as cargo-mutants' own flags), never to nextest's run of the archive, which refuses them. A suite whose tests build only with a feature says `test_args = "--features serve"`.
- The test run runs every test whatever fails, as coverage and which tests run each function must be of every test. `test_args` that say when a failure stops the run (`--fail-fast`, `--max-fail`) are passed instead, and a run they leave tests out of is refused, naming them. Each mutant's test run still stops at its first failure.

How each mutant is built, and where, is in [costs](help:costs); what a test or a setup script that builds something itself sees in a mutant's run is in [mutants scope](help:mutants-scope).

## Go

The test run is `go test -count=1 -json -coverpkg=./... -coverprofile=… ./...`, then each top-level test again on its own, for its own lines and time (see [costs](help:costs)). It reads no `test_args`. A line is covered when any test of the suite runs it, in whatever package: code asserted only through another package's tests (an API's handlers, a shared test helper) is not uncovered. Each test's own run counts them so too, so a mutant runs the tests of other packages that ran its function, as [mutants scope](help:mutants-scope) says.

## Python

- The build command, `uv run --with pytest-cov true`, syncs the environment the tests run in: the project's own, as `uv run` makes it from `pyproject.toml` (and `uv.lock`), with pytest-cov added.
- The test run is `uv run --with pytest-cov pytest -p no:cacheprovider --junitxml=$SLIMFIT_OUT/junit.xml --cov --cov-context=test --cov-report=lcov:$SLIMFIT_OUT/lcov.info`, with coverage.py's data file in `$SLIMFIT_OUT` and no bytecode written, so the tree stays as it was. It reads no `test_args`: pytest's own settings (`[tool.pytest.ini_options]`, its `addopts` and `testpaths`) hold, as in a plain `pytest`. Each test's own lines (what a mutant's run and a redundant-test task read) come from the `test` contexts of that run, setup and teardown included; nothing runs twice.
- Its mutants are mutmut's (`mutmut`, at the version the preset pins, run through `uv run --with`), driven by slimfit as cargo-mutants is: of the files the diff touches, those mutmut itself would mutate, and of their mutants those on lines the diff adds. What mutmut mutates is mutmut's own configuration, read from `[tool.mutmut]` in `pyproject.toml` (else `[mutmut]` in `setup.cfg`): `source_paths` (unset: the directory `lib`, else `src`, else the one named as the root is), within `only_mutate` when that is set, less `do_not_mutate`; its other settings (`tests_dir`, `pytest_add_cli_args`, `also_copy`) hold too. Set them there, not in the suite's `mutants_command`, which then keeps the preset's driver.
- The picks run in `$SLIMFIT_OUT/mutmut-tree`, a copy of the files git does not ignore (no `.git`), where mutmut writes its `mutants/`: the tree itself is left as it was. Each mutant runs only the tests that ran its function.

## Xcode

For an app or library an Xcode project builds, whose tests run only under `xcodebuild` (no `Package.swift`: a root with one is the Swift preset's alone). Its marker is XcodeGen's `project.yml` or a `<name>.xcodeproj`. It needs Xcode itself (Command Line Tools have no `xcodebuild`), and XcodeGen (`brew install xcodegen`) where `project.yml` is.

- Each command writes `xcodebuild.sh` into `$SLIMFIT_OUT` and runs it with an action. With `project.yml` it first runs `xcodegen generate`, so a gitignored project is made fresh. It then runs `xcodebuild` on the `.xcworkspace` at the root, else the `.xcodeproj`, with the scheme of the same name and `-destination platform=macOS`, into `-derivedDataPath .build/DerivedData` (inside the root, out of every glob), coverage on and `CODE_SIGNING_ALLOWED=NO`.
- `test_args` are `xcodebuild`'s, in the shell's syntax, after those: `-scheme`, `-workspace` or `-project`, `-destination`, `-testPlan`, `-only-testing:<target>`, `-skip-testing:`, `-configuration Release`, a build setting. Naming one replaces the default. They go to the build, the test run and each mutant's.
- The build command is `build-for-testing`; the test command `test-without-building` into `$SLIMFIT_OUT/tests.xcresult`. Its tests are what `xcrun xcresulttool get test-results tests` reads from that bundle (the `xcresult-tests` format): each test case, XCTest's or Swift Testing's, named `<bundle>/<class>/<test>()` as `-only-testing:` names it, a skipped one left out, an expected failure passing. Its coverage is `xcrun llvm-cov export` of the run's `Coverage.profdata` over every app's, framework's and test bundle's binary under `.build/DerivedData/Build/Products` (named by `CFBundleExecutable` in its `Info.plist`, else the bundle's own name, with any `.debug.dylib` beside it), as LCOV.
- Its mutants are the Swift preset's mutator's, in a copy of the root kept under `$SLIMFIT_OUT`, each built with `build-for-testing` and run with every test by `test-without-building`; the copy keeps its own `.build/DerivedData` warm.
- The default `sources` are every `.swift` file; its `tests` every `*Tests` directory (`CalcTests/`, `CalcUITests/`) and `Tests/`. A repo whose tests sit elsewhere sets `tests`.

Measured on a sample project (XcodeGen, one static library, one XCTest bundle, 4 tests; Xcode 27.2): `slimfit init` ran build and tests in 12s from a cold `.build` (the build alone took 82s under a load of 227); its `test_seconds` were 0.27, the CPU time of `xcodebuild`'s tree, while one test sleeps 0.6s. `slimfit check --mutants` with two picks took 34s: the copy's cold build and unmutated run, then 16s for both mutants, one killed and one surviving.

## Swift

For a package with a `Package.swift`. It reads no `test_args`.

- The build command is `swift build --build-tests --enable-code-coverage`.
- The test run is one `swift test --parallel --num-workers 1 --enable-code-coverage --xunit-output $SLIMFIT_OUT/xunit.xml`, which says what passes: one worker, so XCTest's tests run one at a time (XCTest writes that report only with `--parallel`). `xcrun llvm-cov export` then writes the coverage, `$SLIMFIT_OUT/lcov.info`, over the binary of every test bundle: SwiftPM builds one for each test target, or one for the package. A bundle in `.build/debug` of a target `swift package describe` no longer names is left out.
- Swift Testing runs its tests at once in one process, whatever the workers, so the duration it reports for a test holds its waits for the others and says nothing of its work. In a package with such a test, every test, XCTest's too, therefore runs once more on its own when that run passed, in a process of its own, as many at once as the host has cores, at background priority, for at most ten minutes. A test's `seconds` is the CPU time of that process and those it started, less what a process that runs no test spends (the mean of three). Whether it passes there counts for nothing.
- So a test may run beside any other in another process, those of one `.serialized` suite too: tests that share a fixed port or file can fail there, and their `seconds` are then of the failed run.
- In a package of XCTest's tests alone nothing runs twice: a test's `seconds` is its share, by its reported duration, of the run's CPU time.
- The runs of each test need the `swiftpm-testing-helper` that SwiftPM ships (Xcode's toolchain has it). Without it the shares are by the reported durations in every package.
- What the runs of each test cost is in [costs](help:costs).
- What its mutants run, and in which copy, is in [costs](help:costs).

## MoonBit

- The build command is `moon test --build-only --enable-coverage`. The test run is one `moon test --enable-coverage -v`, every test once; around it `moon coverage clean`, a `moon test --dry-run` that lists the packages compiled, and `moon coverage report` run no test.
- slimfit sets nothing on how many tests run at once: moon runs the test executables in parallel, up to the host's CPU count, unless `test_args` say otherwise (`-j <N>`, `--no-parallelize`). Any `test_args` but a lone `--target <name>` leave the suite out of [rethink](help:rethink)'s discovery from tests.
- Its commands look for `moon` and `turtles` {const:MOON_PLACES}, in that order: a daemon's PATH need not name where their installers put them.
- It tests the target `moon` picks (the module's `preferred_target`, else wasm-gc) unless its `test_args` name one, e.g. `test_args = "--target native"`; they go to each `moon test` above and to each mutant's (its `--target` also to turtles and `moon check`).
- Its coverage is of this run alone: the last run's data under `_build` is cleaned first (`moon coverage clean`), and only the packages this run compiles are reported, so a kept `_build` needs no cleaning by hand.
- moon writes no JUnit, so its tests are read from `moon test -v`'s line per test (the `moon-test` format), which gives no test's time: each test's `seconds` is 0, and the run's CPU time is shared evenly among its tests, so a slow-test task there names no test slower than another.
- Its mutants are turtles' (`turtles`, at the version the preset pins: `slimfit doctor` names the `moon install` for it), listed and run by slimfit's driver through `uv`: each named `<file>:<line>:<column>: replace <old> with <new> in <function> [<turtles' id>]`, run in a copy of the module kept under `$SLIMFIT_OUT` with every test (turtles lists and copies the module without `.slimfit` and what git ignores); one that fails `moon check` is unviable.
- That copy has no git, as cargo-mutants' has none without `--copy-vcs`: a test that reads the repo through git (`git ls-files`, `git rev-parse --show-toplevel`, a script that lists tests so) fails there with no mutant, and every pick is refused as `the tests fail on the unmutated tree`. Set `mutants_copy_vcs = true` on such a suite: the copy then holds a `.git` file naming a repository beside it, under `$SLIMFIT_OUT`, whose one commit holds the copy's files, so git answers in it as at the module's root. It has none of the repo's history or branches.
- turtles also copies the module into `/tmp` (MoonBit's temporary directory, whatever `$TMPDIR` says), about 1 GiB once built, in directories named `turtles.<its pid>.<random>` or `turtles-<what for>.<its pid>.<random>` (`turtles-list.…` for a listing). It removes them as it ends, but not when it is killed. Before each mutants command of a MoonBit suite (its listing and each run), and after one that fails, slimfit removes every such directory of yours whose turtles is no longer running, and says so on stderr; another's, or a running turtles', stays.

## TypeScript

The test run is `{const:TYPESCRIPT_TEST}`. It needs vitest and its V8 coverage provider in the repo's dev dependencies (`npm install -D vitest @vitest/coverage-v8`): without a provider vitest exits with no `coverage/lcov.info`, and the suite measures nothing. `npx` runs it under Node, whatever the repo's own runtime: a Bun or pnpm repo, or one whose tests need Bun's APIs, sets the suite's `test_command` to its own runner with the same flags, e.g. `bun run --bun vitest run` or `pnpm exec vitest run` followed by them.

## `auto_rethink` and `[[rethink]]`

For the whole repository set `auto_rethink = true` before the first table. Remove it or set it to `false` (the default) to stop discovery. [Rethink](help:rethink) explains how a passing Given/When/Then scenario and per-test coverage supply a module or feature without a declaration. Preview with `slimfit next --all --kind rethink`.

Declare each user task and actual interface to [rethink](help:rethink), in listing order. These entries work with discovery on or off and take precedence. Use `module`, `feature` (can span directories and suites) or `repository` (the whole project, including every suite's source and test files). Each needs a distinct name, an interface, and `files` listing relevant implementation, callers and contracts as exact repository-relative text paths known to git, outside `.slimfit/`. Use an empty list only for a repository needing no extra paths. Keep the last three fields free of implementation detail.

```toml
[[rethink]]
scope = "feature"
name = "invoice totals"
interface = "invoice preview and export"
files = ["billing/preview.py", "billing/export.py", "tax.py"]
problem = "A buyer needs to know what to pay."
constraints = "Tax varies by jurisdiction."
preserve = "Displayed and exported amounts agree to the cent."
```

The scope, name, interface, brief, discovery evidence where present and sorted file paths and contents determine `facts`. A completed review stays current across commits and fresh checkouts while those facts hold. Add new callers to the list when they matter. Other repositories are outside the review.
