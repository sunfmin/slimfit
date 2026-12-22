//! What slimfit and the tools it drives agree on: where a tool writes a
//! report when it picks the place itself, and how slimfit tells a command
//! where its scratch directory is. The stand-ins in `examples/standin/`
//! include this file, so they write where the presets read.

/// The environment variable that names a suite's scratch directory to its
/// commands; report paths may start with `$SLIMFIT_OUT`.
pub const OUT_ENV: &str = "SLIMFIT_OUT";

/// The environment variables that override `[check] before_make` and
/// `before_remove`.
pub const BEFORE_MAKE_ENV: &str = "SLIMFIT_BEFORE_MAKE";
pub const BEFORE_REMOVE_ENV: &str = "SLIMFIT_BEFORE_REMOVE";

/// The environment variable that gives a suite's commands its `test_args`.
pub const TEST_ARGS_ENV: &str = "SLIMFIT_TEST_ARGS";
/// The environment variable set (to 1) for a suite's mutants run, its builds
/// and tests, and unset for every other command: how a suite keeps a test
/// that touches a shared resource out of mutant runs (ADR 0007).
pub const MUTANT_ENV: &str = "SLIMFIT_MUTANT";
/// The environment variable that gives a suite's commands its
/// `mutants_copy_vcs`: `1` when set, empty when not.
pub const COPY_VCS_ENV: &str = "SLIMFIT_MUTANTS_COPY_VCS";
/// The environment variable that gives a run of a suite's mutants the
/// seconds its test command took, by the wall clock.
pub const SUITE_SECONDS_ENV: &str = "SLIMFIT_SUITE_SECONDS";
/// nextest's store: a directory per profile, holding its JUnit report.
pub const NEXTEST_STORE: &str = "target/nextest";
/// The JUnit file name slimfit configures nextest with.
pub const NEXTEST_JUNIT: &str = "junit.xml";
/// cargo-mutants' report, under its `--output` directory.
pub const CARGO_MUTANTS_OUTCOMES: &str = "mutants.out/outcomes.json";
/// Gradle's directory of JUnit XML for the `test` task, under a project.
pub const GRADLE_TEST_RESULTS: &str = "build/test-results/test";
/// Kover's XML report (`koverXmlReport`), under a project.
pub const KOVER_XML: &str = "build/reports/kover/report.xml";
/// PIT's XML report (`pitest`), under a project.
pub const PITEST_XML: &str = "build/reports/pitest/mutations.xml";
/// Stryker's JSON report, under the project root.
pub const STRYKER_JSON: &str = "reports/mutation/mutation.json";
/// SwiftPM's debug build directory (a symlink) and its coverage profile.
pub const SWIFT_DEBUG: &str = ".build/debug";
pub const SWIFT_PROFDATA: &str = ".build/debug/codecov/default.profdata";
/// The mutmut the Python preset drives, and where its driver writes the
/// outcomes, under `$SLIMFIT_OUT`.
pub const MUTMUT: &str = "mutmut==3.8.1";
pub const MUTMUT_OUTCOMES: &str = "mutmut.json";
/// The Go version the Go preset's mutator is built for (its `go.mod`): the
/// one third-party input it has is the Go toolchain (ADR 0018). Where it
/// writes the outcomes, under `$SLIMFIT_OUT`, and the program it builds.
pub const GO_MUTANTS_GO: &str = "1.21";
pub const GO_MUTANTS_OUTCOMES: &str = "go-mutants.json";
/// The Swift language mode the Swift preset's mutator is compiled in
/// (`swiftc -swift-version`): its one third-party input is the Swift
/// toolchain (ADR 0020). Where it writes the outcomes, under `$SLIMFIT_OUT`.
pub const SWIFT_MUTANTS_SWIFT: &str = "5";
pub const SWIFT_MUTANTS_OUTCOMES: &str = "swift-mutants.json";
/// The Xcode preset's build directory (`xcodebuild -derivedDataPath`), under
/// the suite's root, and its tests as `xcresulttool get test-results tests`
/// gives them, under `$SLIMFIT_OUT`.
pub const XCODE_DERIVED: &str = ".build/DerivedData";
pub const XCRESULT_TESTS: &str = "xcresult-tests.json";
/// The MoonBit preset's reports, under `$SLIMFIT_OUT`: `moon test -v`'s
/// output (moon writes no JUnit) and `moon coverage report`'s Cobertura.
pub const MOON_TEST: &str = "moon-test.txt";
pub const COBERTURA: &str = "cobertura.xml";
/// Where `Preset::tool_dirs` has a MoonBit suite's tools looked for, as its
/// commands name it when they find none.
pub const MOON_PLACES: &str = "on PATH, in $MOON_HOME/bin or in ~/.moon/bin";
/// The turtles the MoonBit preset drives, as `moon install` takes it: our
/// fork's pinned commit, which runs mutants by id (`--only`), and where its
/// driver writes the outcomes, under `$SLIMFIT_OUT` (ADR 0023). Its
/// `--version` is mooncakes' 0.5.1 too: what tells the pinned build from
/// mooncakes' and from the fork's earlier ones is `TURTLES_BUILD` in its
/// `--help`, which moves with the pin.
pub const TURTLES: &str = "https://github.com/sunfmin/turtles.mbt.git cmd/turtles --rev 02dfe22";
pub const TURTLES_BUILD: &str = "sunfmin/turtles.mbt, build 2.";
pub const TURTLES_OUTCOMES: &str = "turtles.json";
/// The Rust, Go and Python presets' report of what each test ran, under
/// `$SLIMFIT_OUT`.
pub const REACH: &str = "reach.txt";
/// The directory where a test command records each test's CPU time, under
/// `$SLIMFIT_OUT`, made before it runs (ADR 0010): a file per test process, its first line the test's id as the
/// tests report gives it, then what the shell's `times` printed after the
/// test exited (its second line: the CPU time of the shell's children).
pub const TEST_CPU: &str = "test-cpu";
