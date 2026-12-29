//! The real slimfit binary on a git copy of each sample in `testdata/`,
//! its tools replaced by the stand-ins of `examples/standin/` placed first
//! on PATH (nothing else is: a tool left out is missing). Each preset's
//! command lines must reach its tools as they take them, and its reports
//! must come back as measurements; a tool that is missing, fails, or
//! writes no report must reach the agent as an error that names it.

#[allow(dead_code)]
#[path = "../examples/standin/state.rs"]
mod state;
#[allow(dead_code)]
#[path = "../crates/slimfit-service/src/tools.rs"]
mod tools;

use serde_json::{Value, json};
use state::{Fault, State};
use std::path::{Path, PathBuf};
use std::process::Command;

/// What a sample's preset runs: the stand-ins its test command and its
/// mutants command call, and the steps (tool and subcommand) they record.
struct Lang {
    name: &'static str,
    test_tools: &'static [&'static str],
    /// The build command's steps, run before the test command's.
    build_steps: &'static [&'static str],
    test_steps: &'static [&'static str],
    /// The test step that runs the tests: failing, it still writes reports.
    runs_tests: &'static str,
    /// Steps after the test run that read each test's own profile, sorted:
    /// their report is optional (without it every mutant runs every test).
    reach_steps: &'static [&'static str],
    mutants_tool: &'static str,
    mutants_step: &'static str,
    source: &'static str,
    /// Where its mutants tool lists a change's mutants and runs them by
    /// name: an edit of `source` that the pick, one of its mutants, is on.
    mutates: Option<(Edit, &'static str)>,
}

/// An edit of a file's text.
type Edit = fn(&str) -> String;

const RUST: Lang = Lang {
    name: "rust",
    test_tools: &["cargo"],
    build_steps: &[],
    // The archive, then cargo's `nextest` subcommand runs `cargo-nextest`.
    test_steps: &["cargo llvm-cov", "cargo nextest", "cargo-nextest nextest"],
    runs_tests: "cargo-nextest nextest",
    // The whole run's coverage, then each test's.
    reach_steps: &[
        "llvm-cov export",
        "llvm-cov export",
        "llvm-cov export",
        "llvm-cov export",
        "llvm-cov export",
        "llvm-cov export",
        "llvm-cov export",
        "llvm-profdata merge",
        "llvm-profdata merge",
        "llvm-profdata merge",
        "llvm-profdata merge",
        "llvm-profdata merge",
        "llvm-profdata merge",
        "llvm-profdata merge",
    ],
    mutants_tool: "cargo",
    mutants_step: "cargo mutants",
    source: "src/lib.rs",
    mutates: Some((|s| s.to_string() + "pub fn a_change() {}\n", PICK_KILLED)),
};
const GO: Lang = Lang {
    name: "go",
    test_tools: &["go"],
    build_steps: &["go test"],
    test_steps: &["go test"],
    runs_tests: "go test",
    // Its package listed and its test binary built, which lists the tests
    // and runs each on its own.
    reach_steps: &[
        "1.test -test.list",
        "1.test -test.run",
        "1.test -test.run",
        "1.test -test.run",
        "1.test -test.run",
        "1.test -test.run",
        "1.test -test.run",
        "go list",
        "go test -c",
    ],
    // `go build` builds the preset's mutator, which runs it.
    mutants_tool: "go",
    mutants_step: "go-mutants",
    source: "calc.go",
    mutates: Some((|s| s.replace("return a + b", "return a + b // a change"), GO_PICK)),
};
const TYPESCRIPT: Lang = Lang {
    name: "typescript",
    test_tools: &["npx"],
    build_steps: &[],
    test_steps: &["npx vitest"],
    runs_tests: "npx vitest",
    reach_steps: &[],
    mutants_tool: "npx",
    mutants_step: "npx stryker",
    source: "src/calc.ts",
    mutates: None,
};
const KOTLIN: Lang = Lang {
    name: "kotlin",
    test_tools: &["gradlew"],
    build_steps: &["gradlew test"],
    test_steps: &["gradlew test"],
    runs_tests: "gradlew test",
    reach_steps: &[],
    mutants_tool: "gradlew",
    mutants_step: "gradlew pitest",
    source: "src/main/kotlin/com/example/Calc.kt",
    mutates: None,
};
const SWIFT: Lang = Lang {
    name: "swift",
    test_tools: &["swift", "xcrun"],
    build_steps: &["swift build"],
    // `xcrun swift` finds the toolchain, here with nothing to run each test alone.
    test_steps: &["swift test", "swift package", "xcrun llvm-cov", "xcrun swift"],
    runs_tests: "swift test",
    reach_steps: &[],
    // `swiftc` compiles the preset's mutator, which runs it.
    mutants_tool: "swiftc",
    mutants_step: "swift-mutants",
    source: "Sources/Calc/Calc.swift",
    mutates: Some((|s| s.replace("return a + b", "return a + b // a change"), SWIFT_PICK)),
};
const XCODE: Lang = Lang {
    name: "xcode",
    test_tools: &["xcodebuild", "xcodegen", "xcrun"],
    // Each xcodebuild generates the project from `project.yml` first.
    build_steps: &["xcodegen generate", "xcodebuild build-for-testing"],
    test_steps: &["xcodegen generate", "xcodebuild test-without-building", "xcrun xcresulttool", "xcrun llvm-cov"],
    runs_tests: "xcodebuild test-without-building",
    reach_steps: &[],
    // The Swift preset's mutator.
    mutants_tool: SWIFT.mutants_tool,
    mutants_step: SWIFT.mutants_step,
    source: "Calc/Calc.swift",
    mutates: Some((|s| s.replace("return a + b", "return a + b // a change"), XCODE_PICK)),
};
const PYTHON: Lang = Lang {
    name: "python",
    test_tools: &["uv"],
    build_steps: &["uv true"],
    test_steps: &["uv pytest"],
    runs_tests: "uv pytest",
    // coverage.py's data, read for what each test ran.
    reach_steps: &["uv python -"],
    mutants_tool: "uv",
    mutants_step: "uv python python-mutants.py",
    source: "src/calc.py",
    mutates: Some((|s| s.replace("return a + b", "return a + b  # a change"), PYTHON_PICK)),
};

const MOONBIT: Lang = Lang {
    name: "moonbit",
    test_tools: &["moon"],
    build_steps: &["moon test --build-only"],
    test_steps: &["moon coverage clean", "moon test", "moon test --dry-run", "moon coverage report"],
    runs_tests: "moon test",
    reach_steps: &[],
    // `uv` runs the preset's turtles driver.
    mutants_tool: "uv",
    mutants_step: "uv python moonbit-mutants.py",
    source: "calc/calc.mbt",
    mutates: Some((|s| s.replace("  a + b\n", "  a + b // a change\n"), MOONBIT_PICK)),
};

/// The tools the stand-in binary answers to, and what slimfit and the
/// presets' shell lines need from the host.
const STANDINS: &[&str] = &[
    "cargo",
    "cargo-nextest",
    "llvm-profdata",
    "llvm-cov",
    "go",
    "swift",
    "swiftc",
    "xcrun",
    "xcodebuild",
    "xcodegen",
    "npx",
    "uv",
    "moon",
];
const HOST: &[&str] = &[
    "sh", "git", "find", "head", "basename", "mv", "cat", "sed", "grep", "xargs", "getconf", "cut", "sort", "mkdir",
    "nice", "env", "awk", "perl", "plutil",
];

struct Sample {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    bin: PathBuf,
    state: PathBuf,
    /// Where a tool's stand-in is linked: on PATH, or in the repository for `./gradlew`.
    links: Vec<(&'static str, PathBuf)>,
}

fn standin() -> PathBuf {
    let p = Path::new(env!("CARGO_BIN_EXE_slimfit")).parent().unwrap().join("examples/standin");
    assert!(p.exists(), "no stand-in at {}: `cargo build --examples`", p.display());
    p
}

fn on_path(name: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} is not on PATH"))
}

/// The directories the tools write their builds and reports in, by name
/// (Stryker's `reports`; a sample keeps its real reports there too).
const BUILT: &[&str] = &["reports", "node_modules", ".build", "build", "target", ".gradle", ".out"];

/// Every file under `dir` by path, with its bytes (a symlink, its target),
/// except git's and the tools' builds (`BUILT`).
fn snapshot(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let (name, path, kind) = (e.file_name(), e.path(), e.file_type().unwrap());
        if name == ".git" || BUILT.contains(&&*name.to_string_lossy()) {
            continue;
        }
        if kind.is_symlink() {
            files.insert(path.clone(), std::fs::read_link(&path).unwrap().into_os_string().into_encoded_bytes());
        } else if kind.is_dir() {
            files.extend(snapshot(&path));
        } else {
            files.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    files
}

fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in std::fs::read_dir(src).unwrap().flatten() {
        let name = e.file_name();
        if BUILT.contains(&&*name.to_string_lossy()) {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dst.join(&name));
        } else {
            std::fs::copy(e.path(), dst.join(&name)).unwrap();
        }
    }
}

fn git(repo: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.email=t@slimfit", "-c", "user.name=t"])
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok, "git {args:?}");
}

impl Sample {
    /// A committed copy of `testdata/<lang>`, every stand-in linked.
    fn new(lang: &Lang) -> Sample {
        let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata").join(lang.name);
        let tmp = tempfile::tempdir().unwrap();
        let (repo, bin, state) = (tmp.path().join("repo"), tmp.path().join("bin"), tmp.path().join("state.json"));
        copy_tree(&testdata, &repo);
        std::fs::create_dir_all(&bin).unwrap();
        for h in HOST {
            std::os::unix::fs::symlink(on_path(h), bin.join(h)).unwrap();
        }
        let mut links: Vec<_> = STANDINS.iter().map(|t| (*t, bin.join(t))).collect();
        links.push(("gradlew", repo.join("gradlew")));
        for (_, l) in &links {
            let _ = std::fs::remove_file(l);
            std::os::unix::fs::symlink(standin(), l).unwrap();
        }
        State { reports: testdata.join("reports"), ..State::default() }.save(&state);
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "sample"]);
        // The branch changes land on: what HEAD adds since is the change.
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        Sample { _tmp: tmp, repo, bin, state, links }
    }

    /// slimfit's exit status, its JSON, and its stderr.
    fn slimfit(&self, args: &[&str]) -> (i32, Value, String) {
        self.slimfit_with(args, &[])
    }

    fn output(&self, args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_slimfit"))
            .args(args)
            .current_dir(&self.repo)
            .env("PATH", &self.bin)
            // cargo's own bin directory, where doctor looks for its subcommands: empty.
            .env("CARGO_HOME", self.bin.with_file_name("cargo-home"))
            // Where a MoonBit suite's tools are looked for after PATH: empty too.
            .env("MOON_HOME", self.bin.with_file_name("moon-home"))
            .env("HOME", self.bin.with_file_name("home"))
            // Where the Rust preset finds llvm-profdata and llvm-cov, as cargo llvm-cov does.
            .env("LLVM_TOOLS", &self.bin)
            .env(state::ENV, &self.state)
            // As when these tests run on a mutant of slimfit: no command but its own mutants run sees it.
            .env("SLIMFIT_MUTANT", "1")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    /// [`Sample::slimfit`], with `env` set too.
    fn slimfit_with(&self, args: &[&str], env: &[(&str, &str)]) -> (i32, Value, String) {
        let out = self.output(args, env);
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let json = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("slimfit {args:?}: {e}; stdout {:?}; stderr {stderr}", out.stdout));
        (out.status.code().unwrap(), json, stderr)
    }

    /// A dry run: it answers, as `would_write`, the files named in `files`
    /// and no others, and leaves the tree as it was, byte for byte.
    fn dry_run(&self, args: &[&str], files: &[&str]) -> Value {
        let before = snapshot(&self.repo);
        let answer = self.ok(args);
        let after = snapshot(&self.repo);
        let changed: Vec<_> = before.keys().chain(after.keys()).filter(|p| before.get(*p) != after.get(*p)).collect();
        assert!(changed.is_empty(), "slimfit {args:?} wrote {changed:?}");
        let would = answer["would_write"].as_object().unwrap_or_else(|| panic!("{answer:#}"));
        assert_eq!(would.keys().collect::<Vec<_>>(), files, "slimfit {args:?}");
        answer
    }

    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.repo.join(path)).unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, json, stderr) = self.slimfit(args);
        assert_eq!(code, 0, "slimfit {args:?}: {json:#}\n{stderr}");
        json
    }

    /// slimfit's error, its faults one per line, which must name each word
    /// in `names`; each fault carries a fix.
    fn error(&self, args: &[&str], names: &[&str]) -> String {
        let (code, json, stderr) = self.slimfit(args);
        assert_eq!(code, 2, "slimfit {args:?}: {json:#}\n{stderr}");
        let e = faults(&json);
        for n in names {
            assert!(e.contains(n), "slimfit {args:?}: the error does not name {n:?}: {e}");
        }
        e
    }

    /// Sets the tests that fail in the mutants' copy, each while its source holds the text.
    fn copy_fails(&self, tests: &[(&str, &str)]) {
        let copy_fails = tests.iter().map(|(t, text)| (t.to_string(), text.to_string())).collect();
        State { copy_fails, ..self.state() }.save(&self.state);
    }

    fn state(&self) -> State {
        State::load(&self.state)
    }

    /// Recorded calls since the last `take`, by step.
    fn take(&self) -> Vec<state::Call> {
        let mut s = self.state();
        let calls = std::mem::take(&mut s.calls);
        s.save(&self.state);
        calls
    }

    fn steps(&self) -> Vec<String> {
        self.take().into_iter().map(|c| c.step).collect()
    }

    fn fault(&self, step: &str, f: Option<Fault>) {
        let mut s = self.state();
        match f {
            Some(f) => s.faults.insert(step.into(), f),
            None => s.faults.remove(step),
        };
        s.save(&self.state);
    }

    fn unlink(&self, tool: &str) -> PathBuf {
        let l = self.links.iter().find(|(t, _)| *t == tool).unwrap().1.clone();
        std::fs::remove_file(&l).unwrap();
        l
    }

    fn relink(&self, link: &Path) {
        std::os::unix::fs::symlink(standin(), link).unwrap();
    }
}

