//! Presets: each language's defaults, the tools its community uses, each run
//! once to write a standard report. `Preset::suite` builds one; slimfit.toml
//! (`config`) overrides any field of it.

use crate::config::{MutantTests, Report, Suite};
use crate::formats::{CoverageFormat, MutantsFormat, ReachFormat, TestsFormat};
use crate::tools::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Rust,
    Go,
    Swift,
    /// Swift (or Objective-C) built by an Xcode project, whose tests run
    /// under `xcodebuild test`: no `Package.swift`.
    Xcode,
    Kotlin,
    Typescript,
    Python,
    Moonbit,
}

impl Preset {
    /// Every preset, in declaration order.
    pub fn all() -> &'static [Preset] {
        <Preset as clap::ValueEnum>::value_variants()
    }

    /// The language's name, as a reader writes it.
    pub fn language(self) -> &'static str {
        match self {
            Preset::Rust => "Rust",
            Preset::Go => "Go",
            Preset::Swift => "Swift",
            Preset::Xcode => "Xcode",
            Preset::Kotlin => "Kotlin",
            Preset::Typescript => "TypeScript",
            Preset::Python => "Python",
            Preset::Moonbit => "MoonBit",
        }
    }

    /// The preset whose project root the file at `path` marks, and that
    /// root: the file's directory, but an Xcode project's (`<name>.xcodeproj/project.pbxproj`)
    /// is the directory holding the project.
    pub fn marked_by(path: &str) -> Option<(&str, Preset)> {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        if name == XCODE_PROJECT_FILE {
            let (parent, project) = dir.rsplit_once('/').unwrap_or(("", dir));
            return project.ends_with(".xcodeproj").then_some((parent, Preset::Xcode));
        }
        MARKERS.iter().find(|(m, _)| *m == name).map(|(_, p)| (dir, *p))
    }

    /// Where the language's tools are looked for after PATH, in order: where
    /// their installers put them, which a daemon's PATH lacks. A suite's
    /// commands run with these at the end of PATH, so what PATH has wins and
    /// a tool another starts (turtles' moon) is found too.
    pub fn tool_dirs(self) -> Vec<PathBuf> {
        let dir = |var: &str, under: &str| {
            std::env::var_os(var).filter(|v| !v.is_empty()).map(|v| PathBuf::from(v).join(under))
        };
        match self {
            // As `MOON_PLACES` says.
            Preset::Moonbit => dir("MOON_HOME", "bin").into_iter().chain(dir("HOME", ".moon/bin")).collect(),
            _ => vec![],
        }
    }

    /// Whether the preset's coverage counts only what runs in the test run's
    /// own processes, so code a test reaches by starting the program it built
    /// counts as unrun: moon's, whose instrumented program prints its counters
    /// into its own stdout, which the test reads (ADR 0024).
    pub fn coverage_misses_programs_tests_start(self) -> bool {
        self == Preset::Moonbit
    }

    /// The defaults for the language: the tools its community uses, each run
    /// once to produce a standard report.
    pub fn suite(self) -> Suite {
        let p = self;
        let base = |sources: &[&str], tests: &[&str]| Suite {
            name: String::new(),
            preset: p,
            root: ".".into(),
            sources: strings(sources),
            tests: strings(tests),
            excludes: strings(&[
                "**/testdata/**",
                "**/node_modules/**",
                "**/vendor/**",
                "**/.build/**",
                "**/build/**",
                "**/target/**",
                "**/dist/**",
            ]),
            inline_tests: false,
            build_command: String::new(),
            test_command: String::new(),
            test_args: String::new(),
            tests_report: report(TestsFormat::Junit, ""),
            coverage_report: report(CoverageFormat::Lcov, "$SLIMFIT_OUT/lcov.info"),
            reach_report: report(ReachFormat::Lcov, ""),
            mutants_command: String::new(),
            mutants_report: report(MutantsFormat::Stryker, ""),
            mutants_diff_flag: String::new(),
            mutants_pick_flag: String::new(),
            mutants_tests: MutantTests::All,
            mutants_memory: crate::select::memory::DEFAULT_MIB,
            mutants_copy_vcs: false,
        };
        match p {
            Preset::Rust => Suite {
                inline_tests: true,
                test_command: RUST_TEST
                    .replace("{NEXTEST_JUNIT}", NEXTEST_JUNIT)
                    .replace("{REACH}", REACH)
                    .replace("{TEST_CPU}", TEST_CPU)
                    .replace("{RUST_ARGS}", RUST_ARGS),
                // Under whichever profile `test_args` names: the run clears every
                // profile's report first, so only its own is left.
                tests_report: report(TestsFormat::Junit, &format!("{NEXTEST_STORE}/*/{NEXTEST_JUNIT}")),
                reach_report: report(ReachFormat::Lcov, &format!("$SLIMFIT_OUT/{REACH}")),
                // nextest stops a mutant's tests at its first failure: only whether a
                // mutant is caught is read (ADR 0006). No baseline: the test run
                // already showed the tree green (ADR 0007). Each mutant builds as the
                // test run built, into its target directory, so only the mutated
                // crates compile: no cold first build (ADR 0007).
                mutants_command: RUST_MUTANTS.replace("{RUST_ARGS}", RUST_ARGS),
                mutants_report: report(MutantsFormat::CargoMutants, &format!("$SLIMFIT_OUT/{CARGO_MUTANTS_OUTCOMES}")),
                mutants_diff_flag: "--in-diff".into(),
                mutants_pick_flag: "-F".into(),
                mutants_tests: MutantTests::Reached,
                ..base(&["**/*.rs"], RUST_TESTS)
            },
            Preset::Go => Suite {
                // Builds the test binaries as the test run does (coverage on, of
                // every package), and runs none of their tests.
                build_command: "go test -cover -coverpkg=./... -run '^$' ./... > /dev/null".into(),
                test_command: GO_TEST.replace("{REACH}", REACH).replace("{TEST_CPU}", TEST_CPU),
                tests_report: report(TestsFormat::GoTestJson, "$SLIMFIT_OUT/test.json"),
                coverage_report: report(CoverageFormat::GoCover, "$SLIMFIT_OUT/cover.out"),
                reach_report: report(ReachFormat::GoCover, &format!("$SLIMFIT_OUT/{REACH}")),
                // The driver is written out and built, then run; the flags slimfit
                // gives follow. Its own build sees no workspace or flags of the repo's.
                mutants_command: format!(
                    "d=\"$SLIMFIT_OUT/go-mutants\"; mkdir -p \"$d\" && cat > \"$d/main.go\" <<'DRIVER'\n{GO_MUTANTS}DRIVER\n\
                     printf 'module go-mutants\\n\\ngo {GO_MUTANTS_GO}\\n' > \"$d/go.mod\" && \
                     (cd \"$d\" && GOWORK=off GOFLAGS= go build -o go-mutants .) && \
                     \"$d/go-mutants\" --output \"$SLIMFIT_OUT/{GO_MUTANTS_OUTCOMES}\""
                ),
                mutants_report: report(MutantsFormat::CargoMutants, &format!("$SLIMFIT_OUT/{GO_MUTANTS_OUTCOMES}")),
                mutants_diff_flag: "--in-diff".into(),
                mutants_pick_flag: "-F".into(),
                mutants_tests: MutantTests::Reached,
                ..base(&["**/*.go"], &["**/*_test.go", "**/testdata/**"])
            },
            Preset::Swift => Suite {
                build_command: "swift build --build-tests --enable-code-coverage".into(),
                // XCTest writes xunit only with --parallel; one worker keeps per-test times.
                // .build/debug is a symlink, so find needs the trailing slash.
                test_command: format!(
                    "swift test --parallel --num-workers 1 --enable-code-coverage --xunit-output \"$SLIMFIT_OUT/xunit.xml\"; rc=$?; \
                     bin=$(find {SWIFT_DEBUG}/ -maxdepth 1 -name '*.xctest' | head -1); \
                     xcrun llvm-cov export -format=lcov -instr-profile={SWIFT_PROFDATA} \
                     \"$bin/Contents/MacOS/$(basename \"$bin\" .xctest)\" > \"$SLIMFIT_OUT/lcov.info\"; exit $rc"
                ),
                tests_report: report(TestsFormat::Junit, "$SLIMFIT_OUT/xunit*.xml"),
                // The mutator is written out and compiled, then run; the flags slimfit gives follow.
                mutants_command: format!(
                    "d=\"$SLIMFIT_OUT/swift-mutants\"; mkdir -p \"$d\" && cat > \"$d/main.swift\" <<'DRIVER'\n{SWIFT_MUTANTS}DRIVER\n\
                     (cd \"$d\" && swiftc -swift-version {SWIFT_MUTANTS_SWIFT} -o swift-mutants main.swift) && \
                     \"$d/swift-mutants\" --output \"$SLIMFIT_OUT/{SWIFT_MUTANTS_OUTCOMES}\""
                ),
                mutants_report: report(MutantsFormat::CargoMutants, &format!("$SLIMFIT_OUT/{SWIFT_MUTANTS_OUTCOMES}")),
                mutants_diff_flag: "--in-diff".into(),
                mutants_pick_flag: "-F".into(),
                ..base(&["Sources/**/*.swift"], &["Tests/**"])
            },
            Preset::Xcode => {
                let script = XCODE_SCRIPT.replace("{XCODEBUILD}", &XCODEBUILD.replace("{XCODE_DERIVED}", XCODE_DERIVED));
                Suite {
                    // Builds the tests, coverage on, as the test run then runs them.
                    build_command: format!("{script}sh \"$x\" build-for-testing"),
                    test_command: XCODE_TEST
                        .replace("{XCODE_SCRIPT}", &script)
                        .replace("{XCRESULT_TESTS}", XCRESULT_TESTS)
                        .replace("{XCODE_DERIVED}", XCODE_DERIVED),
                    tests_report: report(TestsFormat::XcresultTests, &format!("$SLIMFIT_OUT/{XCRESULT_TESTS}")),
                    // The Swift preset's mutator, building and testing with xcodebuild
                    // in its copy, whose own build directory stays warm.
                    mutants_command: format!(
                        "{script}d=\"$SLIMFIT_OUT/swift-mutants\"; mkdir -p \"$d\" && cat > \"$d/main.swift\" <<'DRIVER'\n{SWIFT_MUTANTS}DRIVER\n\
                         (cd \"$d\" && swiftc -swift-version {SWIFT_MUTANTS_SWIFT} -o swift-mutants main.swift) && \
                         \"$d/swift-mutants\" --build \"sh '$x' build-for-testing\" --test \"sh '$x' test-without-building\" \
                         --output \"$SLIMFIT_OUT/{SWIFT_MUTANTS_OUTCOMES}\""
                    ),
                    mutants_report: report(MutantsFormat::CargoMutants, &format!("$SLIMFIT_OUT/{SWIFT_MUTANTS_OUTCOMES}")),
                    mutants_diff_flag: "--in-diff".into(),
                    mutants_pick_flag: "-F".into(),
                    ..base(&["**/*.swift"], &["**/*Tests/**", "Tests/**"])
                }
            }
            Preset::Kotlin => Suite {
                // No daemon: the tests then run in this command's process tree,
                // where their CPU time is counted (ADR 0010).
                build_command: "./gradlew --quiet --no-daemon testClasses".into(),
                test_command: "./gradlew --quiet --no-daemon test koverXmlReport --continue".into(),
                tests_report: report(TestsFormat::Junit, &format!("**/{GRADLE_TEST_RESULTS}/*.xml")),
                coverage_report: report(CoverageFormat::Jacoco, &format!("**/{KOVER_XML}")),
                mutants_command: "./gradlew --quiet pitest".into(),
                mutants_report: report(MutantsFormat::Pitest, &format!("**/{PITEST_XML}")),
                ..base(&["**/src/main/**/*.kt", "**/src/main/**/*.java"], &["**/src/test/**", "**/src/androidTest/**"])
            },
            Preset::Typescript => Suite {
                test_command: "npx vitest run --coverage.enabled --coverage.reporter=lcov \
                    --coverage.reportsDirectory=\"$SLIMFIT_OUT/coverage\" --reporter=junit --outputFile=\"$SLIMFIT_OUT/junit.xml\""
                    .into(),
                tests_report: report(TestsFormat::Junit, "$SLIMFIT_OUT/junit.xml"),
                coverage_report: report(CoverageFormat::Lcov, "$SLIMFIT_OUT/coverage/lcov.info"),
                mutants_command: "npx stryker run --reporters json --disableBail".into(),
                mutants_report: report(MutantsFormat::Stryker, STRYKER_JSON),
                ..base(
                    &["**/*.ts", "**/*.tsx", "**/*.js", "**/*.jsx", "**/*.mts"],
                    &["**/*.test.*", "**/*.spec.*", "**/__tests__/**", "test/**", "tests/**", "**/*.config.*", "**/*.d.ts"],
                )
            },
            Preset::Python => Suite {
                // Syncs the environment the test command runs in.
                build_command: "uv run --with pytest-cov true".into(),
                test_command: PYTHON_TEST.replace("{REACH}", REACH),
                tests_report: report(TestsFormat::Junit, "$SLIMFIT_OUT/junit.xml"),
                reach_report: report(ReachFormat::Lcov, &format!("$SLIMFIT_OUT/{REACH}")),
                // The driver is written out, then run; the flags slimfit gives follow.
                mutants_command: format!(
                    "f=\"$SLIMFIT_OUT/python-mutants.py\"; cat > \"$f\" <<'DRIVER'\n{PYTHON_MUTANTS}DRIVER\n\
                     uv run --with {MUTMUT} python \"$f\" --output \"$SLIMFIT_OUT/{MUTMUT_OUTCOMES}\""
                ),
                mutants_report: report(MutantsFormat::CargoMutants, &format!("$SLIMFIT_OUT/{MUTMUT_OUTCOMES}")),
                mutants_diff_flag: "--in-diff".into(),
                mutants_pick_flag: "-F".into(),
                ..base(
                    &["**/*.py"],
                    &["tests/**", "**/tests/**", "test/**", "**/test_*.py", "**/*_test.py", "**/conftest.py"],
                )
            },
            Preset::Moonbit => {
                let mut excludes = base(&[], &[]).excludes;
                excludes.push("**/_build/**".into());
                Suite {
                    inline_tests: true,
                    // Builds the instrumented tests as the test run does, and runs none.
                    build_command: "eval \"moon test --build-only --enable-coverage $SLIMFIT_TEST_ARGS\" > /dev/null"
                        .into(),
                    test_command: MOONBIT_TEST
                        .replace("{MOON_TEST}", MOON_TEST)
                        .replace("{COBERTURA}", COBERTURA)
                        .replace("{MOON_PLACES}", MOON_PLACES),
                    tests_report: report(TestsFormat::MoonTest, &format!("$SLIMFIT_OUT/{MOON_TEST}")),
                    coverage_report: report(CoverageFormat::Cobertura, &format!("$SLIMFIT_OUT/{COBERTURA}")),
                    // The driver is written out, then run; the flags slimfit gives follow.
                    mutants_command: format!(
                        "f=\"$SLIMFIT_OUT/moonbit-mutants.py\"; cat > \"$f\" <<'DRIVER'\n{MOONBIT_MUTANTS}DRIVER\n\
                         uv run --no-project python \"$f\" --turtles '{TURTLES}' --output \"$SLIMFIT_OUT/{TURTLES_OUTCOMES}\""
                    )
                    .replace("{MOON_PLACES}", MOON_PLACES)
                    .replace("{TURTLES_BUILD}", TURTLES_BUILD),
                    mutants_report: report(MutantsFormat::CargoMutants, &format!("$SLIMFIT_OUT/{TURTLES_OUTCOMES}")),
                    mutants_diff_flag: "--in-diff".into(),
                    mutants_pick_flag: "-F".into(),
                    excludes,
                    ..base(&["**/*.mbt"], &["**/*_test.mbt", "**/*_wbtest.mbt"])
                }
            }
        }
    }
}

