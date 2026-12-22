//! Real reports, captured from real tool runs over the sample projects in
//! `testdata/<language>/`, read end to end into tasks. Every sample holds
//! the same five situations: a tested `add`, an uncovered `unused`, an
//! `is_adult` whose boundary mutant survives, a redundant copy of the `add`
//! test, and a slow test. In the samples whose test run records each test's
//! lines (Rust, Go, Python), `negate` and `triple` have a test each, so that
//! `add`'s three tests are half of them, not most: `add` is what they check,
//! not shared setup.

use crate::config::{CheckConfig, Config};
use crate::formats::{self, CoverageFormat, MutantsFormat, TestsFormat};
use crate::landing::Tree;
use crate::measure::{Timing, reduce};
use crate::model::{Measurement, MutantStatus, SuiteMeasurement};
use crate::preset::Preset;
use crate::ratchet::{Baseline, check, ratchet};
use crate::tasks::{TaskKind, of_measurement};
use crate::tools::XCRESULT_TESTS;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn sample(lang: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata").join(lang).canonicalize().unwrap()
}

fn files_under(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if !["reports", "node_modules", ".build", "build", "target", ".gradle", ".out"].contains(&name.as_str()) {
                files_under(&p, base, out);
            }
        } else {
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
        }
    }
}

fn read(lang: &str, names: &[&str]) -> Vec<String> {
    names.iter().map(|n| std::fs::read_to_string(sample(lang).join("reports").join(n)).unwrap()).collect()
}

fn measure(
    lang: &str,
    p: Preset,
    tests: (TestsFormat, &[&str]),
    coverage: (CoverageFormat, &[&str]),
    mutants: (MutantsFormat, &[&str]),
) -> SuiteMeasurement {
    measure_with_coverage(lang, p, tests, (coverage.0, read(lang, coverage.1)), mutants)
}

fn measure_with_coverage(
    lang: &str,
    p: Preset,
    tests: (TestsFormat, &[&str]),
    coverage: (CoverageFormat, Vec<String>),
    mutants: (MutantsFormat, &[&str]),
) -> SuiteMeasurement {
    let dir = sample(lang);
    let mut files = Vec::new();
    files_under(&dir, &dir, &mut files);
    // The reports' `/REPO` is the sample's directory, where its files are read.
    let tree = Tree::at(&dir, files);
    let st = tree.suite(&Config::one(lang, p), lang).unwrap();
    let here = |texts: Vec<String>| -> Vec<String> {
        texts.into_iter().map(|t| t.replace("/REPO", &dir.to_string_lossy())).collect()
    };
    let t = formats::read_tests(tests.0, &read(lang, tests.1)).unwrap();
    let c = formats::read_coverage(coverage.0, &here(coverage.1)).unwrap();
    // No report named: the language has no mutation tool (MoonBit).
    let mutation = (!mutants.1.is_empty()).then(|| {
        let mut m = formats::read_mutants(mutants.0, &here(read(lang, mutants.1))).unwrap();
        for x in &mut m {
            x.file = st.resolver.resolve(&x.file).unwrap_or_else(|| x.file.clone());
        }
        m.into()
    });
    // The Rust, Go and Python samples' test runs also record what each test ran.
    let r = p.suite().reach_report;
    let reach = (!r.path.is_empty()).then(|| formats::read_reach(r.format, &here(read(lang, &["reach.txt"]))).unwrap());
    // The tests' CPU time as their wall time: the sample's reports hold no other.
    let tree_cpu = t.iter().map(|t| t.seconds).sum();
    reduce(st, t, c, reach, mutation, Timing { command_seconds: 0.0, tree_cpu, test_cpu: Default::default() })
}

/// Each redundant-test candidate with its class, task by task.
fn classes(s: &SuiteMeasurement, p: Preset) -> Vec<(String, Value)> {
    let tasks = of_measurement(s, p, &Default::default());
    let candidates = tasks
        .iter()
        .filter(|t| t.kind == TaskKind::RedundantTest)
        .flat_map(|t| t.evidence["candidates"].as_array().unwrap().clone());
    candidates.map(|c| (c["test"].as_str().unwrap().into(), c["class"].clone())).collect()
}