/// Check the plan as text. Consuming it with ringmaster would start workers.
#[test]
fn next_plan_prints_the_selected_tasks_and_nothing_else() {
    let s = Sample::new(&RUST);
    let plan = |args: &[&str]| {
        let out = s.output(&[&["next", "--plan"][..], args].concat(), &[]);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    for args in [&["next", "--plan"][..], &["next", "--plan", "--kind", "unknown"]] {
        let out = s.output(args, &[]);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty() && String::from_utf8_lossy(&out.stderr).contains("\"error\""), "{out:?}");
    }
    s.ok(&["init"]);
    s.take();
    let next = s.ok(&["next", "--all"]);
    let tasks = next["tasks"].as_array().unwrap();
    assert!(tasks.len() > 1, "{next:#}");
    let all = plan(&["--all"]);
    let blocks: Vec<_> = all.strip_prefix("=== ").unwrap().split("\n\n=== ").collect();
    assert_eq!(blocks.len(), tasks.len(), "{all}");
    for (i, (block, task)) in blocks.iter().zip(tasks).enumerate() {
        let (header, body) = block.split_once("\n\n").unwrap();
        let kind = task["kind"].as_str().unwrap();
        let mut expected = format!("slimfit-{kind}-{}", i + 1);
        let files: Vec<_> = task["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
        if !files.is_empty() {
            expected += &format!("\nfiles: {}", files.join(", "));
        }
        assert_eq!(header, format!("{expected}\nkind: {kind}"));
        assert!(body.starts_with("Read `slimfit next --help`"));
        for key in ["suite", "summary", "steps", "accept"] {
            assert!(body.contains(task[key].as_str().unwrap()), "{key} missing in {body}");
        }
        assert!(body.contains(&task["evidence"].to_string()), "{body}");
    }
    assert_eq!(plan(&[]), format!("=== {}\n", blocks[0]));
    let filtered = plan(&["--kind", "redundant-test"]);
    assert!(filtered.starts_with("=== slimfit-redundant-test-1\n"), "{filtered}");
    assert!(plan(&["--all", "--kind", "failing-test"]).is_empty());
    assert!(s.take().is_empty(), "formatting a plan reuses the measurement");
}

/// Every sample in turn, in one test: one process. A freshly built binary's
/// first run waits while macOS checks it (0.17-0.34s at load ~20), and every
/// process that runs it meanwhile waits too; a test per sample, all started
/// at once, each counted that wait (slimfit#27). The Rust sample also serves
/// `doctor` before `init`, and every command's printed keys.
#[test]
fn every_preset_through_its_standins() {
    let s = Sample::new(&RUST);
    let doctor = doctor_names_each_fix_and_changes_nothing(&s);
    let mut printed = measures_through_its_tools(&s, &RUST, true);
    printed.push(("doctor", doctor));
    rust(&s, &mut printed);
    every_printed_key_is_on_its_page(&printed);
    faults_reach_the_agent(&s, &RUST);
    rust_test_args();
    rust_keeps_a_test_out_of_mutant_runs();
    rust_kills_no_mutant_by_a_test_that_fails_unmutated();
    rust_runs_failed_tests_again_on_the_mutant();
    rust_names_a_setup_script_that_fails_unmutated();
    rust_runs_every_test_whatever_fails();
    rust_mutates_a_file_its_crate_climbs_to();
    a_red_check_says_what_each_failing_test_said();

    go();
    swift();
    swift_testing();
    swift_modules();
    xcode();
    xcode_bundles();
    python();
    moonbit();
    redundant_test_walk();
    for lang in [&TYPESCRIPT, &KOTLIN] {
        let s = Sample::new(lang);
        measures_through_its_tools(&s, lang, false);
        faults_reach_the_agent(&s, lang);
    }
    a_suite_that_cannot_pick_is_left_out();
    moonbit_kills_no_mutant_by_a_test_that_fails_unmutated();
    go_kills_no_mutant_by_a_test_that_fails_unmutated();
    moonbit_test_args();
    moonbit_toolchain_off_path();
    moonbit_unmutated_run_has_a_limit_of_its_own();
    swift_and_xcode_rerun_failed_tests_on_mutant();
}

/// `doctor` reads and writes nothing: on a fresh sample it says to run
/// `init` and names the tools the detected suite needs that are not on
/// PATH (the stand-ins are `cargo` and `cargo-nextest`), and exits 0. The load is the
/// host's own, so a `host_busy` finding is left out.
fn doctor_names_each_fix_and_changes_nothing(s: &Sample) -> Value {
    let status = || {
        let out =
            Command::new("git").args(["status", "--porcelain", "--ignored"]).current_dir(&s.repo).output().unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let before = status();
    let found = |doctor: &Value| -> Vec<(String, String)> {
        doctor["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] != "host_busy")
            .map(|f| {
                (f["kind"].as_str().unwrap().into(), f["what"].as_str().unwrap().split(' ').next().unwrap().into())
            })
            .collect()
    };
    let doctor = s.ok(&["doctor"]);
    let tool = |exe: &str| ("tool_missing".to_string(), exe.to_string());
    let want = vec![("no_config".to_string(), "no".to_string()), tool("cargo-llvm-cov"), tool("cargo-mutants")];
    assert_eq!(found(&doctor), want, "{doctor:#}");
    assert!(doctor["next"].as_str().unwrap().contains("slimfit init"), "{doctor:#}");
    assert!(doctor["host"]["cores"].as_u64() >= Some(1), "{doctor:#}");
    assert_eq!(status(), before, "doctor changed the working tree");
    assert_eq!(s.steps(), Vec::<String>::new(), "doctor ran a tool");
    doctor
}

/// `init` runs the preset's test tools once each, and no mutant; `next`
/// and `check` then work from that measurement. A preset whose mutants tool
/// cannot list a change's mutants and run them by name is left out of
/// `--mutants`, and runs nothing (`a_suite_that_cannot_pick_is_left_out`:
/// beside one that can). With
/// `dry`, `init` and `ratchet` are each asked first with `--dry-run`, which
/// writes nothing and answers what the real run then writes (on one
/// sample: what a dry run writes does not depend on the language). What
/// each command printed, by command.
fn measures_through_its_tools(s: &Sample, lang: &Lang, dry: bool) -> Vec<(&'static str, Value)> {
    let mut printed = Vec::new();
    if dry {
        let files = [".gitignore", ".slimfit/baseline.json", "slimfit.toml"];
        printed.push(("init", s.dry_run(&["init", "--dry-run"], &files)));
        s.take();
    }
    let init = s.ok(&["init"]);
    // The test run's steps in order; its tests' profiles are read in parallel, in any order.
    let mut steps = s.steps();
    steps[lang.build_steps.len() + lang.test_steps.len()..].sort();
    assert_eq!(steps, [lang.build_steps, lang.test_steps, lang.reach_steps].concat(), "{}", lang.name);
    // Rust's runner and Go's runs of each test record each test's CPU
    // time, as many as ran; the others' test commands record none.
    let records = std::fs::read_dir(s.repo.join(".slimfit/out").join(lang.name).join("test-cpu")).unwrap().count();
    assert_eq!(records, if ["rust", "go"].contains(&lang.name) { 6 } else { 0 }, "{}", lang.name);
    let base = s.read(".slimfit/baseline.json");
    if let Some((_, dry)) = printed.first() {
        // What the dry run said it would write, but for `test_seconds` (CPU
        // time differs from run to run).
        let would = &dry["would_write"];
        for f in [".gitignore", "slimfit.toml"] {
            assert_eq!(s.read(f), would[f], "{}: {f}", lang.name);
        }
        let held = |text: &str| {
            let mut b: Value = serde_json::from_str(text).unwrap();
            b["suites"][lang.name]["test_seconds"] = Value::Null;
            b["measured"][lang.name]["test_seconds"] = Value::Null;
            b
        };
        assert_eq!(held(&base), held(would[".slimfit/baseline.json"].as_str().unwrap()), "{}", lang.name);
    }
    let b = &init["baseline"][lang.name];
    assert!(b["tests"].as_u64() >= Some(4) && b["failures"] == 0, "{}: {b:#}", lang.name);
    assert!(b["uncovered_lines"].as_u64() > Some(0) && b.get("mutants").is_none(), "{}: {b:#}", lang.name);

    let next = s.ok(&["next", "--all"]);
    let tasks = next["tasks"].as_array().unwrap();
    assert!(tasks.iter().any(|t| t["kind"] == "uncovered" && t["files"][0] == lang.source), "{}: {next:#}", lang.name);
    if lang.mutates.is_none() {
        let listed = s.ok(&["check", "--mutants"]);
        assert_eq!((&listed["candidates"], &listed["notes"]), (&json!({}), &json!([left_out(lang.name)])));
    }
    let check = s.ok(&["check"]);
    if dry {
        printed.extend(dry_ratchet(s, lang, &base));
    }
    assert_eq!(s.steps(), Vec::<String>::new(), "{}: the commands after init reuse its measurement", lang.name);
    printed.extend([("init", init), ("next", next), ("check", check)]);
    printed
}

/// The note `check --mutants` lists a suite it leaves out with.
fn left_out(suite: &str) -> String {
    format!("mutants not listed in suite {suite}: its mutation tool cannot run a mutant by name")
}

/// A Go suite and a TypeScript one, each at its preset's settings, both
/// changed, the record held at the base (`mutants_target`): `--mutants`
/// lists Go's candidates and names the suite left out, the picks run in Go
/// alone, and their record is all the range owes.
fn a_suite_that_cannot_pick_is_left_out() {
    let s = Sample::new(&GO);
    let testdata = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    copy_tree(&testdata.join("typescript"), &s.repo.join("web"));
    // The two samples' reports share no name: one directory holds both.
    let reports = s.bin.with_file_name("reports");
    for lang in ["go", "typescript"] {
        copy_tree(&testdata.join(lang).join("reports"), &reports);
    }
    State { reports, ..s.state() }.save(&s.state);
    s.ok(&["init"]);
    let cfg = s.read("slimfit.toml").replace("[check]\n", "[check]\nmutants_target = \"origin/main\"\n");
    std::fs::write(s.repo.join("slimfit.toml"), cfg).unwrap();
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "adopt"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    for (file, edit) in
        [("calc.go", GO.mutates.unwrap().0), ("web/src/calc.ts", |t| t.to_string() + "export const a = 1;\n")]
    {
        std::fs::write(s.repo.join(file), edit(&s.read(file))).unwrap();
    }
    git(&s.repo, &["commit", "-qam", "a change"]);
    s.take();

    let target = ["--target", "origin/main"];
    let listed = s.ok(&[&["check", "--mutants"], &target[..]].concat());
    let candidates = listed["candidates"].as_object().unwrap();
    assert_eq!(candidates.keys().collect::<Vec<_>>(), ["go"], "{listed:#}");
    assert_eq!(candidates["go"][0]["name"], GO_PICK, "{listed:#}");
    assert_eq!(listed["notes"], json!([left_out("web")]), "{listed:#}");
    let ran = s.ok(&[&["check", "--mutants", GO_PICK, "--why", "the sum"], &target[..]].concat());
    assert_eq!(ran["mutated"]["go"]["picks"][0]["outcome"], "killed", "{ran:#}");
    assert_eq!(ran["mutated"]["web"]["picks"], json!([]), "{ran:#}");
    s.ok(&[&["record-mutants", "--picker", "p:1:m", "--author", "a:2:m"], &target[..]].concat());
    s.ok(&[&["check"], &target[..]].concat());
    let steps = s.steps();
    assert!(steps.iter().any(|t| t == GO.mutants_step), "{steps:?}");
    assert!(!steps.iter().any(|t| t == TYPESCRIPT.mutants_step), "{steps:?}");
}

/// Two changes add 33 and 26 lines. Only an explicit target of the
/// first merge should exclude the lower change and its records.
#[test]
fn a_stacked_landing_holds_its_own_change() {
    const ONTO: &str = "FACTORIUM_MERGED_ONTO";
    let s = Sample::new(&GO);
    s.ok(&["init"]);
    // The suite's commands do not see it: a test of theirs may run slimfit on another repository.
    let setup = format!("[[suite]]\nsetup = 'test -z \"${ONTO}\"'\n");
    let toml = s.read("slimfit.toml").replacen("[[suite]]\n", &setup, 1);
    std::fs::write(s.repo.join("slimfit.toml"), &toml).unwrap();
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "adopt"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let write = |path: &str, text: &str| {
        let path = s.repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    git(&s.repo, &["update-ref", "refs/remotes/origin/tip", "HEAD"]);
    for (name, lines) in [("lower", 33), ("upper", 26)] {
        git(&s.repo, &["checkout", "-qb", name, "origin/main"]);
        let vars: String = (1..lines).map(|i| format!("var {name}{i} = {i}\n")).collect();
        write(&format!("{name}.go"), &format!("package calc\n{vars}"));
        if name == "lower" {
            write(".slimfit/mutants/l.json", r#"{"picker": "p", "author": "a", "none": "constants"}"#);
            let growth = r#"{"tree": "t", "lines": 33, "serves": "s", "considered": "c", "reviewer": "r", "author": "a", "as_is": "w"}"#;
            write(".slimfit/growth/l.json", growth);
        } else {
            // A line with mutants to pick: constants alone owe no record of theirs.
            write("calc.go", &s.read("calc.go").replace("return a + b\n", "return a + b // the sum\n"));
        }
        git(&s.repo, &["add", "-A"]);
        git(&s.repo, &["commit", "-qm", name]);
        git(&s.repo, &["checkout", "-q", "--detach", "origin/tip"]);
        git(&s.repo, &["merge", "-q", "--no-ff", "--no-edit", name]);
        git(&s.repo, &["update-ref", "refs/remotes/origin/tip", "HEAD"]);
    }
    // What the upper was merged onto: the lower's merge.
    let onto = std::fs::read_to_string(s.repo.join(".git/ORIG_HEAD")).unwrap();
    let target = ["--target", onto.trim()];
    let stale = [(ONTO, onto.trim())];
    let missing = "0123456789012345678901234567890123456789";
    let growth = |args: &[&str], env: &[(&str, &str)]| {
        let (code, json, stderr) = s.slimfit_with(&[&["check", "--growth"], args].concat(), env);
        assert_eq!(code, 0, "{json:#}\n{stderr}");
        (json["growth"].as_i64().unwrap(), json["owed"].as_bool().unwrap(), json["landing"].clone())
    };
    let (lines, owed, l) = growth(&target, &[]);
    assert_eq!((lines, owed), (26, false), "{l:#}");
    assert_eq!((&l["target"], &l["from"]), (&json!(target[1]), &json!(target[1])));
    assert_eq!((&l["records"], &l["growth_records"]), (&json!([]), &json!([])));
    assert_eq!(growth(&[], &[]).0, 59);
    assert_eq!(growth(&[], &stale).0, 59, "an old environment variable cannot narrow the check");
    assert_eq!(growth(&["--target", "origin/main"], &[(ONTO, missing)]).0, 59);

    // Past its allowance, the upper owes both records: the lower's are not its.
    write("slimfit.toml", &toml.replace("growth_allowance = 50", "growth_allowance = 20"));
    let owes = |args: &[&str]| -> Vec<String> {
        let (_, json, stderr) = s.slimfit_with(&[&["check"], args].concat(), &stale);
        let found = json["verdict"]["violations"].as_array().unwrap_or_else(|| panic!("{json:#}\n{stderr}"));
        found.iter().map(|v| v["metric"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(owes(&target), ["unrecorded_mutants", "unrecorded_growth"]);
    assert_eq!(owes(&[]), [""; 0], "without it, the lower's records count");

    let (code, json, _) = s.slimfit(&["check", "--growth", "--target", missing]);
    assert!(code == 2 && faults(&json).contains(missing), "{json:#}");
}

/// A bound with room to tighten: `ratchet --dry-run` answers exactly the
/// baseline `ratchet` then writes, and nothing once it is written.
fn dry_ratchet(s: &Sample, lang: &Lang, base: &str) -> Vec<(&'static str, Value)> {
    let b: Value = serde_json::from_str(base).unwrap();
    let mut looser = b.clone();
    looser["suites"][lang.name]["uncovered_lines"] =
        (b["suites"][lang.name]["uncovered_lines"].as_u64().unwrap() + 5).into();
    std::fs::write(s.repo.join(".slimfit/baseline.json"), serde_json::to_string_pretty(&looser).unwrap()).unwrap();
    let would = s.dry_run(&["ratchet", "--dry-run"], &[".slimfit/baseline.json"]);
    let ratchet = s.ok(&["ratchet"]);
    assert_eq!(s.read(".slimfit/baseline.json"), would["would_write"][".slimfit/baseline.json"], "{}", lang.name);
    assert_eq!(s.read(".slimfit/baseline.json"), base, "{}", lang.name);
    let none = s.dry_run(&["ratchet", "--dry-run"], &[]);
    vec![("ratchet", would), ("ratchet", ratchet), ("ratchet", none)]
}

/// Real reports of the sample with failing tests added (`reports/failed/`),
/// JUnit's and moon's: `check` prints each one's own message on stderr, the
/// measurement cached or not, and stdout stays its one answer. Green, it
/// prints none.
fn a_red_check_says_what_each_failing_test_said() {
    let junit =
        ["python: tests.test_calc::test_fails failed", "E       assert 2 == 3\n  E        +  where 2 = add(1, 1)"];
    let moon = [
        "moonbit: calc/calc_test.mbt::fails by assert failed",
        "calc/calc_test.mbt:22:3-22:32@example/calc FAILED: `2 != 3`\n  diff:\n  -2 +3",
        "moonbit: calc/calc_test.mbt::fails by inspect failed",
        "  -x\n  +b",
        "FAILED: line one\n  line two",
    ];
    for (lang, report, says) in [(&PYTHON, "junit.xml", &junit[..]), (&MOONBIT, "moon-test.txt", &moon[..])] {
        let s = Sample::new(lang);
        s.ok(&["init"]);
        let (code, json, stderr) = s.slimfit(&["check", "--fresh"]);
        assert_eq!(code, 0, "{}: {json:#}\n{stderr}", lang.name);
        assert!(!stderr.contains(" failed"), "{}: {stderr}", lang.name);
        // The sample's reports, this one with failing tests in it.
        let (reports, red) = (s.state().reports, s.bin.with_file_name("red"));
        std::fs::create_dir(&red).unwrap();
        for e in std::fs::read_dir(&reports).unwrap().flatten().filter(|e| e.path().is_file()) {
            std::fs::copy(e.path(), red.join(e.file_name())).unwrap();
        }
        std::fs::copy(reports.join("failed").join(report), red.join(report)).unwrap();
        State { reports: red, ..s.state() }.save(&s.state);
        for args in [&["check", "--fresh"][..], &["check"]] {
            let (code, json, stderr) = s.slimfit(args);
            assert_eq!((code, &json["verdict"]["ok"]), (1, &false.into()), "{json:#}\n{stderr}");
            for said in says {
                assert!(stderr.contains(said), "{} {args:?}: no {said:?} in {stderr}", lang.name);
            }
        }
    }
}

/// An error's faults, one per line, each followed by its fix; a fault
/// with no fix fails.
fn faults(json: &Value) -> String {
    let faults = json["error"].as_array().unwrap_or_else(|| panic!("no list of faults: {json:#}"));
    faults
        .iter()
        .map(|f| {
            let (fault, fix) = (f["fault"].as_str().unwrap(), f["fix"].as_str().unwrap_or_default());
            assert!(!fix.is_empty(), "a fault with no fix: {f:#}");
            format!("{fault}\nfix: {fix}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A test or mutants tool that is missing, exits non-zero, or writes no
/// report. A failing exit alone is no error: failing tests still write
/// their reports (a mutants tool's exit is covered in `rust`). No report
/// is, and the error names the report and ends with the tool's own words.
/// The mutants tool runs only on a change, and only where it can list its
/// mutants and run them by name (all but TypeScript's and Kotlin's); its listing runs
/// first, and fails only with a failing exit.
fn faults_reach_the_agent(s: &Sample, lang: &Lang) {
    let mutates = lang.mutates.is_some();
    let mut tools = lang.test_tools.to_vec();
    let args: &[&str] = if let Some((change, pick)) = lang.mutates {
        let source = s.repo.join(lang.source);
        std::fs::write(&source, change(&std::fs::read_to_string(&source).unwrap())).unwrap();
        // A mutants tool that also runs the tests is missing for them first.
        if !tools.contains(&lang.mutants_tool) {
            tools.push(lang.mutants_tool);
        }
        &["check", "--mutants", pick, "--why", "w", "--fresh"]
    } else {
        &["next", "--fresh"]
    };
    for tool in tools {
        // The listing runs first: only the mutants tool missing fails it.
        let missing =
            if mutates && tool == lang.mutants_tool { "listed no mutants of the change" } else { "_report at" };
        let link = s.unlink(tool);
        s.error(args, &[missing, "fix: fix the command's failure in its log", tool]);
        s.relink(&link);
    }
    let no_report = Some(Fault { exit: 0, no_report: true, ..Fault::default() });
    let (first, mutants) = (lang.runs_tests, lang.mutants_step);
    s.fault(first, Some(Fault { exit: 3, ..Fault::default() }));
    if mutates {
        // A listing with no report and exit 0 is cargo-mutants' empty one
        // (`rust`): the listing that fails also exits non-zero.
        s.fault(mutants, Some(Fault { exit: 1, no_report: true, ..Fault::default() }));
    }
    let (code, json, stderr) = s.slimfit(args);
    if mutates {
        // The listing runs first: the tool's own words reach the agent, and nothing is measured.
        assert_eq!(code, 2, "{}: {json:#}\n{stderr}", lang.name);
        assert!(faults(&json).contains(&format!("standin {mutants}: writing no report")), "{json:#}");
        s.fault(mutants, None);
    }
    let (code, json, stderr) = s.slimfit(args);
    assert!(stderr.contains("test command exited exit status: 3"), "{}: {first}: {stderr}", lang.name);
    assert_eq!(code, 0, "{}: {json:#}\n{stderr}", lang.name);
    s.fault(first, None);
    s.fault(mutants, None);
    // cargo's `nextest` writes nothing: `cargo-nextest` does. Nor does
    // `moon coverage clean`, which only deletes the last run's data, or
    // `moon test --dry-run`, which only prints its plan, or `xcodegen
    // generate`, which writes the project, or `xcrun -f swift`, which prints a
    // path, or `swift package describe`, which prints the targets.
    let writes_none = [
        "cargo nextest",
        "moon coverage clean",
        "moon test --dry-run",
        "xcodegen generate",
        "xcrun swift",
        "swift package",
    ];
    for step in lang.test_steps.iter().filter(|s| !writes_none.contains(*s)) {
        s.fault(step, no_report);
        s.error(
            args,
            &["_report at", "fix: fix the command's failure in its log", &format!("standin {step}: writing no report")],
        );
        s.fault(step, None);
    }
}

/// Three picks of the Rust sample's real list, one per function: caught,
/// missed, caught.
const PICK_KILLED: &str = "src/lib.rs:2:7: replace + with - in add";
const PICK_MISSED: &str = "src/lib.rs:6:5: replace unused -> i64 with 0";
const PICK_ADULT: &str = "src/lib.rs:12:9: replace >= with < in is_adult";

/// The Rust sample, measured, in the states that make each command print
/// its optional keys: violations, improvements, loosenings, the change's
/// candidates, its picks and their record. A changed line gives
/// cargo-mutants the change's diff; `--all-mutants` is refused.
fn rust(s: &Sample, printed: &mut Vec<(&'static str, Value)>) {
    let mut run = |cmd: &'static str, args: &[&str], code: i32| -> Value {
        let mut all = vec![cmd];
        all.extend(args);
        let (got, json, stderr) = s.slimfit(&all);
        assert_eq!(got, code, "slimfit {all:?}: {json:#}\n{stderr}");
        printed.push((cmd, json.clone()));
        json
    };
    let baseline = s.repo.join(".slimfit/baseline.json");
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut b: Value = serde_json::from_str(&std::fs::read_to_string(&baseline).unwrap()).unwrap();
        f(&mut b["suites"]["rust"]);
        std::fs::write(&baseline, serde_json::to_string(&b).unwrap()).unwrap();
    };

    run("next", &[], 0);
    // Redundant tests are proposed from each test's lines: `adds`,
    // `adds_again` and `slow` run the same lines, so each is proposed but
    // the one that measured least CPU, which is noise: which one that is,
    // the test does not ask. Kept, with a reason, it is not proposed again.
    let proposed = |next: &Value| -> Vec<String> {
        let tasks = next["tasks"].as_array().unwrap().iter();
        let candidates = tasks.flat_map(|t| t["evidence"]["candidates"].as_array().unwrap().iter());
        candidates.map(|c| c["test"].as_str().unwrap().to_string()).collect()
    };
    let all = run("next", &["--all", "--kind", "redundant-test"], 0);
    let before = proposed(&all);
    // One file holds them: one task, its candidates counted.
    assert_eq!((all["counts"]["redundant-test"].clone(), all["candidates"].clone()), (1.into(), 2.into()), "{all:#}");
    let twins = ["calc::tests::adds", "calc::tests::adds_again", "calc::tests::slow"];
    assert!(before.len() == 2 && before.iter().all(|t| twins.contains(&t.as_str())), "{before:?}");
    let twin = before[0].as_str();
    s.error(&["keep", "calc::tests::slow"], &["keep without --reason"]);
    s.error(
        &["keep", "calc::tests::gone", "--reason", "r"],
        &["no suite's test run recorded a test calc::tests::gone"],
    );
    // Every test of the task in one call, one reason each; a count that does not match is refused, writing nothing.
    let (a, b) = (before[0].as_str(), before[1].as_str());
    let fix = s.error(&["keep", a, b, "--reason", "r"], &["keep names 2 to keep and gives 1 `--reason`"]);
    assert!(fix.contains("one `--reason \"<why>\"` per test"), "{fix}");
    s.error(&["keep", a, b, "--reason", "r", "--reason", " "], &["keep without --reason"]);
    s.take();
    let both = run("keep", &[a, b, "--reason", "its own case", "--reason", "its other case"], 0);
    let verdicts: Vec<(&Value, &Value)> =
        both["kept"].as_array().unwrap().iter().map(|k| (&k["test"], &k["reason"])).collect();
    assert_eq!(verdicts, [(&a.into(), &"its own case".into()), (&b.into(), &"its other case".into())], "{both:#}");
    // The tree is the one `next` measured: keep reads the cache, and no runner stand-in is called.
    assert_eq!((&both["measurement"], s.steps()), (&"cached".into(), Vec::<String>::new()), "{both:#}");
    assert_eq!(proposed(&run("next", &["--all", "--kind", "redundant-test"], 0)), Vec::<String>::new());
    let kept = run("keep", &[twin, "--reason", "it checks its own case"], 0);
    assert_eq!(kept["kept"][1]["test"], twin, "{kept:#}");
    // A source file is kept as a deepen verdict, with its size and churn, measuring nothing.
    let file = run("keep", &["src/lib.rs", "--reason", "deep enough"], 0);
    assert_eq!(file["kept_files"][0]["file"], "src/lib.rs", "{file:#}");
    assert_eq!((&file["kept"][1]["test"], &file["measurement"]), (&twin.into(), &"none".into()), "{file:#}");
    // Kept as slow too, its own verdict beside the redundant one, with its and its suite's CPU seconds; a file is no slow test.
    let slow = run("keep", &[twin, "--kind", "slow-test", "--reason", "its time is a real process"], 0);
    let k = &slow["kept"][2];
    assert_eq!((&k["test"], &k["kind"], k["seconds"].is_f64()), (&twin.into(), &"slow-test".into(), true), "{slow:#}");
    assert!(k["suite_seconds"].as_f64().unwrap() >= k["seconds"].as_f64().unwrap(), "{slow:#}");
    assert_eq!(slow["kept"][1].get("kind"), None, "{slow:#}");
    s.error(&["keep", "src/lib.rs", "--kind", "slow-test", "--reason", "r"], &["--kind slow-test keeps a test"]);
    // A mutant kept as equivalent, named without its place, against its function's text, measuring nothing.
    let mutant = run("keep", &["--mutant", "src/lib.rs:12:9: replace >= with < in is_adult", "--reason", "r"], 0);
    let k = &mutant["kept_mutants"][0];
    assert_eq!((&k["mutant"], k["hash"].is_string()), (&"src/lib.rs: replace >= with < in is_adult".into(), true));
    // Others beside it, one of the same change elsewhere in its function; keeping the first again replaces its verdict alone.
    run("keep", &["--mutant", "src/lib.rs:16:5: replace negate -> i64 with 0", "--reason", "r"], 0);
    run("keep", &["--mutant", "src/lib.rs:12:19: replace >= with < in is_adult", "--reason", "twin"], 0);
    let again = run("keep", &["--mutant", "src/lib.rs:12:9: replace >= with < in is_adult", "--reason", "again"], 0);
    let reasons: Vec<&Value> = again["kept_mutants"].as_array().unwrap().iter().map(|k| &k["reason"]).collect();
    assert_eq!(reasons, ["r", "twin", "again"], "{again:#}");
    // One from before verdicts held a place is read, and replaced by the one on its mutant.
    let mut old: Value = serde_json::from_str(&s.read(".slimfit/baseline.json")).unwrap();
    let verdicts = old["kept_mutants"].as_array_mut().unwrap();
    verdicts.retain_mut(|k| k.as_object_mut().unwrap().remove("at") == Some("2:9".into()));
    std::fs::write(&baseline, old.to_string()).unwrap();
    let placed = run("keep", &["--mutant", "src/lib.rs:12:9: replace >= with < in is_adult", "--reason", "r"], 0);
    let ats: Vec<&Value> = placed["kept_mutants"].as_array().unwrap().iter().map(|k| &k["at"]).collect();
    assert_eq!(ats, ["2:9"], "{placed:#}");
    s.error(&["keep", "--mutant", "no place", "--reason", "r"], &["is not a mutant's name"]);
    s.error(&["keep", "--mutant", "src/lib.rs:1:1: x", "--kind", "slow-test", "--reason", "r"], &["--kind"]);
    s.error(&["keep", "--mutant", "nope.rs:1:1: x", "--reason", "r"], &["no suite counts nope.rs"]);
    assert_eq!(s.steps(), Vec::<String>::new(), "keep and next reuse the measurement");
    let gone = s.error(&["next", "--all-mutants"], &["`--all-mutants` is gone"]);
    assert!(gone.contains("fix: measure the change's mutants instead: `slimfit check --mutants`"), "{gone}");
    // One way to run mutants: `next` and `ratchet` reuse `check --mutants`.
    for cmd in ["next", "ratchet"] {
        s.error(&[cmd, "--mutants"], &["takes no `--mutants`", "fix: run `slimfit check --mutants`"]);
    }
    run("report", &["--points", "1"], 0);
    // Better than the baseline: improved.
    edit(&|b| b["uncovered_lines"] = (b["uncovered_lines"].as_u64().unwrap() + 100).into());
    run("check", &[], 0);
    // Worse: a trend, not a violation; the ratchet keeps the lower count.
    edit(&|b| b["uncovered_lines"] = 0.into());
    let worse = run("check", &[], 0);
    assert_eq!(worse["verdict"]["uncovered_lines"][0]["baseline"], 0.0, "{worse:#}");
    s.error(&["ratchet", "--loosen", "uncovered_lines", "--reason", "test"], &["never loosened"]);
    run("ratchet", &[], 0);
    assert_eq!(
        serde_json::from_str::<Value>(&s.read(".slimfit/baseline.json")).unwrap()["suites"]["rust"]["uncovered_lines"],
        0
    );
    // A changed line whose mutants survive: cargo-mutants is given the
    // change's diff; the survivors are accepted with a reason. Each mutant
    // runs the tests that ran its function: cargo-mutants lists the
    // mutants, and with a real nextest to hand on to (the stand-in, as
    // `cargo-nextest`), slimfit writes the plan and its shim.
    // Lines of `add`, `unused` and `is_adult` changed: cargo-mutants lists
    // only the mutants whose span touches one.
    // A nested crate's example grows: the preset counts it as a test, not
    // source, so the change adds no source line, no growth, no candidate.
    let nested = |path: &str| {
        let f = s.repo.join(path);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(&f, "fn main() {\n    if 1 == 1 {}\n}\n").unwrap();
    };
    nested("crates/e/examples/e.rs");
    let example = run("check", &[], 0);
    assert_eq!((&example["landing"]["lines"], &example["landing"]["growth"]), (&0.into(), &0.into()), "{example:#}");
    s.take();
    assert_eq!(run("check", &["--mutants"], 0)["candidates"], serde_json::json!({"rust": []}));
    assert!(!s.take().iter().any(|c| c.step == "cargo mutants"), "no source line: cargo-mutants not run");
    // A nested crate's source that cargo-mutants lists no mutant of ("No
    // mutants to filter", exit 0): nothing to pick, not a fault.
    std::fs::remove_dir_all(s.repo.join("crates")).unwrap();
    nested("crates/e/src/main.rs");
    let none = run("check", &["--mutants"], 0);
    assert_eq!(none["candidates"], serde_json::json!({"rust": []}), "{none:#}");
    assert!(none["landing"]["no_record_needed"].is_string(), "{none:#}");
    std::fs::remove_dir_all(s.repo.join("crates")).unwrap();
    let lib = s.repo.join("src/lib.rs");
    let text = std::fs::read_to_string(&lib).unwrap();
    let edit = |(i, l): (usize, &str)| {
        if [2, 6, 12].contains(&(i + 1)) { format!("{l} // changed\n") } else { format!("{l}\n") }
    };
    std::fs::write(&lib, text.lines().enumerate().map(edit).collect::<String>()).unwrap();
    // No record of its mutants: the plain check fails.
    let held = run("check", &[], 1);
    let v = &held["verdict"]["violations"][0];
    assert_eq!((&v["metric"], &held["landing"]["lines"]), (&"unrecorded_mutants".into(), &3.into()), "{held:#}");
    // The candidates: cargo-mutants lists the change's diff, and nothing builds.
    s.take();
    let listed = run("check", &["--mutants"], 0);
    assert_eq!(listed["candidates"]["rust"].as_array().unwrap().len(), 13, "{listed:#}");
    let calls = s.take();
    let built = |c: &&state::Call| c.step.contains("nextest") || c.step == "cargo llvm-cov" && c.args[1] != "show-env";
    assert!(!calls.iter().any(|c| built(&c)), "{calls:#?}");
    // The names it has for its files, then its mutants.
    let mutants: Vec<_> = calls.iter().filter(|c| c.step == "cargo mutants").collect();
    let asks = |i: usize, flag: &str| mutants[i].args.iter().any(|a| a == flag);
    assert!(mutants.len() == 2 && asks(0, "--list-files") && asks(1, "--list"), "{calls:#?}");
    let picked = ["--mutants", PICK_KILLED, PICK_MISSED, PICK_ADULT, "--why", "the sum", "the result", "the bound"];
    // No nextest to hand on to: every mutant runs every test, and stderr says why.
    let nextest = s.unlink("cargo-nextest");
    let (_, _, stderr) = s.slimfit(&[&["check"], &picked[..]].concat());
    assert!(
        stderr.contains("no cargo-nextest on PATH or in cargo's bin directory: every mutant runs every test"),
        "{stderr}"
    );
    let lists = |calls: &[state::Call]| calls.iter().filter(|c| c.args.contains(&"--list".to_string())).count();
    assert_eq!(lists(&s.take()), 1, "listed for a plan with no nextest");
    s.relink(&nextest);
    let check = run("check", &[&picked[..], &["--fresh"]].concat(), 1);
    let plan: Value = serde_json::from_str(&s.read(".slimfit/out/rust/shim/plan.json")).unwrap();
    let tests = |f: &Value| -> Vec<String> {
        let names =
            f["tests"].as_array().unwrap().iter().map(|i| plan["tests"][i.as_u64().unwrap() as usize]["name"].clone());
        names.map(|n| n.as_str().unwrap().to_string()).collect()
    };
    let functions = plan["functions"].as_array().unwrap();
    let mut add = tests(&functions[0]);
    add.sort();
    assert_eq!(
        (add, tests(&functions[1]), tests(&functions[2])),
        (
            vec!["tests::adds".to_string(), "tests::adds_again".into(), "tests::slow".into()],
            vec![],
            vec!["tests::adult".to_string()]
        ),
        "{plan:#}"
    );
    assert!(s.repo.join(".slimfit/out/rust/shim/cargo-nextest").exists());
    // `next` reads the survivors from that cached `check --mutants`: no mutant runs again.
    let next = run("next", &["--all"], 0);
    assert!(next["tasks"].as_array().unwrap().iter().any(|t| t["kind"] == "surviving-mutant"), "{next:#}");
    assert_eq!(check["verdict"]["violations"][0]["metric"], "survived_mutants", "{check:#}");
    let outcomes: Vec<&str> =
        check["mutated"]["rust"]["picks"].as_array().unwrap().iter().map(|p| p["outcome"].as_str().unwrap()).collect();
    assert_eq!(outcomes, ["killed", "survived", "killed"], "{check:#}");
    let calls = s.take();
    // The candidates, then the plan's listing of the picks alone.
    assert_eq!(lists(&calls), 2, "{calls:?}");
    // cargo-mutants' build of each of the 3 picks reaches the real nextest
    // through the shim as it came; its test run, narrowed: `add`'s with its
    // 3 tests, `is_adult`'s with its one, each under its timeout; `unused`'s
    // runs none.
    // The test run's own nextest runs from its archive.
    let calls: Vec<_> = calls.into_iter().filter(|c| !c.args.contains(&"--archive-file".into())).collect();
    let runs = calls.iter().filter(|c| c.step == "cargo nextest").count() / 2;
    let builds = calls.iter().filter(|c| c.step == "cargo-nextest nextest" && c.args.contains(&"--no-run".into()));
    assert!(builds.clone().count() == 3 && builds.clone().all(|c| c.args.len() == 5), "{calls:#?}");
    let filters: Vec<&str> = calls
        .iter()
        .filter(|c| c.step == "cargo-nextest nextest" && !c.args.contains(&"--no-run".into()))
        .map(|c| {
            assert!(c.args.iter().any(|a| a.starts_with("slimfit:") && a.ends_with(".toml")), "{c:?}");
            c.args.iter().skip_while(|a| *a != "-E").nth(1).map(String::as_str).unwrap_or("")
        })
        .collect();
    // Sorted by binary and name.
    let adds = "(binary_id(=calc) & test(=tests::adds)) | (binary_id(=calc) & test(=tests::adds_again)) | \
                (binary_id(=calc) & test(=tests::slow))";
    let adult = "(binary_id(=calc) & test(=tests::adult))";
    assert_eq!((runs, filters), (3, vec![adds, adult]), "{calls:#?}");
    let mutants = calls.iter().rfind(|c| c.step == "cargo mutants").unwrap();
    // Each mutant builds as the test run built, into its target directory:
    // no cold first build (ADR 0007).
    assert!(calls.iter().any(|c| c.step == "cargo llvm-cov" && c.args[1] == "show-env"), "{calls:#?}");
    assert_eq!(mutants.target_dir, Some(mutants.dir.join("target/llvm-cov-target")), "{mutants:?}");
    let diff = mutants.args.iter().position(|a| a == "--in-diff").map(|i| &mutants.args[i + 1]);
    assert!(diff.is_some_and(|d| d.ends_with("change.diff")), "{:?}", mutants.args);
    assert_eq!(mutants.args.iter().filter(|a| *a == "-F").count(), 3, "{:?}", mutants.args);
    // The run's diff holds one line of each pick, the line it changes.
    let diff = std::fs::read_to_string(s.repo.join(".slimfit/out/rust/change.diff")).unwrap();
    let added: Vec<&str> = diff.lines().filter(|l| l.starts_with("@@ ")).collect();
    assert_eq!(added, ["@@ -1,0 +2,1 @@", "@@ -4,0 +6,1 @@", "@@ -9,0 +12,1 @@"], "{diff}");
    run("ratchet", &["--loosen", "survived_mutants", "--reason", "test"], 0);
    let recorded = run("record-mutants", &["--picker", "p", "--author", "a"], 0);
    let record = recorded["record"].as_str().unwrap();
    assert!(record.starts_with(".slimfit/mutants/") && s.repo.join(record).exists(), "{recorded:#}");
    run("report", &["--points", "1"], 0);
    sampled(s);
    // A second `fn slow` its path cannot tell apart: no text to keep it by.
    std::fs::write(&lib, std::fs::read_to_string(&lib).unwrap() + "fn slow() {}\n").unwrap();
    s.error(&["keep", "calc::tests::slow", "--reason", "r"], &["calc::tests::slow's own function was not found"]);
}

/// A suite's `test_args` reach nextest in the test run and in each
/// mutant's, expanded as the commands run (a filterset from a file, which
/// a change to the file changes): only the tests it leaves run, under its
/// profile, whose JUnit report is read; and they run from copies of the
/// test binaries outside the build directory (which holds none). cargo's
/// build flags among them (`-F extra`) go instead to every build: the
/// archive's, and each mutant's build and test run (as cargo-mutants'
/// own `--features`, its `-F` being a name's regex), never to nextest's
/// run of the archive, which refuses them.
fn rust_test_args() {
    let s = Sample::new(&RUST);
    let toml = "[[suite]]\nname = \"rust\"\npreset = \"rust\"\n\
                test_args = '-F extra --profile fast -E \"not ($(cat .config/slow-tests))\"'\n";
    std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
    std::fs::create_dir_all(s.repo.join(".config")).unwrap();
    std::fs::write(s.repo.join(".config/nextest.toml"), "[profile.fast]\nslow-timeout = \"30s\"\n").unwrap();
    let slow = |filter: &str| std::fs::write(s.repo.join(".config/slow-tests"), filter).unwrap();
    slow("test(=tests::slow)");
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "fast tests"]);
    let ran = |s: &Sample| -> Vec<String> {
        let calls = s.take();
        let archive = calls.iter().find(|c| c.step == "cargo llvm-cov").unwrap();
        assert!(archive.args.windows(2).any(|w| w == ["--features", "extra"]), "{archive:?}");
        let run = calls.into_iter().find(|c| c.step == "cargo-nextest nextest").unwrap();
        let profile = run.args.iter().skip_while(|a| *a != "--profile").nth(1).cloned();
        assert_eq!(profile.as_deref(), Some("fast"), "{run:?}");
        let map = s.read(".slimfit/out/rust/tests.map");
        let copies = s.repo.join(".slimfit/out/rust/bin/target/debug/deps/calc-standin");
        assert!(map.lines().all(|l| l.ends_with(&*copies.to_string_lossy())), "{map}");
        map.lines().map(|l| l.split('\t').nth(2).unwrap().to_string()).collect()
    };
    let init = s.ok(&["init"]);
    assert_eq!(init["baseline"]["rust"]["tests"], 5, "{init:#}");
    assert_eq!(ran(&s), ["tests::negates", "tests::triples", "tests::adds_again", "tests::adult", "tests::adds"]);
    assert!(s.repo.join("target/nextest/fast/junit.xml").exists() && !s.repo.join("target/nextest/default").exists());
    assert!(!s.repo.join("target/debug").exists(), "the build directory holds a test binary");
    slow("test(=tests::adult)");
    let check = s.ok(&["check"]);
    assert_eq!(check["metrics"]["rust"]["tests"], 5, "{check:#}");
    assert_eq!(ran(&s), ["tests::negates", "tests::triples", "tests::adds_again", "tests::slow", "tests::adds"]);
    // A mutant of `add`, which `adds`, `adds_again` and `slow` run: only
    // those `test_args` leave run it, under its profile.
    slow("test(=tests::slow)");
    let lib = s.repo.join("src/lib.rs");
    std::fs::write(&lib, std::fs::read_to_string(&lib).unwrap().replacen("a + b", "a + b // changed", 1)).unwrap();
    s.ok(&["check", "--mutants", PICK_KILLED, "--why", "the sum"]);
    let calls = s.take();
    let mutants = calls.iter().rfind(|c| c.step == "cargo mutants").unwrap();
    let given: Vec<&str> = mutants.args.iter().filter_map(|a| a.strip_prefix("--cargo-test-arg=")).collect();
    assert_eq!(given, ["--profile", "fast", "-E", "not (test(=tests::slow))"], "{mutants:?}");
    assert!(mutants.args.windows(2).any(|w| w == ["--features", "extra"]), "{mutants:?}");
    let runs =
        calls.iter().filter(|c| c.step == "cargo-nextest nextest" && c.args.contains(&"--package=calc@0.1.0".into()));
    assert!(runs.clone().count() > 1 && runs.clone().all(|c| c.args.contains(&"--features=extra".into())), "{calls:?}");
    let run = calls.iter().rfind(|c| c.step == "cargo-nextest nextest" && !c.args.contains(&"--no-run".into()));
    let run = run.unwrap();
    assert_eq!(run.args.iter().filter(|a| *a == "-E").count(), 1, "{run:?}");
    let log = s.read(".slimfit/out/rust/mutants.log");
    let runs: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("standin nextest: runs calc ")).collect();
    assert_eq!(runs, ["tests::adds_again", "tests::adds"], "{log}");
}

/// `test_args` that read `$SLIMFIT_MUTANT` keep a test out of every mutant's
/// run and in the measured one. A mutant only such tests run runs none, and
/// nextest, which fails a run of no tests unless told, does not fail it:
/// cargo-mutants would count it caught.
fn rust_keeps_a_test_out_of_mutant_runs() {
    let s = Sample::new(&RUST);
    let keep_out = |filter: &str| {
        let args = format!("${{SLIMFIT_MUTANT:+-E \"not ({filter})\"}}");
        let toml = format!("[[suite]]\nname = \"rust\"\npreset = \"rust\"\ntest_args = '{args}'\n");
        std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
    };
    keep_out("test(=tests::adds_again)");
    let init = s.ok(&["init"]);
    assert_eq!(init["baseline"]["rust"]["tests"], 6, "{init:#}");
    let reach = s.read(".slimfit/out/rust/reach.txt");
    assert!(reach.contains("test calc\ttests::adds_again\n"), "{reach}");
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    // A mutant of `add`, which `adds_again`, `slow` and `adds` run.
    let lib = s.repo.join("src/lib.rs");
    std::fs::write(&lib, std::fs::read_to_string(&lib).unwrap().replacen("a + b", "a + b // changed", 1)).unwrap();
    let ran = || {
        let check = s.ok(&["check", "--mutants", PICK_KILLED, "--why", "the sum"]);
        assert_eq!(check["metrics"]["rust"]["tests"], 6, "{check:#}");
        let log = s.read(".slimfit/out/rust/mutants.log");
        assert!(!log.contains("no tests to run"), "{log}");
        log.lines().filter_map(|l| l.strip_prefix("standin nextest: runs calc ")).map(String::from).collect::<Vec<_>>()
    };
    assert_eq!(ran(), ["tests::slow", "tests::adds"]);
    keep_out("test(=tests::slow) | test(adds)");
    assert_eq!(ran(), [""; 0]);
}

/// A test that fails in cargo-mutants' copy whatever the code (`triples`)
/// kills no mutant that runs it, with every test on every mutant, and the
/// answer names it; one that passes there unmutated (`adds`) still does.
fn rust_kills_no_mutant_by_a_test_that_fails_unmutated() {
    let s = Sample::new(&RUST);
    let toml = "[[suite]]\nname = \"rust\"\npreset = \"rust\"\nmutants_tests = \"all\"\n\
                [check]\nmutants_target = \"origin/main\"\n";
    std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    let lib = s.repo.join("src/lib.rs");
    let text = std::fs::read_to_string(&lib).unwrap();
    std::fs::write(&lib, text.replacen("a + b", "a + b // c", 1).replacen("x * 2;", "x * 2; // c", 1)).unwrap();
    s.copy_fails(&[("tests::triples", ""), ("tests::adds", "a - ")]);
    let (code, check, stderr) =
        s.slimfit(&["check", "--mutants", PICK_KILLED, PICK_MISSED, "--why", "the sum", "the result"]);
    let mutated = &check["mutated"]["rust"];
    let outcomes: Vec<&Value> = mutated["picks"].as_array().unwrap().iter().map(|p| &p["outcome"]).collect();
    assert_eq!((code, outcomes), (1, vec![&"killed".into(), &"survived".into()]), "{check:#}\n{stderr}");
    assert_eq!(mutated["failing_unmutated"], serde_json::json!(["calc::tests::triples"]), "{check:#}");
    let mutants = s.take().into_iter().rfind(|c| c.step == "cargo mutants").unwrap();
    assert!(mutants.args.windows(2).any(|w| w == ["--timeout", "14400"]), "{mutants:?}");
    // A sample's record names it too. Every test on every mutant: its run
    // cannot stop early, so it holds no replacements.
    git(&s.repo, &["commit", "-qam", "a change"]);
    let (_, check, stderr) = s.slimfit(&["check", "--sample", "2", "--target", "origin/main"]);
    let failing = &check["sampled"]["record"]["failing_unmutated"];
    assert_eq!(*failing, serde_json::json!({"rust": ["calc::tests::triples"]}), "{check:#}\n{stderr}");
    let mutants = s.take().into_iter().rfind(|c| c.step == "cargo mutants").unwrap();
    assert_eq!(mutants.args.iter().filter(|a| *a == "-F").count(), 2, "{mutants:?}");
}

/// A test that fails once on a mutant and passes when run again on it kills
/// none: the mutant no other catches survives, and the one `adds` catches
/// each time, behind such a test, is killed by `adds` alone.
fn rust_runs_failed_tests_again_on_the_mutant() {
    let s = Sample::new(&RUST);
    let toml = "[[suite]]\nname = \"rust\"\npreset = \"rust\"\nmutants_tests = \"all\"\n";
    std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    let lib = s.repo.join("src/lib.rs");
    let text = std::fs::read_to_string(&lib).unwrap();
    std::fs::write(&lib, text.replacen("a + b", "a + b // c", 1).replacen("x * 2;", "x * 2; // c", 1)).unwrap();
    s.copy_fails(&[
        ("tests::adds", "a - "),
        ("tests::adds_again", "once:a - "),
        ("tests::triples", "once:    0 /* ~ changed"),
    ]);
    let (code, check, stderr) =
        s.slimfit(&["check", "--mutants", PICK_KILLED, PICK_MISSED, "--why", "the sum", "the result"]);
    let mutated = &check["mutated"]["rust"];
    let picks: Vec<(&Value, &Value)> =
        mutated["picks"].as_array().unwrap().iter().map(|p| (&p["outcome"], &p["killed_by"])).collect();
    let want = [(&json!("killed"), &json!(["calc::tests::adds"])), (&json!("survived"), &Value::Null)];
    assert_eq!((code, picks.as_slice()), (1, &want[..]), "{check:#}\n{stderr}");
    assert_eq!(mutated["failed_once"], json!(["calc::tests::adds_again", "calc::tests::triples"]), "{check:#}");
    assert_eq!(mutated["failing_unmutated"], Value::Null, "{check:#}");
}

/// A nextest setup script that fails where the mutants run whatever the
/// code lets no test run: after one run of the tests on the first mutant
/// and one without it, the check fails naming the script, and no mutant is
/// said to survive. One that fails on the mutant alone kills it.
fn rust_names_a_setup_script_that_fails_unmutated() {
    let s = Sample::new(&RUST);
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    let lib = s.repo.join("src/lib.rs");
    let text = std::fs::read_to_string(&lib).unwrap();
    std::fs::write(&lib, text.replacen("a + b", "a + b // c", 1)).unwrap();
    s.copy_fails(&[(state::SETUP_SCRIPT, "")]);
    let pick = ["check", "--mutants", PICK_KILLED, "--why", "the sum"];
    let e = s.error(&pick, &["setup script `workers` failed", "not the mutant", "mutants.out/log"]);
    assert!(!e.contains("survived"), "{e}");
    let in_copy = |c: &state::Call| {
        let tests = c.step == "cargo-nextest nextest" && !c.args.iter().any(|a| a == "--no-run");
        tests && c.dir.ends_with("standin-build")
    };
    let runs: Vec<_> = s.take().into_iter().filter(in_copy).collect();
    assert_eq!(runs.len(), 2, "{runs:#?}");
    // What the scripts and tests build there goes through no coverage wrapper.
    let config = runs[0].args.iter().position(|a| a == "--config").map(|i| &runs[0].args[i + 1]);
    let config = std::fs::read_to_string(config.unwrap()).unwrap();
    assert!(config.contains("RUSTC_WRAPPER") && config.contains("force = true"), "{config}");
    s.copy_fails(&[(state::SETUP_SCRIPT, "a - ")]);
    let (code, check, stderr) = s.slimfit(&pick);
    assert_eq!((code, &check["mutated"]["rust"]["picks"][0]["outcome"]), (0, &"killed".into()), "{check:#}\n{stderr}");
}

/// As Rust's: a test that fails in turtles' copy for mutants whatever the
/// code (`adult`), though it passed in the one turtles tests first, kills
/// no mutant and is named; one that passes there unmutated (`adds`) does.
fn moonbit_kills_no_mutant_by_a_test_that_fails_unmutated() {
    let s = Sample::new(&MOONBIT);
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    let calc = s.repo.join("calc/calc.mbt");
    let text = std::fs::read_to_string(&calc).unwrap();
    std::fs::write(&calc, text.replacen("a + b", "a + b // c", 1).replacen("x > 10 {", "x > 10 { // c", 1)).unwrap();
    s.copy_fails(&[("calc_test.mbt::adult", ""), ("calc_test.mbt::adds", "a - ")]);
    let (code, check, stderr) =
        s.slimfit(&["check", "--mutants", MOONBIT_SURVIVOR, MOONBIT_PICK, "--why", "the branch", "the sum"]);
    let mutated = &check["mutated"]["moonbit"];
    let outcomes: Vec<&Value> = mutated["picks"].as_array().unwrap().iter().map(|p| &p["outcome"]).collect();
    assert_eq!((code, outcomes), (1, vec![&"survived".into(), &"killed".into()]), "{check:#}\n{stderr}");
    let failing = serde_json::json!(["example/calc/calc::calc_test.mbt::adult"]);
    assert_eq!(mutated["failing_unmutated"], failing, "{check:#}");
}

/// The same of a Go mutant, whose tests run in the tree through an overlay.
fn go_kills_no_mutant_by_a_test_that_fails_unmutated() {
    let s = Sample::new(&GO);
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    let calc = s.repo.join("calc.go");
    let text = std::fs::read_to_string(&calc).unwrap();
    std::fs::write(&calc, text.replacen("a + b", "a + b // c", 1).replacen(">= 18", ">= 18 // c", 1)).unwrap();
    s.copy_fails(&[("TestAdult", ""), ("TestAdds", "a - ")]);
    let (code, check, stderr) =
        s.slimfit(&["check", "--mutants", GO_PICK, GO_SURVIVOR, "--why", "the sum", "the bound"]);
    let mutated = &check["mutated"]["go"];
    let outcomes: Vec<&Value> = mutated["picks"].as_array().unwrap().iter().map(|p| &p["outcome"]).collect();
    assert_eq!((code, outcomes), (1, vec![&"killed".into(), &"survived".into()]), "{check:#}\n{stderr}");
    assert_eq!(mutated["failing_unmutated"], serde_json::json!(["example.com/calc::TestAdult"]), "{check:#}");
}

/// A crate whose `[lib] path` is `../src/core.rs` (`testdata/rust-climbs`):
/// cargo-mutants and the coverage name its files `core/../src/*.rs`, and
/// another crate has a `src/work.rs` too. A changed line lists its mutants
/// at the file's own path; a pick, by the tool's name, runs the tests that
/// ran its function and gets its outcome; a sample draws from it.
fn rust_mutates_a_file_its_crate_climbs_to() {
    let s = Sample::new(&Lang { name: "rust-climbs", ..RUST });
    let init = s.ok(&["init"]);
    assert_eq!(init["baseline"]["cli"]["uncovered_lines"], 0, "{init:#}");
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    git(&s.repo, &["branch", "base"]);
    let file = "cli/crates/server/src/work.rs";
    let text = s.read(file).replace("x + y\n", "x + y // c\n").replace("age > 7\n", "age > 7 // c\n");
    std::fs::write(s.repo.join(file), text).unwrap();
    let listed = s.ok(&["check", "--mutants"]);
    let candidates = listed["candidates"]["cli"].as_array().unwrap();
    assert!(candidates.len() == 10 && candidates.iter().all(|c| c["file"] == file), "{listed:#}");
    let add = "crates/server/core/../src/work.rs:2:7: replace + with - in add";
    let late = "crates/server/core/../src/work.rs:6:9: replace > with >= in late";
    let (code, check, stderr) = s.slimfit(&["check", "--mutants", add, late, "--why", "the sum", "the bound"]);
    let picks = check["mutated"]["cli"]["picks"].as_array().unwrap_or_else(|| panic!("{check:#}\n{stderr}"));
    let outcomes: Vec<&Value> = picks.iter().map(|p| &p["outcome"]).collect();
    assert_eq!((code, outcomes), (1, vec![&"killed".into(), &"survived".into()]), "{check:#}\n{stderr}");
    let log = s.read(".slimfit/out/cli/mutants.log");
    let runs: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("standin nextest: runs server-core ")).collect();
    assert_eq!(runs, ["work::tests::adds", "work::tests::is_late"], "{log}");
    git(&s.repo, &["commit", "-qam", "a change"]);
    keeps_a_survivor_by_the_name_it_was_sampled_by(&s);
}

/// Every sampled mutant's `name` is the tool's, from its suite's root and
/// through a `..`: `keep --mutant` takes it, and the next sample and `report`
/// count the survivor `equivalent`. Where another suite has a file at the
/// same path from its own root, the suite is the one the sample drew it in;
/// a mutant it drew in neither is refused.
fn keeps_a_survivor_by_the_name_it_was_sampled_by(s: &Sample) {
    let sample = || s.slimfit(&["check", "--sample", "10", "--target", "base"]).1["sampled"].clone();
    let before = sample();
    let drawn = before["record"]["drawn"]["cli"].as_array().unwrap_or_else(|| panic!("{before:#}"));
    assert!(drawn.iter().all(|d| d["outcome"] == "killed" || d["outcome"] == "survived"), "{before:#}");
    let name = before["tasks"][0]["evidence"]["survivors"][0]["name"].as_str().unwrap_or_else(|| panic!("{before:#}"));
    assert!(name.starts_with("crates/server/core/../src/work.rs:"), "{name}");
    let keep = ["keep", "--mutant", name, "--reason", "no age is 7"];
    let kept = s.ok(&keep)["kept_mutants"].clone();
    assert_eq!((kept.as_array().unwrap().len(), &kept[0]["suite"]), (1, &"cli".into()), "{kept:#}");
    let after = sample();
    let count = |sampled: &Value, of: &str| sampled["counts"][of].as_u64().unwrap_or(0);
    assert_eq!((count(&before, "equivalent"), count(&after, "equivalent")), (0, 1), "{after:#}");
    assert_eq!(count(&after, "survived") + 1, count(&before, "survived"), "{after:#}");
    let path = s.repo.join(after["path"].as_str().unwrap());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, after["record"].to_string()).unwrap();
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "a sample"]);
    let report = s.ok(&["report", "--lines-only"]);
    let last = report["history"].as_array().unwrap().last().unwrap();
    assert_eq!(last["mutants_survival"]["sampled"]["equivalent"], 1, "{report:#}");

    let twin = s.repo.join("a/crates/server/src");
    std::fs::create_dir_all(&twin).unwrap();
    std::fs::write(twin.join("work.rs"), "pub fn late() {}\n").unwrap();
    let cfg = format!("[[suite]]\nname = \"a\"\npreset = \"rust\"\nroot = \"a\"\n\n{}", s.read("slimfit.toml"));
    std::fs::write(s.repo.join("slimfit.toml"), cfg).unwrap();
    assert_eq!(s.ok(&keep)["kept_mutants"], kept);
    let undrawn = "crates/server/core/../src/work.rs:6:9: a change not drawn";
    s.error(&["keep", "--mutant", undrawn, "--reason", "r"], &["suites a, cli each count"]);
}

/// A MoonBit suite's `test_args` reach every `moon test`: the build's, the
/// tests', and the dry run that names the traces the report reads.
fn moonbit_test_args() {
    let s = Sample::new(&MOONBIT);
    let toml = "[[suite]]\nname = \"moonbit\"\npreset = \"moonbit\"\ntest_args = \"--target native\"\n";
    std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
    let init = s.ok(&["init"]);
    assert_eq!(init["baseline"]["moonbit"]["tests"], 5, "{init:#}");
    let runs: Vec<_> = s.take().into_iter().filter(|c| c.step.starts_with("moon test")).collect();
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert!(runs.iter().all(|c| c.args.windows(2).any(|w| w == ["--target", "native"])), "{runs:?}");
    let list = ["next", "--all", "--kind", "rethink"];
    assert_eq!(s.ok(&list)["tasks"], serde_json::json!([]));
    assert!(s.take().is_empty());
    let cfg = format!("auto_rethink = true\n{toml}");
    std::fs::write(s.repo.join("slimfit.toml"), cfg.replace("native", "all")).unwrap();
    let unsupported = s.ok(&list);
    assert!(unsupported["notes"].to_string().contains("unsupported MoonBit"));
    assert_eq!(s.steps().iter().filter(|c| *c == "moon test").count(), 1);
    std::fs::write(s.repo.join("slimfit.toml"), cfg).unwrap();
    s.ok(&["next", "--kind", "uncovered"]);
    assert_eq!(s.steps().iter().filter(|c| *c == "moon test").count(), 1);
    let out = s.repo.join(".slimfit/out");
    let timed = std::fs::read(out.join("timed.json")).unwrap();

    // Start at the boundary between batches with the real pending test.
    let cache = out.join("measurement.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&cache).unwrap()).unwrap();
    m["suites"][0]["scenarios"]["started"] = Value::Bool(true);
    std::fs::write(cache, m.to_string()).unwrap();
    let waiting = s.ok(&list);
    assert!(waiting["notes"].to_string().contains("--more-scenarios"));
    assert!(s.take().is_empty());
    let tasks = s.ok(&["next", "--all", "--kind", "rethink", "--more-scenarios"]);
    assert!(!tasks["notes"].to_string().contains("--more-scenarios"));
    let evidence = &tasks["tasks"][0]["evidence"];
    assert_eq!(evidence["interface"], "calc/calc.mbt:16 is_adult", "{tasks:#}");
    assert_eq!(evidence["discovery"]["hits"], serde_json::json!({"calc/calc.mbt":[17]}));
    assert_eq!(evidence["discovery"]["line"], 15);
    let runs: Vec<_> = s.take().into_iter().filter(|c| c.step == "moon test").collect();
    assert_eq!(runs.len(), 1);
    assert!(runs[0].args.windows(2).any(|w| w == ["--target", "native"]));
    assert_eq!(s.ok(&list), tasks);
    assert!(s.take().is_empty());

    // A fresh clone given `timed.json` alone: only the scenario runs, and the tasks are the same.
    std::fs::remove_dir_all(&out).unwrap();
    std::fs::create_dir(&out).unwrap();
    std::fs::write(out.join("timed.json"), timed).unwrap();
    let copied = s.ok(&list);
    assert_eq!(copied["tasks"], tasks["tasks"], "{copied:#}");
    assert_eq!(s.steps().iter().filter(|c| *c == "moon test").count(), 1);
}

/// moon and turtles are found as PATH has them, else in `$MOON_HOME/bin`,
/// else in `~/.moon/bin`, by the suite's commands and by `doctor` alike; a
/// run that finds no moon names those places.
fn moonbit_toolchain_off_path() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sample::new(&MOONBIT);
    s.unlink("moon");
    s.error(&["init"], &["moon is not on PATH, in $MOON_HOME/bin or in ~/.moon/bin"]);
    let missing = || {
        let doctor = s.ok(&["doctor"]);
        let found = doctor["findings"].as_array().unwrap().iter().filter(|f| f["kind"] == "tool_missing");
        found.map(|f| f["what"].as_str().unwrap().split(' ').next().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(missing(), ["moon", "turtles"]);
    let beside = |p: &str| s.bin.with_file_name(p);
    let (real, ran) = (beside("real"), beside("ran"));
    std::fs::create_dir(&real).unwrap();
    s.relink(&real.join("moon"));
    let turtles = format!("echo '{}'", tools::TURTLES_BUILD);
    // The last place first: each place before it wins once it has them.
    for dir in [beside("home").join(".moon/bin"), beside("moon-home").join("bin"), s.bin.clone()] {
        std::fs::create_dir_all(&dir).unwrap();
        let moon =
            format!("echo '{}' > '{}'\nexec '{}' \"$@\"", dir.display(), ran.display(), real.join("moon").display());
        for (tool, script) in [("moon", moon.as_str()), ("turtles", turtles.as_str())] {
            std::fs::write(dir.join(tool), format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(dir.join(tool), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        s.ok(&["init"]);
        assert_eq!(std::fs::read_to_string(&ran).unwrap().trim(), dir.to_str().unwrap());
        assert_eq!(missing(), Vec::<String>::new(), "{}", dir.display());
    }
}

/// The preset's own driver, run by a real python, gives turtles a `--timeout`
/// for its unmutated run: turtles' default or more, and three times what the
/// suite took. Where that run passes the limit all the same, the fault names
/// the limit, and no failing test.
fn moonbit_unmutated_run_has_a_limit_of_its_own() {
    use std::os::unix::fs::PermissionsExt;
    let s = Sample::new(&MOONBIT);
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "slimfit"]);
    let calc = s.repo.join("calc/calc.mbt");
    let text = std::fs::read_to_string(&calc).unwrap();
    std::fs::write(&calc, text.replacen("a + b", "a + b // c", 1)).unwrap();
    // Measured, and red: the change has no record of its mutants.
    s.slimfit(&["check"]);

    let found = Command::new("uv").args(["python", "find", "--no-project"]).output().unwrap();
    let python = String::from_utf8(found.stdout).unwrap();
    let ran = s.bin.with_file_name("turtles-args");
    let script = |tool: &str, text: String| {
        let _ = std::fs::remove_file(s.bin.join(tool));
        std::fs::write(s.bin.join(tool), format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(s.bin.join(tool), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    // `uv run --no-project python <driver> ...`
    script("uv", format!("shift 3\nexec '{}' \"$@\"", python.trim()));
    // What turtles prints of the sample's mutant, and of an unmutated run past its limit.
    let turtles = |command: &str| {
        format!(
            "case \" $* \" in\n*' --help '*) echo '{}' ;;\n\
             *' --list '*) echo 'calc/calc.mbt:3:5: + -> - [public] [m-fba9a7c9dd585e88]' ;;\n\
             *) echo \"$*\" > '{}'\necho 'turtles: Failure: cmd/turtles/runner.mbt:583:7-583:74@f4ah6o/turtles FAILED: \
             temporary workspace validation timed out during `moon {command}`'\nexit 2 ;;\nesac",
            tools::TURTLES_BUILD,
            ran.display()
        )
    };
    let timeout = |command: &str| {
        script("turtles", turtles(command));
        let e = s.error(&["check", "--mutants", MOONBIT_PICK, "--why", "the sum"], &["passed its time limit"]);
        let args = std::fs::read_to_string(&ran).unwrap();
        let args: Vec<&str> = args.split_whitespace().collect();
        let given = |flag| args.windows(2).find(|w| w[0] == flag).unwrap_or_else(|| panic!("no {flag}: {args:?}"))[1];
        let timeout: u64 = given("--timeout").parse().unwrap();
        assert!(e.contains(&format!("{} s for `moon {command}`", timeout * 10)), "{e}");
        assert!(!e.contains("the tests fail"), "{e}");
        assert_eq!(given("--timeout-multiplier"), "1000", "a mutant's bound is as it was: {args:?}");
        timeout
    };
    // The sample's stand-ins take no time: turtles' default, or more on a busy host.
    assert!(timeout("check") >= 60);
    let cache = s.repo.join(".slimfit/out/measurement.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&cache).unwrap()).unwrap();
    m["suites"][0]["command_seconds"] = 20000.5.into();
    std::fs::write(cache, m.to_string()).unwrap();
    assert_eq!(timeout("test"), 60002);
}

/// A failing test stops none of the Rust test run (slimfit#79): every test
/// is measured, and what each ran, while a mutant's tests still stop at
/// its first failure. A suite's own `--no-fail-fast` is passed once; a
/// `--fail-fast` of its own leaves tests out, and that run is refused,
/// naming them.
fn rust_runs_every_test_whatever_fails() {
    let fails = Some(Fault { first_test_fails: true, ..Fault::default() });
    let measured = |test_args: &str| {
        let s = Sample::new(&RUST);
        let toml = format!("[[suite]]\nname = \"rust\"\npreset = \"rust\"\ntest_args = {test_args:?}\n");
        std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
        git(&s.repo, &["add", "-A"]);
        git(&s.repo, &["commit", "-qm", "test_args"]);
        s.fault("cargo-nextest nextest", fails);
        s
    };
    let every = |s: &Sample, init: &Value| {
        assert_eq!(init["baseline"]["rust"]["tests"], 6, "{init:#}");
        let reach = s.read(".slimfit/out/rust/reach.txt");
        assert_eq!(reach.lines().filter(|l| l.starts_with("test ")).count(), 6, "{reach}");
        let run = s.take().into_iter().find(|c| c.step == "cargo-nextest nextest").unwrap();
        assert_eq!(run.args.iter().filter(|a| *a == "--no-fail-fast").count(), 1, "{run:?}");
    };
    let s = measured("");
    every(&s, &s.ok(&["init"]));
    // A mutant of `add`, which `adds_again`, `adds` and `slow` run: the
    // first fails, and the rest are not run.
    let lib = s.repo.join("src/lib.rs");
    std::fs::write(&lib, std::fs::read_to_string(&lib).unwrap().replacen("a + b", "a + b // changed", 1)).unwrap();
    s.fault("cargo-nextest nextest", None);
    s.copy_fails(&[("tests::adds_again", "a - "), ("tests::adds", "a - ")]);
    s.ok(&["check", "--mutants", PICK_KILLED, "--why", "the sum"]);
    let calls = s.take();
    let mut runs = calls.iter().filter(|c| {
        c.step == "cargo-nextest nextest"
            && !["--no-run", "--archive-file"].iter().any(|f| c.args.contains(&f.to_string()))
    });
    let run = runs.next();
    assert!(!run.unwrap().args.iter().any(|a| a == "--no-fail-fast"), "{run:?}");
    let log = s.read(".slimfit/out/rust/mutants.log");
    let runs: Vec<&str> = log.lines().filter_map(|l| l.strip_prefix("standin nextest: runs calc ")).collect();
    // Then again, alone, on the mutant, where it fails again, and without it,
    // where it passes: it caught it.
    assert_eq!(runs, ["tests::adds_again"; 3], "{log}");
    assert!(log.contains("warning: 2/3 tests were not run due to test failure"), "{log}");

    let s = measured("--no-fail-fast");
    every(&s, &s.ok(&["init"]));
    let s = measured("--fail-fast");
    s.error(&["init"], &["not run: calc tests::triples, calc tests::adds_again, calc tests::slow, calc tests::adult, calc tests::adds", "--fail-fast"]);
}

/// A sample of 2, at a promotion (`mutants_target`), draws 4 and runs
/// them in one cargo-mutants run, which builds none once 2 drawn before it
/// have built; the sample is the first 2 of the draw that built.
fn sampled(s: &Sample) {
    let cfg = s.read("slimfit.toml");
    let at = "mutants_target = \"origin/main\"\n";
    let cfg = match cfg.contains("[check]\n") {
        true => cfg.replacen("[check]\n", &format!("[check]\n{at}"), 1),
        false => format!("{cfg}\n[check]\n{at}"),
    };
    std::fs::write(s.repo.join("slimfit.toml"), cfg).unwrap();
    s.take();
    // A verdict, not a refusal: the range here owes its record, which the sample does not change.
    let (code, check, stderr) = s.slimfit(&["check", "--sample", "2", "--target", "origin/main"]);
    assert!(code <= 1 && check["sampled"].is_object(), "{check:#}\n{stderr}");
    let calls = s.take();
    let runs: Vec<&state::Call> =
        calls.iter().filter(|c| c.step == "cargo mutants" && !c.args.iter().any(|a| a.starts_with("--list"))).collect();
    assert_eq!(runs.len(), 1, "{calls:#?}");
    let drawn: Vec<&str> =
        runs[0].args.iter().skip(1).zip(&runs[0].args).filter(|(_, f)| *f == "-F").map(|(n, _)| n.as_str()).collect();
    assert_eq!(drawn.len(), 4, "{:?}", runs[0].args);
    // The shim hands a build on to the real nextest, or says why not; its log is cargo-mutants'.
    let built = calls.iter().filter(|c| c.step == "cargo-nextest nextest" && c.args.contains(&"--no-run".into()));
    let log = s.read(".slimfit/out/sample/rust/mutants.log");
    let not_built = log.matches("not built, and not in the sample").count();
    assert_eq!(log.matches("slimfit: drawn mutant ").count(), 4, "each build is found by its mutant: {log}");
    assert!((2..=4).contains(&built.clone().count()) && built.count() + not_built == 4, "{log}");
    let sample = &check["sampled"]["record"];
    let kept: Vec<String> = sample["drawn"]["rust"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| format!("^{}$", d["name"].as_str().unwrap()))
        .collect();
    let escaped = |n: &&str| n.replace('\\', "");
    assert_eq!(kept, drawn[..2].iter().map(escaped).collect::<Vec<_>>(), "{sample:#}");
}

/// slimfit run as `cargo-nextest` outside a mutants run (no plan, no real
/// nextest named): it says so and fails, rather than pass a mutant untested.
#[test]
fn the_shim_without_its_plan_says_why() {
    let tmp = tempfile::tempdir().unwrap();
    let shim = tmp.path().join("cargo-nextest");
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_slimfit"), &shim).unwrap();
    let out = Command::new(&shim)
        .args(["nextest", "run"])
        .env_remove("SLIMFIT_SELECT")
        .env_remove("SLIMFIT_NEXTEST")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(101), "{stderr}");
    assert!(stderr.contains("SLIMFIT_SELECT is not set: every test runs"), "{stderr}");
    assert!(stderr.contains("SLIMFIT_NEXTEST is not set: the real cargo-nextest is unknown"), "{stderr}");
    // A plan, but no file differs (cargo-mutants' unmutated baseline): every
    // test runs, each under its timeout, and nextest's exit is the shim's.
    let plan = tmp.path().join("plan.json");
    let test = r#"{"binary": "calc", "name": "t", "timeout": 6}"#;
    std::fs::write(&plan, format!(r#"{{"root": "/", "tests": [{test}], "functions": []}}"#)).unwrap();
    let out = Command::new(&shim)
        .args(["nextest", "run"])
        .env("SLIMFIT_SELECT", &plan)
        .env("SLIMFIT_NEXTEST", on_path("false"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("no file differs from the suite's own: every test runs"), "{stderr}");
    let configs: Vec<String> = std::fs::read_dir(tmp.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("nextest-"))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    assert!(configs.len() == 1 && configs[0].contains("period = \"6s\""), "{configs:?}");
}

/// Every key a command prints is named on its own page (`slimfit <command>
/// --help`), as `` `key` ``: the agent reads the page, never the source.
/// Keys that are names (a suite's, a file's) are not keys to name.
fn every_printed_key_is_on_its_page(printed: &[(&'static str, Value)]) {
    fn keys(v: &Value, out: &mut std::collections::BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    if k != "rust" && !k.contains('/') && !k.contains('.') {
                        out.insert(k.clone());
                    }
                    keys(v, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|v| keys(v, out)),
            _ => {}
        }
    }
    let mut by_cmd: std::collections::BTreeMap<&str, std::collections::BTreeSet<String>> = Default::default();
    for (cmd, json) in printed {
        keys(json, by_cmd.entry(cmd).or_default());
    }
    let mut missing = Vec::new();
    for (cmd, ks) in &by_cmd {
        let page = Command::new(env!("CARGO_BIN_EXE_slimfit")).args([cmd, "--help"]).output().unwrap();
        let page = String::from_utf8(page.stdout).unwrap();
        let reached: &[&str] = match *cmd {
            "init" => &["mutants_diff_flag", "mutants_pick_flag"],
            "next" => &["survivors", "start", "counts", "remaining", "notes"],
            "check" => &[
                "fix",
                "improved",
                "mutated",
                "change",
                "unviable",
                "landing",
                "records",
                "candidates",
                "replacement",
                "picks",
                "why",
                "outcome",
            ],
            "ratchet" => &["from", "reason"],
            "record-mutants" => &["record", "changed", "left_out"],
            "doctor" => &["findings", "kind", "suite", "what", "fix", "host", "load", "cores", "next"],
            "keep" => &[
                "kept",
                "test",
                "hash",
                "reason",
                "measurement",
                "kept_files",
                "file",
                "prod_lines",
                "commits_90d",
                "commits_total",
            ],
            _ => &["history", "commit", "from", "mutants_records", "with_picks"],
        };
        for k in reached {
            assert!(ks.contains(*k), "{cmd} printed no {k:?}: the states above no longer reach it");
        }
        for k in ks.iter().filter(|k| !page.contains(&format!("`{k}`"))) {
            missing.push(format!("{cmd}: {k}"));
        }
    }
    assert_eq!(by_cmd.len(), 8, "{:?}", by_cmd.keys());
    assert!(missing.is_empty(), "printed but not named on the command's page:\n{}", missing.join("\n"));
}

/// Python's sample: each test's lines come from coverage.py's contexts,
/// so the copies of the add test are proposed, in the module their `def`s
/// are in, and one kept is not proposed again. A change's mutant, picked,
/// runs through the mutmut driver, and its outcome is read.
fn python() {
    let s = Sample::new(&PYTHON);
    measures_through_its_tools(&s, &PYTHON, false);
    let candidates = |next: &Value| -> Vec<String> {
        let tasks = next["tasks"].as_array().unwrap().iter();
        let c = tasks.flat_map(|t| t["evidence"]["candidates"].as_array().unwrap().iter());
        c.map(|c| c["test"].as_str().unwrap().to_string()).collect()
    };
    let next = s.ok(&["next", "--all", "--kind", "redundant-test"]);
    let before = candidates(&next);
    let twins = ["tests.test_calc::test_adds", "tests.test_calc::test_adds_again", "tests.test_calc::test_slow"];
    assert!(before.len() == 2 && before.iter().all(|t| twins.contains(&t.as_str())), "{next:#}");
    assert_eq!(next["tasks"][0]["files"], serde_json::json!(["tests/test_calc.py"]), "{next:#}");
    s.ok(&["keep", &before[0], "--reason", "it checks its own case"]);
    assert_eq!(candidates(&s.ok(&["next", "--all", "--kind", "redundant-test"])), before[1..]);
    git(&s.repo, &["commit", "-qam", "kept"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    s.take();
    faults_reach_the_agent(&s, &PYTHON);
    let check = s.ok(&["check", "--mutants", PYTHON_PICK, "--why", "the sum", "--fresh"]);
    assert_eq!(check["mutated"]["python"]["picks"][0]["outcome"], "killed", "{check:#}");
    // The pick alone, by its name: one `-F`.
    let run = s.take().into_iter().rfind(|c| c.step == PYTHON.mutants_step).unwrap();
    assert_eq!(run.args.iter().filter(|a| *a == "-F").count(), 1, "{:?}", run.args);
}

/// A redundant-test task walked as its steps say (slimfit#97):
/// change the tests, `slimfit ratchet`, commit, the gate. The full suite
/// runs at most twice, once in `ratchet` and once in the gate's
/// `slimfit check --fresh`, with no separate accept run before the gate;
/// and the gate's verdict answers what that accept did: no failing test,
/// `new_spans`, `test_seconds`.
fn redundant_test_walk() {
    let s = Sample::new(&PYTHON);
    s.ok(&["init"]);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "init"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let next = s.ok(&["next", "--all", "--kind", "redundant-test"]);
    let steps = next["tasks"][0]["steps"].as_str().unwrap().to_string();
    assert!(steps.contains("The gate's `slimfit check` verdict is the accept"), "{steps}");
    s.take();
    // Change the tests: delete a copy of the add test.
    let file = s.repo.join("tests/test_calc.py");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("def test_adds_again():\n    assert add(2, 3) == 5\n\n\n", "")).unwrap();
    let mut runs = vec![];
    let mut suite_runs = |cmd: &str| {
        let n = s.take().iter().filter(|c| c.step == PYTHON.runs_tests).count();
        runs.push(format!("{cmd}: {n}"));
    };
    s.ok(&["ratchet"]);
    s.ok(&["record-mutants", "--no-mutants", "a copy deleted", "--picker", "p:1:m", "--author", "a:2:m"]);
    suite_runs("slimfit ratchet, record-mutants");
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "delete a copy"]);
    suite_runs("git commit");
    let gate = s.ok(&["check", "--fresh"]);
    suite_runs("slimfit check --fresh (the gate)");
    assert_eq!(runs, ["slimfit ratchet, record-mutants: 1", "git commit: 0", "slimfit check --fresh (the gate): 1"]);
    // No failing test; `new_spans` on `uncovered_lines` when it rose; `test_seconds` against the baseline.
    let verdict = &gate["verdict"];
    assert_eq!((&verdict["ok"], &gate["metrics"]["python"]["failures"]), (&true.into(), &0.into()), "{gate:#}");
    for k in ["test_seconds", "uncovered_lines"] {
        assert_eq!(verdict[k][0]["suite"], "python", "the gate answers {k}: {gate:#}");
    }
}

/// A change's mutant of the Python sample's real list, which its tests catch.
const PYTHON_PICK: &str = "src/calc.py:2:14: replace + with - in add";

/// A change's mutant of the MoonBit sample's real list, which its tests catch.
const MOONBIT_PICK: &str = "calc/calc.mbt:3:5: replace + with - in add [m-fba9a7c9dd585e88]";
/// One no test runs.
const MOONBIT_SURVIVOR: &str = "calc/calc.mbt:8:6: replace x > 10 with true in unused [m-fec24222d0e94496]";

/// MoonBit's sample: a change's mutants are listed by the preset's turtles
/// driver, and a pick runs by its name, alone.
fn moonbit() {
    let s = Sample::new(&MOONBIT);
    measures_through_its_tools(&s, &MOONBIT, false);
    git(&s.repo, &["add", "-A"]);
    git(&s.repo, &["commit", "-qm", "init"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    s.take();
    faults_reach_the_agent(&s, &MOONBIT);
    let check = s.ok(&["check", "--mutants", MOONBIT_PICK, "--why", "the sum", "--fresh"]);
    assert_eq!(check["mutated"]["moonbit"]["picks"][0]["outcome"], "killed", "{check:#}");
    let run = s.take().into_iter().rfind(|c| c.step == MOONBIT.mutants_step).unwrap();
    assert_eq!(run.args.iter().filter(|a| *a == "-F").count(), 1, "{:?}", run.args);
}

/// A change's mutants of the Go sample's real list: its tests catch the
/// first, and miss the second (they test 30, not 18).
const GO_PICK: &str = "calc.go:4:11: replace + with - in Add";
const GO_SURVIVOR: &str = "calc.go:14:13: replace >= with > in IsAdult";

/// A change's mutants of the Swift sample's real list: its tests catch the
/// first, and miss the second (they test 18, where `<=` holds too).
const SWIFT_PICK: &str = "Sources/Calc/Calc.swift:2:14: replace + with - in add";
const SWIFT_SURVIVOR: &str = "Sources/Calc/Calc.swift:11:47: replace >= with <= in isAdult";

/// Swift's sample: a change's mutants are listed by the preset's mutator,
/// each pick runs by its name, and the one the sample's test of 18 misses
/// is reported as surviving; `ratchet` then writes the change's record.
fn swift() {
    let s = Sample::new(&SWIFT);
    measures_through_its_tools(&s, &SWIFT, false);
    git(&s.repo, &["commit", "-qam", "measured"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    s.take();
    faults_reach_the_agent(&s, &SWIFT);
    // Its run records no coverage per test: a slow-test verdict, held to the
    // test's time, is kept by the test's id alone; a redundant-test one,
    // held to a text the run does not record, is refused, saying so.
    let slow = "CalcTests.CalcTests::testSlow";
    let fix = s.error(&["keep", slow, "--reason", "r"], &["records no coverage per test"]);
    assert!(fix.contains("--kind slow-test"), "{fix}");
    let kept = s.ok(&["keep", slow, "--kind", "slow-test", "--reason", "its time is a real process"]);
    let k = &kept["kept"][0];
    assert!(k["test"] == slow && k["kind"] == "slow-test" && k.get("hash").is_none(), "{kept:#}");
    assert!(k["seconds"].is_f64() && k["suite_seconds"].is_f64(), "{kept:#}");
    let source = s.repo.join(SWIFT.source);
    let changed = std::fs::read_to_string(&source).unwrap().replace("age >= 18 }", "age >= 18 } // a change");
    std::fs::write(&source, changed).unwrap();
    let listed = s.ok(&["check", "--mutants"]);
    let names: Vec<&str> =
        listed["candidates"]["swift"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, [SWIFT_PICK, SWIFT_SURVIVOR], "{listed:#}");
    let (code, check, _) =
        s.slimfit(&["check", "--mutants", SWIFT_PICK, SWIFT_SURVIVOR, "--why", "the sum", "the bound"]);
    let picks = check["mutated"]["swift"]["picks"].as_array().unwrap();
    let outcomes: Vec<&str> = picks.iter().map(|p| p["outcome"].as_str().unwrap()).collect();
    assert_eq!((code, outcomes), (1, vec!["killed", "survived"]), "{check:#}");
    assert_eq!(
        picks[0]["killed_by"],
        serde_json::json!([
            "CalcTests.CalcTests::testAdds",
            "CalcTests.CalcTests::testAddsAgain",
            "CalcTests.CalcTests::testSlow"
        ]),
        "{check:#}"
    );
    assert_eq!(picks[1].get("killed_by"), None, "{check:#}");
    // Each pick by its name, one `-F` each.
    let run = s.take().into_iter().rfind(|c| c.step == SWIFT.mutants_step).unwrap();
    assert_eq!(run.args.iter().filter(|a| *a == "-F").count(), 2, "{:?}", run.args);
    s.ok(&["ratchet", "--loosen", "survived_mutants", "--reason", "a stand-in's survivor"]);
    let recorded = s.ok(&["record-mutants", "--picker", "p:1:m", "--author", "a:2:m"]);
    let records = std::fs::read_dir(s.repo.join(".slimfit/mutants")).unwrap().count();
    assert_eq!(records, 1, "{recorded:#}");
}

/// Swift Testing's tests run at once, so in the sample's real report
/// `waitsLong()`, which only waits, takes near `burns()`'s time: each test's
/// CPU seconds are of a run of its own, less a process's start-up. The one
/// that works is the one slow-test task, and once kept stays away.
fn swift_testing() {
    let s = Sample::new(&Lang { name: "swift-waits", ..SWIFT });
    s.ok(&["init"]);
    let suite: Value = serde_json::from_str(&s.read(".slimfit/out/measurement.json")).unwrap();
    let tests = suite["suites"][0]["tests"].as_array().unwrap();
    let burns = "WaitsTests.WaitsTests::burns()";
    let cpu = |t: &Value| t["cpu"].as_f64().unwrap();
    assert_eq!(tests.len(), 6, "{tests:#?}");
    for t in tests {
        assert!(if t["id"] == burns { cpu(t) > 0.5 } else { cpu(t) < 0.1 }, "{tests:#?}");
    }
    let records = s.repo.join(".slimfit/out").join(suite["suites"][0]["suite"].as_str().unwrap()).join("test-cpu");
    let recorded: std::collections::BTreeSet<String> = std::fs::read_dir(records)
        .unwrap()
        .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap().lines().next().unwrap().to_string())
        .collect();
    assert_eq!(recorded, tests.iter().map(|t| t["id"].as_str().unwrap().to_string()).collect(), "each by its id");
    let slow = |next: Value| -> Vec<Value> {
        let tasks = next["tasks"].as_array().unwrap().iter();
        tasks.filter(|t| t["kind"] == "slow-test").map(|t| t["evidence"]["test"].clone()).collect()
    };
    assert_eq!(slow(s.ok(&["next", "--all"])), [burns]);
    s.ok(&["keep", burns, "--kind", "slow-test", "--reason", "its time is what it checks"]);
    assert_eq!(slow(s.ok(&["next", "--all", "--fresh"])), [Value::Null; 0]);
}

/// A package of two libraries with a test target each: SwiftPM builds a
/// bundle a test target, and the coverage is of every bundle's binary, but
/// for one a target since removed left in the build.
fn swift_modules() {
    let s = Sample::new(&Lang { name: "swift-modules", ..SWIFT });
    std::fs::create_dir_all(s.repo.join(".build/arm64-apple-macosx/debug/AOldTests.xctest")).unwrap();
    s.ok(&["init"]);
    let export = s.take().into_iter().find(|c| c.step == "xcrun llvm-cov").unwrap();
    let binary = |t: &str| format!(".build/debug/{t}.xctest/Contents/MacOS/{t}");
    assert_eq!(export.args[4..], [binary("ATests"), "-object".into(), binary("BTests")], "{:?}", export.args);
}

/// A change's mutants of the Xcode sample's real list (the Swift sample's
/// code, at XcodeGen's layout): its tests catch the first, and miss the second.
const XCODE_PICK: &str = "Calc/Calc.swift:2:14: replace + with - in add";
const XCODE_SURVIVOR: &str = "Calc/Calc.swift:11:47: replace >= with <= in isAdult";

/// The Xcode sample: XcodeGen's `project.yml`, no `Package.swift`. `init`
/// finds it and measures it through xcodebuild; a change's mutants are the
/// Swift mutator's, run by name with xcodebuild building and testing.
fn xcode() {
    let s = Sample::new(&XCODE);
    measures_through_its_tools(&s, &XCODE, false);
    assert!(s.read("slimfit.toml").contains("preset = \"xcode\""), "{}", s.read("slimfit.toml"));
    git(&s.repo, &["commit", "-qam", "measured"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    s.take();
    faults_reach_the_agent(&s, &XCODE);
    let source = s.repo.join(XCODE.source);
    let changed = std::fs::read_to_string(&source).unwrap().replace("age >= 18 }", "age >= 18 } // a change");
    std::fs::write(&source, changed).unwrap();
    let listed = s.ok(&["check", "--mutants"]);
    let names: Vec<&str> =
        listed["candidates"]["xcode"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, [XCODE_PICK, XCODE_SURVIVOR], "{listed:#}");
    let (code, check, _) =
        s.slimfit(&["check", "--mutants", XCODE_PICK, XCODE_SURVIVOR, "--why", "the sum", "the bound"]);
    let picks = check["mutated"]["xcode"]["picks"].as_array().unwrap();
    let outcomes: Vec<&str> = picks.iter().map(|p| p["outcome"].as_str().unwrap()).collect();
    assert_eq!((code, outcomes), (1, vec!["killed", "survived"]), "{check:#}");
    assert_eq!(
        picks[0]["killed_by"],
        serde_json::json!([
            "CalcTests/CalcTests/testAdds()",
            "CalcTests/CalcTests/testAddsAgain()",
            "CalcTests/CalcTests/testSlow()"
        ]),
        "{check:#}"
    );
    assert_eq!(picks[1].get("killed_by"), None, "{check:#}");
    // The mutator builds and tests each mutant with the preset's xcodebuild.
    let run = s.take().into_iter().rfind(|c| c.step == XCODE.mutants_step).unwrap();
    let at = |flag: &str| run.args.iter().position(|a| a == flag).map(|i| run.args[i + 1].clone());
    assert!(run.args.iter().any(|a| a == "--xcode"), "{:?}", run.args);
    assert!(at("--build").unwrap().ends_with("xcodebuild.sh' build-for-testing"), "{:?}", run.args);
    assert!(at("--test").unwrap().ends_with("xcodebuild.sh' test-without-building"), "{:?}", run.args);
}

/// The real Swift mutator (`swift-mutants.swift`) and `xcodebuild.sh` on both
/// SwiftPM and Xcode samples: a test that fails once on a mutant's run and
/// passes when run again does not kill the mutant (`survived`, named in
/// `failed_once`), while a test that fails again on rerun kills it (`killed`,
/// named in `killed_by`). For Xcode, `test_args` with
/// `-parallel-testing-enabled YES` and `-only-testing:CalcTests` are stripped
/// on the targeted rerun so `xcodebuild` neither rejects duplicate flags nor
/// widens the rerun back to the whole target.
fn swift_and_xcode_rerun_failed_tests_on_mutant() {
    use std::os::unix::fs::PermissionsExt;
    let driver_tmp = tempfile::tempdir().unwrap();
    let driver = driver_tmp.path().join("swift-mutants");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/slimfit-service/src/presets/swift-mutants.swift");
    let built = Command::new(on_path("swiftc"))
        .args(["-swift-version", tools::SWIFT_MUTANTS_SWIFT, "-o"])
        .arg(&driver)
        .arg(&src)
        .output()
        .unwrap();
    assert!(built.status.success(), "swiftc: {}", String::from_utf8_lossy(&built.stderr));

    let install_script = |dir: &Path, name: &str, body: &str| {
        let p = dir.join(name);
        let _ = std::fs::remove_file(&p);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let link_driver = format!("/bin/ln -sf '{}' swift-mutants", driver.display());

    // 1. SwiftPM: `testFlaky` fails once on every mutant's first run and passes
    // on rerun; `testAdds` fails whenever `add` is mutated (`a - b`).
    {
        let s = Sample::new(&SWIFT);
        s.ok(&["init"]);
        let cfg = s.read("slimfit.toml").replace("[check]\n", "[check]\nmutants_target = \"origin/main\"\n");
        std::fs::write(s.repo.join("slimfit.toml"), cfg).unwrap();
        git(&s.repo, &["add", "-A"]);
        git(&s.repo, &["commit", "-qm", "init"]);
        git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let source = s.repo.join(SWIFT.source);
        let changed = std::fs::read_to_string(&source)
            .unwrap()
            .replace("return a + b", "return a + b // c")
            .replace("age >= 18 }", "age >= 18 } // c");
        std::fs::write(&source, changed).unwrap();
        // Pre-populate measurement cache before swapping swift with the mutant-run script.
        s.slimfit(&["check"]);
        let _ = std::os::unix::fs::symlink(on_path("rsync"), s.bin.join("rsync"));
        install_script(&s.bin, "swiftc", &link_driver);
        install_script(
            &s.bin,
            "swift",
            r#"
if [ "$1" = "build" ]; then exit 0; fi
xunit=""
filters=""
while [ $# -gt 0 ]; do
  case "$1" in
    --xunit-output) xunit="$2"; shift 2 ;;
    --filter) filters="$filters $2"; shift 2 ;;
    *) shift ;;
  esac
done
mut_add=0; grep -q 'a - b' Sources/Calc/Calc.swift && mut_add=1
mut_adult=0; grep -q 'age <= 18' Sources/Calc/Calc.swift && mut_adult=1
xml_header='<?xml version="1.0" encoding="UTF-8"?><testsuites><testsuite name="TestResults">'
xml_footer='</testsuite></testsuites>'
cases=""
rc=0
add_case() {
  if [ "$2" = "fail" ]; then
    cases="$cases<testcase classname=\"CalcTests.CalcTests\" name=\"$1\"><failure message=\"boom\"/></testcase>"
    rc=1
  else
    cases="$cases<testcase classname=\"CalcTests.CalcTests\" name=\"$1\"/>"
  fi
}
if [ -z "$filters" ]; then
  # Full run: baseline passes; on any mutant, testFlaky fails on its first run; testAdds fails on add mutant.
  if [ "$mut_add" = 1 ]; then
    add_case testAdds fail
    add_case testFlaky fail
  elif [ "$mut_adult" = 1 ]; then
    add_case testAdds pass
    add_case testFlaky fail
  else
    add_case testAdds pass
    add_case testFlaky pass
  fi
else
  # Targeted rerun: testFlaky passes; testAdds still fails on add mutant.
  case "$filters" in
    *testAdds*) if [ "$mut_add" = 1 ]; then add_case testAdds fail; else add_case testAdds pass; fi ;;
  esac
  case "$filters" in
    *testFlaky*) add_case testFlaky pass ;;
  esac
fi
printf '%s%s%s\n' "$xml_header" "$cases" "$xml_footer" > "$xunit"
exit $rc
"#,
        );
        let (code, check, stderr) =
            s.slimfit(&["check", "--mutants", SWIFT_PICK, SWIFT_SURVIVOR, "--why", "the sum", "the bound"]);
        let mutated = &check["mutated"]["swift"];
        let picks = mutated["picks"].as_array().unwrap_or_else(|| panic!("{check:#}\n{stderr}"));
        assert_eq!(code, 1, "{check:#}\n{stderr}");
        assert_eq!(picks[0]["outcome"], "killed", "{check:#}");
        assert_eq!(picks[0]["killed_by"], serde_json::json!(["CalcTests.CalcTests::testAdds"]), "{check:#}");
        assert_eq!(picks[1]["outcome"], "survived", "{check:#}");
        assert_eq!(picks[1].get("killed_by"), None, "{check:#}");
        assert_eq!(mutated["failed_once"], serde_json::json!(["CalcTests.CalcTests::testFlaky"]), "{check:#}");
        assert!(stderr.contains("failed once on a mutant and passed when run again"), "{stderr}");

        // Sample also carries `killed_by` and `failed_once`.
        git(&s.repo, &["commit", "-qam", "a change"]);
        let (_, sampled_check, stderr) = s.slimfit(&["check", "--sample", "2", "--target", "origin/main"]);
        let record = &sampled_check["sampled"]["record"];
        assert_eq!(
            record["failed_once"],
            serde_json::json!({"swift": ["CalcTests.CalcTests::testFlaky"]}),
            "{sampled_check:#}\n{stderr}"
        );
        let drawn = record["drawn"]["swift"].as_array().unwrap();
        let killed = drawn.iter().find(|d| d["outcome"] == "killed").unwrap();
        assert_eq!(killed["killed_by"], serde_json::json!(["CalcTests.CalcTests::testAdds"]), "{sampled_check:#}");
    }

    // 2. Xcode: `test_args` sets `-parallel-testing-enabled YES -only-testing:CalcTests`.
    // The fake `xcodebuild` refuses duplicate `-parallel-testing-enabled` (exit 64) and
    // refuses `-only-testing:CalcTests` beside a narrower `-only-testing:CalcTests/...`.
    {
        let s = Sample::new(&XCODE);
        s.ok(&["init"]);
        let toml = s.read("slimfit.toml").replace(
            "preset = \"xcode\"\n",
            "preset = \"xcode\"\ntest_args = \"-parallel-testing-enabled YES -only-testing:CalcTests\"\n",
        );
        std::fs::write(s.repo.join("slimfit.toml"), toml).unwrap();
        git(&s.repo, &["add", "-A"]);
        git(&s.repo, &["commit", "-qm", "init"]);
        git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let source = s.repo.join(XCODE.source);
        let changed = std::fs::read_to_string(&source)
            .unwrap()
            .replace("return a + b", "return a + b // c")
            .replace("age >= 18 }", "age >= 18 } // c");
        std::fs::write(&source, changed).unwrap();
        s.slimfit(&["check"]);
        let _ = std::os::unix::fs::symlink(on_path("rsync"), s.bin.join("rsync"));
        install_script(&s.bin, "swiftc", &link_driver);
        install_script(
            &s.bin,
            "xcodebuild",
            r#"
par=0
only_wide=0
only_narrow=""
bundle=""
action=""
while [ $# -gt 0 ]; do
  case "$1" in
    -parallel-testing-enabled) par=$((par + 1)); shift 2 ;;
    -resultBundlePath) bundle="$2"; shift 2 ;;
    -only-testing:CalcTests) only_wide=1; shift ;;
    -only-testing:*) only_narrow="$only_narrow ${1#-only-testing:}"; shift ;;
    build-for-testing|test-without-building) action="$1"; shift ;;
    *) shift ;;
  esac
done
if [ "$par" -gt 1 ]; then echo "duplicate -parallel-testing-enabled" >&2; exit 64; fi
if [ -n "$only_narrow" ] && [ "$only_wide" = 1 ]; then echo "wide -only-testing kept on rerun" >&2; exit 64; fi
if [ "$action" = "build-for-testing" ]; then exit 0; fi
mut_add=0; grep -q 'a - b' Calc/Calc.swift && mut_add=1
mut_adult=0; grep -q 'age <= 18' Calc/Calc.swift && mut_adult=1
rc=0
cases=""
add_node() {
  [ -z "$cases" ] || cases="$cases,"
  if [ "$2" = "Failed" ]; then rc=65; fi
  cases="$cases{\"name\":\"$1\",\"nodeIdentifier\":\"CalcTests/$1\",\"nodeType\":\"Test Case\",\"result\":\"$2\"}"
}
if [ -z "$only_narrow" ]; then
  if [ "$mut_add" = 1 ]; then
    add_node "testAdds()" Failed
    add_node "testFlaky()" Failed
  elif [ "$mut_adult" = 1 ]; then
    add_node "testAdds()" Passed
    add_node "testFlaky()" Failed
  else
    add_node "testAdds()" Passed
    add_node "testFlaky()" Passed
  fi
else
  case "$only_narrow" in
    *"CalcTests/CalcTests/testAdds()"*)
      if [ "$mut_add" = 1 ]; then add_node "testAdds()" Failed; else add_node "testAdds()" Passed; fi ;;
  esac
  case "$only_narrow" in
    *"CalcTests/CalcTests/testFlaky()"*) add_node "testFlaky()" Passed ;;
  esac
fi
printf '{"testNodes":[{"name":"Calc","nodeType":"Test Plan","children":[{"name":"CalcTests","nodeType":"Unit test bundle","children":[{"name":"CalcTests","nodeType":"Test Suite","children":[%s]}]}]}]}\n' "$cases" > "$bundle"
exit $rc
"#,
        );
        install_script(
            &s.bin,
            "xcrun",
            r#"
bundle=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--path" ]; then bundle="$2"; shift 2; else shift; fi
done
cat "$bundle"
"#,
        );
        let (code, check, stderr) =
            s.slimfit(&["check", "--mutants", XCODE_PICK, XCODE_SURVIVOR, "--why", "the sum", "the bound"]);
        let mutated = &check["mutated"]["xcode"];
        let picks = mutated["picks"].as_array().unwrap_or_else(|| panic!("{check:#}\n{stderr}"));
        assert_eq!(code, 1, "{check:#}\n{stderr}");
        assert_eq!(picks[0]["outcome"], "killed", "{check:#}");
        assert_eq!(picks[0]["killed_by"], serde_json::json!(["CalcTests/CalcTests/testAdds()"]), "{check:#}");
        assert_eq!(picks[1]["outcome"], "survived", "{check:#}");
        assert_eq!(picks[1].get("killed_by"), None, "{check:#}");
        assert_eq!(mutated["failed_once"], serde_json::json!(["CalcTests/CalcTests/testFlaky()"]), "{check:#}");
    }
}

/// An Xcode project whose app, framework and test bundle each name another
/// executable in `Info.plist` (`CFBundleExecutable`) than their bundle name:
/// coverage reads every binary (with any `.debug.dylib`), shallow bundles and
/// a bundle without `Info.plist` too. When no binary is found, `check` fails
/// without calling `llvm-cov` and names the bundles looked at.
fn xcode_bundles() {
    let s = Sample::new(&Lang { name: "xcode-app", source: "App/App.swift", ..XCODE });
    let init = s.ok(&["init"]);
    assert_eq!(init["baseline"]["xcode"]["tests"], 2, "{init:#}");
    assert_eq!(init["baseline"]["xcode"]["uncovered_lines"], 6, "{init:#}");
    let export = s.take().into_iter().find(|c| c.step == "xcrun llvm-cov").unwrap();
    let d = ".build/DerivedData/Build/Products/Debug";
    assert_eq!(
        export.args[4..],
        [
            format!("{d}/Core Tests.xctest/Contents/MacOS/CoreTestsExe"),
            "-object".into(),
            format!("{d}/Core.framework/CoreExe"),
            "-object".into(),
            format!("{d}/My App.app/Contents/MacOS/MyAppExe"),
            "-object".into(),
            format!("{d}/My App.app/Contents/MacOS/MyAppExe.debug.dylib"),
        ],
        "{:?}",
        export.args
    );
    // Shallow bundle (`Info.plist` at the bundle root) and fallback without `Info.plist`.
    let products = s.repo.join(d);
    std::fs::remove_dir_all(&products).unwrap();
    let write = |rel: &str, text: &str| {
        let p = products.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    };
    let plist = |exe: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>{exe}</string></dict></plist>\n"
        )
    };
    write("Mobile.app/Info.plist", &plist("MobileExe"));
    write("Mobile.app/MobileExe", "");
    write("Plain.framework/Plain", "");
    s.ok(&["check", "--fresh"]);
    let export = s.take().into_iter().find(|c| c.step == "xcrun llvm-cov").unwrap();
    assert_eq!(
        export.args[4..],
        [format!("{d}/Mobile.app/MobileExe"), "-object".into(), format!("{d}/Plain.framework/Plain")],
        "{:?}",
        export.args
    );
    // Bundles with no binary at all: fails before `llvm-cov`, naming every bundle looked at.
    std::fs::remove_dir_all(&products).unwrap();
    write("BoltDisplay Sender.app/Contents/Info.plist", &plist("BoltDisplaySender"));
    std::fs::create_dir_all(products.join("Empty.xctest")).unwrap();
    s.error(
        &["check", "--fresh"],
        &["no coverage_report", "no binary found", "BoltDisplay Sender.app", "Empty.xctest"],
    );
    assert!(!s.steps().iter().any(|st| st == "xcrun llvm-cov"));
    // No bundles under Build/Products at all: fails before `llvm-cov`, saying so.
    std::fs::remove_dir_all(&products).unwrap();
    std::fs::create_dir_all(&products).unwrap();
    s.error(&["check", "--fresh"], &["no coverage_report", "no binary found", ".build/DerivedData/Build/Products"]);
    assert!(!s.steps().iter().any(|st| st == "xcrun llvm-cov"));
}

/// Go's sample also: a command line the tool would not take is refused by
/// its stand-in, so a preset that drifts from its tool fails here, not on
/// a user's host.
fn go() {
    let s = Sample::new(&GO);
    measures_through_its_tools(&s, &GO, false);
    // Each test's own run gives its lines: `TestAdds`, `TestAddsAgain` and
    // `TestSlow` run the same ones, so two of them are proposed, in one task
    // of the test file their funcs are in; one kept is not proposed again.
    let candidates = |next: &Value| -> Vec<String> {
        let tasks = next["tasks"].as_array().unwrap().iter();
        let c = tasks.flat_map(|t| t["evidence"]["candidates"].as_array().unwrap().iter());
        c.map(|c| c["test"].as_str().unwrap().to_string()).collect()
    };
    let next = s.ok(&["next", "--all", "--kind", "redundant-test"]);
    let before = candidates(&next);
    let twins = ["example.com/calc::TestAdds", "example.com/calc::TestAddsAgain", "example.com/calc::TestSlow"];
    assert!(before.len() == 2 && before.iter().all(|t| twins.contains(&t.as_str())), "{next:#}");
    assert_eq!(next["tasks"][0]["files"], serde_json::json!(["calc_test.go"]), "{next:#}");
    s.ok(&["keep", &before[0], "--reason", "it checks its own case"]);
    assert_eq!(candidates(&s.ok(&["next", "--all", "--kind", "redundant-test"])), before[1..]);
    s.take();
    git(&s.repo, &["commit", "-qam", "kept"]);
    git(&s.repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    s.take();
    faults_reach_the_agent(&s, &GO);
    // A change to `Add` and to `IsAdult`: the mutator lists the mutants of
    // those lines, runs each pick by its name, and reports the one the
    // sample's test of 30 misses as surviving.
    let source = s.repo.join("calc.go");
    let changed = std::fs::read_to_string(&source).unwrap().replace("return age >= 18", "return age >= 18 // a change");
    std::fs::write(&source, changed).unwrap();
    let listed = s.ok(&["check", "--mutants"]);
    let names: Vec<&str> =
        listed["candidates"]["go"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, [GO_PICK, GO_SURVIVOR, "calc.go:14:13: replace >= with < in IsAdult"], "{listed:#}");
    let (code, check, _) = s.slimfit(&["check", "--mutants", GO_PICK, GO_SURVIVOR, "--why", "the sum", "the bound"]);
    let outcomes: Vec<&str> =
        check["mutated"]["go"]["picks"].as_array().unwrap().iter().map(|p| p["outcome"].as_str().unwrap()).collect();
    assert_eq!((code, outcomes), (1, vec!["killed", "survived"]), "{check:#}");
    // Each pick by its name, one `-F` each, with the plan of the tests that
    // ran each function, from the lines each test ran: `Add` the three
    // tests that call it, `IsAdult` its one.
    let run = s.take().into_iter().rfind(|c| c.step == GO.mutants_step).unwrap();
    assert_eq!(run.args.iter().filter(|a| *a == "-F").count(), 2, "{:?}", run.args);
    let plan: Value = serde_json::from_str(&s.read(".slimfit/out/go/standin-plan.json")).unwrap();
    let tests = |start: u64| -> Vec<String> {
        let f = plan["functions"].as_array().unwrap().iter().find(|f| f["start"] == start).unwrap();
        let named =
            f["tests"].as_array().unwrap().iter().map(|i| plan["tests"][i.as_u64().unwrap() as usize]["name"].clone());
        named.map(|n| n.as_str().unwrap().to_string()).collect()
    };
    assert_eq!(
        (tests(3), tests(13)),
        (vec!["TestAdds".to_string(), "TestAddsAgain".into(), "TestSlow".into()], vec!["TestAdult".to_string()])
    );
    git(&s.repo, &["checkout", "-q", "calc.go"]);
    let cfg = std::fs::read_to_string(s.repo.join("slimfit.toml")).unwrap();
    let cfg = cfg.replace(
        "preset = \"go\"",
        "preset = \"go\"\ntest_command = \"go test ./... > \\\"$SLIMFIT_OUT/test.json\\\"\"",
    );
    std::fs::write(s.repo.join("slimfit.toml"), cfg).unwrap();
    s.error(
        &["check", "--fresh"],
        &["_report at", "fix: fix the command's failure in its log", "standin go test: no -json"],
    );
}