const MARKERS: &[(&str, Preset)] = &[
    ("Cargo.toml", Preset::Rust),
    ("go.mod", Preset::Go),
    ("Package.swift", Preset::Swift),
    // XcodeGen's spec; a project itself is `<name>.xcodeproj/project.pbxproj`.
    ("project.yml", Preset::Xcode),
    ("settings.gradle.kts", Preset::Kotlin),
    ("settings.gradle", Preset::Kotlin),
    ("build.gradle.kts", Preset::Kotlin),
    ("tsconfig.json", Preset::Typescript),
    ("pyproject.toml", Preset::Python),
    ("moon.mod", Preset::Moonbit),
    ("moon.mod.json", Preset::Moonbit),
];

/// The presets as help lists them: each one's name, marker files and
/// globs, then the `excludes` they share.
pub(crate) fn table() -> String {
    let row = |p: &Preset| {
        let mut markers: Vec<String> = MARKERS.iter().filter(|(_, q)| q == p).map(|(m, _)| m.to_string()).collect();
        if *p == Preset::Xcode {
            markers.push("*.xcodeproj".into());
        }
        let (s, name) = (p.suite(), p.language().to_lowercase());
        format!("\n| `{name}` | {} | {} | {} |", quoted(&markers), quoted(&s.sources), quoted(&s.tests))
    };
    let rows: String = Preset::all().iter().map(row).collect();
    let excludes = quoted(&Preset::Rust.suite().excludes);
    format!(
        "| `preset` | Marker files | `sources` | `tests` |\n|---|---|---|---|{rows}\n\n\
         Every preset's `excludes`, vendored and built files: {excludes}"
    )
}