/// What every sample must show, whatever the language.
fn assert_the_five_situations(s: &SuiteMeasurement, p: Preset, source: &str, adult_line: u32) {
    assert_eq!(s.metrics.failures, 0, "{}: no failures", s.suite);
    assert!(s.metrics.tests >= 4, "{}: four tests, got {:?}", s.suite, s.tests);
    let tasks = of_measurement(s, p, &Default::default());
    let kinds: Vec<TaskKind> = tasks.iter().map(|t| t.kind).collect();

    let unused = s.uncovered.iter().find(|sp| sp.file == source && sp.lines >= 3);
    assert!(unused.is_some(), "{}: `unused` is uncovered: {:?}", s.suite, s.uncovered);
    // Only a MoonBit suite's task says its lines run in no test's own process (ADR 0024).
    let uncovered = tasks.iter().find(|t| t.kind == TaskKind::Uncovered).expect("an uncovered task");
    assert!(uncovered.summary.ends_with("runs under no test"), "{}", uncovered.summary);
    // Its fix asserts what the lines decide, or deletes them; running them is none.
    let steps = &uncovered.steps;
    assert!(steps.contains("asserts what these lines decide") && steps.contains("delete it"), "{steps}");
    assert!(steps.contains("A test that only runs the lines, asserting nothing they decide, is no fix"), "{steps}");

    let slow = s.tests.iter().find(|t| t.id.to_lowercase().contains("slow")).expect("slow test");
    assert!(slow.cpu >= 0.5, "{}: slow test timed: {slow:?}", s.suite);
    assert!(tasks.iter().any(|t| t.kind == TaskKind::SlowTest && t.summary.contains(&slow.id)));

    let adult_survivor =
        s.mutants.iter().any(|m| m.file == source && m.line == adult_line && m.status == MutantStatus::Survived);
    assert!(adult_survivor, "{}: the is_adult boundary mutant survives: {:?}", s.suite, s.mutants);
    assert!(kinds.contains(&TaskKind::SurvivingMutant));
    assert!(s.metrics.prod_lines > 0 && s.metrics.test_lines > 0);
}

#[test]
fn rust_sample() {
    let s = measure(
        "rust",
        Preset::Rust,
        (TestsFormat::Junit, &["junit.xml"]),
        (CoverageFormat::Lcov, &["lcov.info"]),
        (MutantsFormat::CargoMutants, &["outcomes.json"]),
    );
    assert_the_five_situations(&s, Preset::Rust, "src/lib.rs", 12);
    // the inline test module is test code, not uncovered prod code
    assert!(s.uncovered.iter().all(|sp| sp.end < 24), "{:?}", s.uncovered);
    assert_eq!(s.uncovered[0].function.as_deref(), Some("unused"));
    // Which tests ran each function: `add` the three that call it, `unused`
    // none, `is_adult`, `negate` and `triple` one each; the tests' own functions are not listed.
    let reach = s.reach.as_ref().expect("the Rust sample records reach");
    let ran = |line: u32| -> Vec<String> {
        reach.functions["src/lib.rs"][&line].iter().map(|i| reach.tests[*i as usize].id()).collect::<Vec<_>>()
    };
    assert_eq!(reach.functions["src/lib.rs"].keys().copied().collect::<Vec<_>>(), [1, 5, 11, 15, 19]);
    let mut add = ran(1);
    add.sort();
    assert_eq!(add, ["calc::tests::adds", "calc::tests::adds_again", "calc::tests::slow"]);
    assert_eq!((ran(5), ran(11)), (vec![], vec!["calc::tests::adult".to_string()]));
    assert_eq!(
        (ran(15), ran(19)),
        (vec!["calc::tests::negates".to_string()], vec!["calc::tests::triples".to_string()])
    );
    // And which source lines each ran, its own test code left out; each
    // test's own function is found, from its `fn` line.
    let lines = reach.lines.as_ref().expect("the Rust sample records lines");
    let of = |id: &str| reach.tests.iter().position(|t| t.id() == id).unwrap();
    assert_eq!(lines[of("calc::tests::adds")], [("src/lib.rs".to_string(), vec![1, 2, 3])].into());
    assert_eq!(lines[of("calc::tests::adult")], [("src/lib.rs".to_string(), vec![11, 12, 13])].into());
    let source = reach.tests[of("calc::tests::adds")].source.as_ref().unwrap();
    assert_eq!((source.file.as_str(), source.line), ("src/lib.rs", 28));
    // The copy of `adds` asserts what `adds` does: delete it; `slow` asserts another sum: read.
    let want = [("calc::tests::slow", "read"), ("calc::tests::adds_again", "asserts-contained")];
    assert_eq!(classes(&s, Preset::Rust), want.map(|(t, c)| (t.to_string(), json!(c))));
}

/// Coverage that depends on timing reaches a line in one run and misses it
/// in the next, with no code changed. Neither run may fail `check` against
/// a baseline taken from the other, nor be offered to `ratchet` as a gain.
#[test]
fn a_line_that_flaps_neither_fails_check_nor_ratchets() {
    let run = |lcov: String| Measurement {
        tree: "t".into(),
        with_mutants: false,
        suites: vec![measure_with_coverage(
            "rust",
            Preset::Rust,
            (TestsFormat::Junit, &["junit.xml"]),
            (CoverageFormat::Lcov, vec![lcov]),
            (MutantsFormat::CargoMutants, &[]),
        )],
    };
    let real = read("rust", &["lcov.info"]).remove(0);
    let reached = run(real.clone());
    let missed = run(real.replacen("DA:12,1", "DA:12,0", 1));
    let uncovered = |m: &Measurement| m.suites[0].metrics.uncovered_lines;
    assert_eq!(uncovered(&missed), uncovered(&reached) + 1);

    let cfg = CheckConfig::default();
    for (first, second) in [(&reached, &missed), (&missed, &reached)] {
        let mut base = Baseline::default();
        base = ratchet(&base, &Default::default(), first, &cfg, &[], None).unwrap();
        for m in [second, first, second] {
            let v = check(&base, m, &cfg, None);
            assert!(v.ok && v.improved.is_empty(), "{v:?}");
            base = ratchet(&base, &Default::default(), m, &cfg, &[], None).unwrap();
            assert_eq!(base.suites["rust"].uncovered_lines, uncovered(first));
        }
    }
}

/// Go's mutator reports in cargo-mutants' shape: `>=` → `>` in `IsAdult`
/// survives the sample's test of 30.
#[test]
fn go_sample() {
    let s = measure(
        "go",
        Preset::Go,
        (TestsFormat::GoTestJson, &["test.json"]),
        (CoverageFormat::GoCover, &["cover.out"]),
        (MutantsFormat::CargoMutants, &["go-mutants.json"]),
    );
    assert_the_five_situations(&s, Preset::Go, "calc.go", 14);
    // The preset's mutator runs a mutant by name; a suite may still name
    // gremlins' report, read from its real run of the same sample.
    let gremlins = formats::read_mutants(MutantsFormat::Gremlins, &read("go", &["gremlins.json"])).unwrap();
    assert!(gremlins.iter().any(|m| m.line == 14 && m.status == MutantStatus::Survived), "{gremlins:?}");
    // Each test's own run gives its lines, so the copy of the add test is
    // proposed, in the test file its func is in.
    let tasks = of_measurement(&s, Preset::Go, &Default::default());
    let redundant: Vec<_> = tasks.iter().filter(|t| t.kind == TaskKind::RedundantTest).collect();
    assert!(!redundant.is_empty(), "{tasks:#?}");
    assert!(redundant.iter().all(|t| t.files == ["calc_test.go"]), "{redundant:#?}");
    let classes_ = [("example.com/calc::TestSlow", "read"), ("example.com/calc::TestAddsAgain", "asserts-contained")];
    assert_eq!(classes(&s, Preset::Go), classes_.map(|(t, c)| (t.to_string(), json!(c))));
}