/// A suite's fields, by name, as `slimfit init` answers them.
pub(crate) fn fields() -> String {
    let suite = serde_json::to_value(Preset::Rust.suite()).expect("a suite is plain data");
    quoted(&suite.as_object().into_iter().flat_map(|o| o.keys().cloned()).collect::<Vec<_>>())
}

/// `names` as help writes them, each in backticks.
fn quoted(names: &[String]) -> String {
    names.iter().map(|g| format!("`{g}`")).collect::<Vec<_>>().join(", ")
}

/// The Rust preset's test globs: tests, benches and examples, at the root and
/// in any crate under it.
const RUST_TESTS: &[&str] =
    &["tests/**", "**/tests/**", "benches/**", "**/benches/**", "examples/**", "**/examples/**"];
/// The Rust preset's test command: a profile per test beside the merged
/// coverage, and which functions each test ran (ADR 0007).
const RUST_TEST: &str = include_str!("presets/rust-test.sh");
/// The Rust preset's split of a suite's `test_args` into cargo's build flags
/// and the rest, which its test and mutants commands each begin with.
const RUST_ARGS: &str = include_str!("presets/rust-args.sh");
const GO_TEST: &str = include_str!("presets/go-test.sh");
const PYTHON_TEST: &str = include_str!("presets/python-test.sh");
const MOONBIT_TEST: &str = include_str!("presets/moonbit-test.sh");
/// The Python preset's mutants command: slimfit's driver of mutmut, which
/// takes cargo-mutants' flags and writes its shapes (see the script).
const PYTHON_MUTANTS: &str = include_str!("presets/python-mutants.py");
/// The MoonBit preset's mutants command: slimfit's driver of turtles, which
/// takes cargo-mutants' flags and writes its shapes (ADR 0023, see the script).
const MOONBIT_MUTANTS: &str = include_str!("presets/moonbit-mutants.py");
/// The Go preset's mutants command: slimfit's own mutator, standard library
/// only, built with `go`, which takes cargo-mutants' flags and writes its
/// shapes (ADR 0018, see the program).
const GO_MUTANTS: &str = include_str!("presets/go-mutants.go");
/// The Swift preset's mutants command: slimfit's own mutator, Foundation
/// only, compiled with `swiftc`, which takes cargo-mutants' flags and writes
/// its shapes (ADR 0020, see the program).
const SWIFT_MUTANTS: &str = include_str!("presets/swift-mutants.swift");
/// The file of an Xcode project (`<name>.xcodeproj`, a directory) that marks
/// its root, the directory holding it.
const XCODE_PROJECT_FILE: &str = "project.pbxproj";
/// The Xcode preset's `xcodebuild`, which its build, test and mutants
/// commands each write out, then run with an action.
const XCODEBUILD: &str = include_str!("presets/xcodebuild.sh");
const XCODE_SCRIPT: &str = "x=\"$SLIMFIT_OUT/xcodebuild.sh\"; cat > \"$x\" <<'XCODEBUILD'\n{XCODEBUILD}XCODEBUILD\n";
/// The Xcode preset's test command: the tests' result bundle read by
/// `xcresulttool`, and the coverage of every binary the build made.
const XCODE_TEST: &str = include_str!("presets/xcode-test.sh");
/// The Rust preset's mutants command. cargo-mutants builds each mutant in a
/// copy of the tree with no `target`, so its first build compiled every
/// dependency (94-115s on factorium). `cargo llvm-cov show-env` gives the
/// environment the test run built with (its rustc wrapper and flags), and
/// the build goes to the test run's own target directory: a target at the
/// same path, built the same way, keeps every crate but the mutated ones
/// fresh (9-11s; ADR 0007). Without that environment (show-env failed) it
/// builds cold, as before. Nothing reads a mutant's profiles, so they go to
/// `/dev/null`, not show-env's `LLVM_PROFILE_FILE` (the test run's target
/// directory): unset, an instrumented program writes one in the directory
/// it runs in, where a test may look. Under the shim (`SLIMFIT_SELECT`)
/// each test has its own timeout, and the test phase may also build and run
/// the failed ones unmutated: cargo-mutants' timeout of the whole phase,
/// which counts a mutant caught, is put out of the way. `test_args` go to each mutant's
/// test run as cargo-mutants' `--cargo-test-arg`s, but cargo's build flags
/// among them go as cargo-mutants' own, which it gives to each mutant's
/// build and test run alike. nextest fails a run of no tests unless told
/// to pass it, which would count a mutant whose every test `test_args`
/// leave out as caught: it is missed.
const RUST_MUTANTS: &str = "{RUST_ARGS}eval \"set -- $test\" && n=$# && \
    for a in \"$@\"; do set -- \"$@\" \"--cargo-test-arg=$a\"; done && shift $n && \
    eval \"set -- $build \\\"\\$@\\\"\" || exit 64; \
    eval \"$(cargo llvm-cov show-env --sh 2>/dev/null)\"; export LLVM_PROFILE_FILE=/dev/null; \
    if [ -n \"${CARGO_LLVM_COV_TARGET_DIR:-}\" ]; then \
    export CARGO_TARGET_DIR=\"$CARGO_LLVM_COV_TARGET_DIR/llvm-cov-target\"; fi; \
    export NEXTEST_NO_TESTS=pass; \
    cargo mutants --workspace --test-workspace=true --no-shuffle --test-tool nextest --baseline skip \
    ${SLIMFIT_SELECT:+--timeout 14400} \
    --output \"$SLIMFIT_OUT\" \"$@\"";

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn report<F>(format: F, path: &str) -> Report<F> {
    Report { format, path: path.into() }
}