/// Python's test run records each test's lines (coverage.py's contexts),
/// so the copy of the add test is proposed, in the module its `def` is in;
/// mutmut's driver reports in cargo-mutants' shape.
#[test]
fn python_sample() {
    let s = measure(
        "python",
        Preset::Python,
        (TestsFormat::Junit, &["junit.xml"]),
        (CoverageFormat::Lcov, &["lcov.info"]),
        (MutantsFormat::CargoMutants, &["mutmut.json"]),
    );
    assert_the_five_situations(&s, Preset::Python, "src/calc.py", 12);
    let tasks = of_measurement(&s, Preset::Python, &Default::default());
    let redundant: Vec<_> = tasks.iter().filter(|t| t.kind == TaskKind::RedundantTest).collect();
    assert!(!redundant.is_empty(), "{tasks:#?}");
    assert!(redundant.iter().all(|t| t.files == ["tests/test_calc.py"]), "{redundant:#?}");
}

#[test]
fn typescript_sample() {
    let s = measure(
        "typescript",
        Preset::Typescript,
        (TestsFormat::Junit, &["junit.xml"]),
        (CoverageFormat::Lcov, &["lcov.info"]),
        (MutantsFormat::Stryker, &["mutation.json"]),
    );
    assert_the_five_situations(&s, Preset::Typescript, "src/calc.ts", 12);
}

#[test]
fn kotlin_sample() {
    let s = measure(
        "kotlin",
        Preset::Kotlin,
        (TestsFormat::Junit, &["junit-com.example.CalcTest.xml"]),
        (CoverageFormat::Jacoco, &["kover.xml"]),
        (MutantsFormat::Pitest, &["mutations.xml"]),
    );
    let source = "src/main/kotlin/com/example/Calc.kt";
    assert_the_five_situations(&s, Preset::Kotlin, source, 11);
}

/// Swift's mutator, like muter, has no `>=`→`>` swap, so the Swift sample
/// tests `isAdult(18)`: its `>=`→`<=` mutant survives. The mutator lists the
/// sample's mutants, and its run of them, each by name, reports in
/// cargo-mutants' shape.
#[test]
fn swift_sample() {
    let s = measure(
        "swift",
        Preset::Swift,
        (TestsFormat::Junit, &["xunit.xml", "xunit-swift-testing.xml"]),
        (CoverageFormat::Lcov, &["lcov.info"]),
        (MutantsFormat::CargoMutants, &["swift-mutants.json"]),
    );
    assert_the_five_situations(&s, Preset::Swift, "Sources/Calc/Calc.swift", 11);
    let listed = formats::read_mutants_list(&read("swift", &["mutants.list.json"])[0]).unwrap();
    let adult = listed.iter().find(|c| c.line == 11).unwrap();
    assert_eq!(adult.name, "Sources/Calc/Calc.swift:11:47: replace >= with <= in isAdult");
    // A suite may still name muter's report: `muter-survived.json` is its
    // run of the same sample; `muter.json` the same with the test at 30,
    // where that mutant dies.
    let muter = formats::read_mutants(MutantsFormat::Muter, &read("swift", &["muter-survived.json"])).unwrap();
    assert!(muter.iter().any(|m| m.line == 11 && m.status == MutantStatus::Survived), "{muter:?}");
    let killed = measure(
        "swift",
        Preset::Swift,
        (TestsFormat::Junit, &["xunit.xml"]),
        (CoverageFormat::Lcov, &["lcov.info"]),
        (MutantsFormat::Muter, &["muter.json"]),
    );
    assert_eq!(killed.mutants[0].status, MutantStatus::Killed);
    assert_eq!(killed.mutants[0].file, "Sources/Calc/Calc.swift");
}

/// The Swift sample's code in XcodeGen's layout, run by `xcodebuild test`:
/// its tests are xcresulttool's, each under its bundle, and the Swift
/// mutator lists and runs its mutants as in a package.
#[test]
fn xcode_sample() {
    let s = measure(
        "xcode",
        Preset::Xcode,
        (TestsFormat::XcresultTests, &[XCRESULT_TESTS]),
        (CoverageFormat::Lcov, &["lcov.info"]),
        (MutantsFormat::CargoMutants, &["swift-mutants.json"]),
    );
    assert_the_five_situations(&s, Preset::Xcode, "Calc/Calc.swift", 11);
    assert!(s.tests.iter().any(|t| t.id == "CalcTests/CalcTests/testSlow()"), "{:?}", s.tests);
    let listed = formats::read_mutants_list(&read("xcode", &["mutants.list.json"])[0]).unwrap();
    let adult = listed.iter().find(|c| c.line == 11).unwrap();
    assert_eq!(adult.name, "Calc/Calc.swift:11:47: replace >= with <= in isAdult");
}

/// An Xcode result bundle's tests of each kind, as xcresulttool gives them:
/// XCTest's and Swift Testing's, a parameterized one once; a skipped test is
/// left out and an expected failure passes.
#[test]
fn xcresult_tests_of_each_outcome() {
    let tests =
        formats::read_tests(TestsFormat::XcresultTests, &read("xcode", &["xcresult-tests-outcomes.json"])).unwrap();
    let got: Vec<(&str, bool)> = tests.iter().map(|t| (t.id.as_str(), t.passed)).collect();
    let want = [
        ("CalcTests/CalcTests/testAdds()", true),
        ("CalcTests/CalcTests/testAddsAgain()", true),
        ("CalcTests/CalcTests/testIsAdult()", true),
        ("CalcTests/CalcTests/testSlow()", true),
        ("CalcTests/MoreTests/testExpectedFailure()", true),
        ("CalcTests/MoreTests/testFails()", false),
        ("CalcTests/Clamping/adult()", true),
        ("CalcTests/Clamping/adults(age:)", true),
        ("CalcTests/Clamping/fails()", false),
    ];
    assert_eq!(got, want, "{tests:?}");
    let said: Vec<&str> = tests.iter().filter(|t| !t.passed).map(|t| t.said.as_str()).collect();
    assert_eq!(
        said,
        ["XCTAssertEqual failed: (\"4\") is not equal to (\"5\")", "Expectation failed: isAdult(3)\n3 → ()"]
    );
}

/// nextest's report says a panic three times, as the failure's message, its
/// text and the test's stderr: it is kept once, then the test's stdout.
#[test]
fn a_nextest_failure_is_said_once() {
    let tests = formats::read_tests(TestsFormat::Junit, &read("rust", &["failed/junit.xml"])).unwrap();
    let failing: Vec<_> = tests.iter().filter(|t| !t.passed).collect();
    let [t] = failing[..] else { panic!("{tests:?}") };
    assert_eq!(t.id, "calc::bad::fails");
    assert!(t.said.contains("assertion `left == right` failed: the sum\n  left: 2\n right: 3\n"), "{}", t.said);
    assert_eq!((t.said.matches("panicked at").count(), t.said.matches("printed out").count()), (1, 1), "{}", t.said);
}

/// moon writes no JUnit: its `-v` line per test is read, with no time, and
/// its coverage is Cobertura. A `test` block inside a source file is test
/// code. The turtles driver lists the sample's mutants, each named by its
/// span and turtles' id, and its run of them reports in cargo-mutants'
/// shape: `add`'s and `is_adult`'s caught, the untested `unused`'s missed.
#[test]
fn moonbit_sample() {
    let s = measure(
        "moonbit",
        Preset::Moonbit,
        (TestsFormat::MoonTest, &["moon-test.txt"]),
        (CoverageFormat::Cobertura, &["cobertura.xml"]),
        (MutantsFormat::CargoMutants, &["turtles.json"]),
    );
    let ids: Vec<(&str, bool)> = s.tests.iter().map(|t| (t.id.as_str(), t.passed)).collect();
    assert_eq!(
        ids,
        [
            ("calc/calc_test.mbt::adds", true),
            ("calc/calc_test.mbt::adds again", true),
            ("calc/calc_test.mbt::adult", true),
            ("calc/calc.mbt::adds inline", true),
            ("calc/calc_wbtest.mbt::adult at the boundary", true),
        ]
    );
    assert_eq!(s.metrics.failures, 0);
    // calc.mbt's three functions are source; its `test` block, like the
    // two test files, is test code.
    assert_eq!((s.metrics.prod_lines, s.metrics.test_lines), (13, 15), "{:?}", s.metrics);
    let unused = s.uncovered.iter().find(|sp| sp.file == "calc/calc.mbt" && (sp.start..=sp.end).contains(&8));
    assert!(unused.is_some(), "`unused` is uncovered: {:?}", s.uncovered);
    let tasks = of_measurement(&s, Preset::Moonbit, &Default::default());
    // moon's coverage holds only what runs in `moon test`'s own processes: the
    // task claims no more, and first looks for a test that starts the program
    // (ADR 0024).
    let task = tasks.iter().find(|t| t.kind == TaskKind::Uncovered && t.files == ["calc/calc.mbt"]);
    let task = task.unwrap_or_else(|| panic!("{tasks:#?}"));
    assert!(task.summary.ends_with("runs in no test's own process"), "{}", task.summary);
    assert!(task.steps.starts_with("First look for a test that starts the built program"), "{}", task.steps);
    assert!(task.steps.contains(r#"--reason "run through the built program by <that test>"#), "{}", task.steps);
    let outcomes: Vec<(u32, MutantStatus)> = s.mutants.iter().map(|m| (m.line, m.status)).collect();
    let survived = MutantStatus::Survived;
    let (killed, unused) =
        (MutantStatus::Killed, [(8, survived), (8, survived), (8, survived), (9, survived), (11, survived)]);
    assert_eq!(outcomes, [[(3, killed)].as_slice(), &unused, &[(17, killed)]].concat(), "{:?}", s.mutants);
    let listed = formats::read_mutants_list(&read("moonbit", &["mutants.list.json"])[0]).unwrap();
    assert_eq!(listed[0].name, "calc/calc.mbt:3:5: replace + with - in add [m-fba9a7c9dd585e88]");
    assert_eq!((listed[0].function.as_str(), listed.len()), ("add", s.mutants.len()));
}

/// With no test, moon records no coverage and refuses to report it: the
/// preset's test command writes an empty report, and every source line of
/// the module counts as unrun.
#[test]
fn moonbit_with_no_test_has_every_source_line_unrun() {
    let dir = sample("moonbit");
    let mut files = Vec::new();
    files_under(&dir, &dir, &mut files);
    let tree = Tree::at(&dir, files);
    let st = tree.suite(&Config::one("moonbit", Preset::Moonbit), "moonbit").unwrap();
    let command = Preset::Moonbit.suite().test_command;
    let empty = &command[command.find("<coverage").unwrap()..command.find("</coverage>").unwrap() + 11];
    let c = formats::read_coverage(CoverageFormat::Cobertura, &[empty.into()]).unwrap();
    let timing = Timing { command_seconds: 0.0, tree_cpu: 0.0, test_cpu: Default::default() };
    let s = reduce(st, Vec::new(), c, None, None, timing);
    assert_eq!((s.metrics.uncovered_lines, s.metrics.prod_lines), (13, 13), "{:?}", s.metrics);
    assert_eq!(s.metrics.tests, 0);
}

/// A workspace of two packages: `double` in `core` has no test of its own;
/// only `app`'s test reaches it. Under the preset's mutants command every
/// mutant runs the whole workspace's tests, so `app`'s test catches each of
/// `double`'s mutants.
#[test]
fn a_mutant_in_one_package_is_caught_by_another_packages_test() {
    let suite = Preset::Rust.suite();
    assert!(suite.mutants_command.contains("--test-workspace=true"), "{}", suite.mutants_command);
    let m = formats::read_mutants(MutantsFormat::CargoMutants, &read("rust-workspace", &["outcomes.json"])).unwrap();
    let double: Vec<_> = m.iter().filter(|x| x.file == "core/src/lib.rs" && x.line == 4).collect();
    assert_eq!(double.len(), 5, "{m:?}");
    assert!(double.iter().all(|x| x.status == MutantStatus::Killed), "{double:?}");
}
