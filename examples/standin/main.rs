//! Stand-ins for the tools slimfit drives, for slimfit's own tests: one
//! binary, linked under each tool's name (`cargo`, `cargo-nextest`,
//! `llvm-profdata`, `llvm-cov`, `go`, `swift`, `swiftc`, `xcrun`,
//! `xcodebuild`, `xcodegen`, `npx`, `gradlew`, `uv`, `moon`) into a directory placed
//! first on PATH, under a Go test binary's (`<package>.test`) where `go
//! test -c` builds one, under `swiftpm-testing-helper` in the toolchain
//! `xcrun -f swift` names, and under the Go and Swift presets' mutators
//! (`go-mutants`, `swift-mutants`) where `go build` and `swiftc` build them. It reads the arguments as the real tool does, refuses
//! (exit 64, no report) what the real tool would not take, and writes the
//! real reports of `testdata/<language>/reports` where the real tool
//! writes its own. Its state is one JSON file (see `state.rs`): every call
//! is recorded there, and faults are injected from it.

mod state;
#[allow(dead_code)]
#[path = "../../crates/slimfit-service/src/tools.rs"]
mod tools;

use state::{Call, ENV, Fault, SETUP_SCRIPT, State};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tools::*;

/// A tool's work: the reports to write, each a source under the state's
/// `reports` and a destination; what to print on stdout; the exit status
/// the real tool would give.
#[derive(Default)]
struct Work {
    copies: Vec<(String, PathBuf)>,
    stdout: Option<String>,
    exit: i32,
    /// Files it writes beside the reports, each with its text: an archive.
    files: Vec<(PathBuf, String)>,
    /// Done before the reports: e.g. the build directory a later step reads.
    prepare: Vec<Box<dyn FnOnce()>>,
    /// cargo-mutants' `-F` and `--in-diff`: only the mutants these keep are in its reports.
    named: Option<Kept>,
}

/// The mutants cargo-mutants keeps of its list: those whose span touches a
/// line `--in-diff` adds (with `-F`, of the names given; cargo-mutants 27
/// keeps a field deletion whatever its name).
#[derive(Clone, Default)]
struct Kept {
    names: Option<Vec<String>>,
    lines: Option<std::collections::BTreeMap<String, std::collections::BTreeSet<u64>>>,
    /// The real list: an outcome names no span, so its listed entry is kept or not.
    list: Vec<serde_json::Value>,
    /// Where the phases write each mutant's outcome that is theirs, not the
    /// real report's, as `<summary> <name>`: one that did not build, and
    /// every one under `own_outcomes`.
    phases: Option<PathBuf>,
    own_outcomes: bool,
}

impl Kept {
    fn keeps(&self, m: &serde_json::Value) -> bool {
        let name = m["name"].as_str().unwrap_or("");
        let named = m["genre"] == "StructField" || self.names.as_ref().is_none_or(|n| n.iter().any(|w| w == name));
        let span = |at: &str| m["span"][at]["line"].as_u64().unwrap_or(0);
        let file = m["file"].as_str().unwrap_or("");
        let touched = self
            .lines
            .as_ref()
            .is_none_or(|l| l.get(file).is_some_and(|l| (span("start")..=span("end")).any(|n| l.contains(&n))));
        named && touched
    }
}

/// The lines a unified diff adds, per file; refused, as cargo-mutants
/// refuses it, when one is not what the file in `dir` holds there.
fn in_diff(
    diff: &str,
    dir: &Path,
) -> Result<std::collections::BTreeMap<String, std::collections::BTreeSet<u64>>, Refusal> {
    let mut out: std::collections::BTreeMap<String, std::collections::BTreeSet<u64>> = Default::default();
    let (mut file, mut at) = (String::new(), 0u64);
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ ") {
            file = f.strip_prefix("b/").unwrap_or(f).to_string();
        } else if let Some(h) = l.strip_prefix("@@ ") {
            let new = h.split(" +").nth(1).and_then(|n| n.split([',', ' ']).next()?.parse().ok());
            at = new.ok_or(format!("--in-diff: a hunk header {l:?}"))?;
        } else if let Some(added) = l.strip_prefix('+') {
            let text = std::fs::read_to_string(dir.join(&file)).map_err(|e| format!("--in-diff: {file}: {e}"))?;
            if text.lines().nth(at as usize - 1) != Some(added) {
                return Err(format!("Diff content doesn't match source file: {file} line {at}"));
            }
            out.entry(file.clone()).or_default().insert(at);
            at += 1;
        } else if l.starts_with(' ') {
            at += 1;
        }
    }
    Ok(out)
}

type Refusal = String;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let tool = Path::new(&args[0]).file_name().unwrap().to_string_lossy().into_owned();
    let args = &args[1..];
    let path = PathBuf::from(std::env::var(ENV).unwrap_or_else(|_| die(&tool, &format!("{ENV} is not set"))));
    // Stand-ins run at once (the Rust preset reads each test's profile in
    // parallel): each records its call under the state's lock.
    let lock = std::fs::File::create(path.with_extension("lock")).unwrap();
    // SAFETY: flock on a file this process holds open.
    assert_eq!(unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) }, 0);
    let mut state = State::load(&path);
    // A caller that runs a failed setup script again and again is let go: its test counts the calls.
    if state.calls.iter().filter(|c| c.step == "cargo-nextest nextest").count() > 20 {
        state.copy_fails.remove(SETUP_SCRIPT);
    }
    let dir = std::env::current_dir().unwrap();
    let sub = args.iter().find(|a| !a.starts_with('-')).cloned().unwrap_or_default();
    let step = match tool.as_str() {
        "gradlew" if args.iter().any(|a| a == "pitest") => "gradlew pitest".to_string(),
        "gradlew" => "gradlew test".to_string(),
        "go" if args.iter().any(|a| a == "-c") => "go test -c".to_string(),
        // The Go and Swift presets' mutators, run from where their build put them.
        "go-mutants" | "swift-mutants" => tool.clone(),
        SWIFT_HELPER => format!("{tool} {}", if args.iter().any(|a| a == "--list-tests") { "list" } else { "run" }),
        // A Go test binary: its step is the flag it was run with.
        t if t.ends_with(".test") => format!("{t} {}", args.first().map_or("", |a| a.split('=').next().unwrap_or(""))),
        "uv" => format!("uv {}", uv_program(args).map(|(p, _)| p).unwrap_or_default()),
        "moon" => moon_step(args),
        // Its action comes last, after the values of its options.
        "xcodebuild" => format!("xcodebuild {}", args.last().map_or("", String::as_str)),
        _ => format!("{tool} {sub}"),
    };
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    state.calls.push(Call { step: step.clone(), args: args.to_vec(), dir: dir.clone(), target_dir });
    state.save(&path);
    drop(lock);
    let fault = state.faults.get(&step).copied().unwrap_or_default();

    let work = match tool.as_str() {
        "cargo" => cargo(&sub, args, &dir, &state.reports, !state.copy_fails.is_empty()),
        "llvm-profdata" => llvm_profdata(&sub, args),
        "llvm-cov" => llvm_cov(&sub, args, &state.reports),
        "cargo-nextest" => nextest(args, &dir, &state.reports, fault.first_test_fails, &state.copy_fails),
        "go" => go(&sub, args, &dir, &state.reports, &state.copy_fails),
        t if t.ends_with(".test") => go_test_binary(args, &state.reports),
        "go-mutants" => go_mutants(args, &dir, &state.reports, !state.copy_fails.is_empty()),
        "swift" => swift(&sub, args, &dir),
        "swiftc" => swiftc(args),
        SWIFT_HELPER => swift_helper(args, &dir),
        "swift-mutants" => mutator(args, &dir, &state.reports, SWIFT_MUTANTS_OUTCOMES),
        "xcrun" => xcrun(args, &dir, &state.reports, path.parent().unwrap()),
        "xcodebuild" => xcodebuild(args, &dir),
        "xcodegen" => xcodegen(&sub, args, &dir),
        "gradlew" => gradlew(args),
        "npx" => npx(&sub, args),
        "uv" => uv(args, &dir, &state.reports, !state.copy_fails.is_empty()),
        "moon" => moon(&step, args, &dir, &state.copy_fails),
        _ => Err(format!("no stand-in for {tool}")),
    };
    let work = work.unwrap_or_else(|why| die(&step, &why));
    run(work, &state.reports, &dir, fault, &step);
}

fn die(step: &str, why: &str) -> ! {
    eprintln!("standin {step}: {why}");
    std::process::exit(64);
}

fn run(work: Work, reports: &Path, dir: &Path, fault: Fault, step: &str) {
    let root = dir.to_string_lossy();
    for p in work.prepare {
        p();
    }
    if fault.no_report {
        eprintln!("standin {step}: writing no report (injected)");
    } else {
        for (src, dst) in &work.copies {
            match &work.named {
                Some(names) => {
                    std::fs::create_dir_all(dir.join(dst).parent().unwrap()).unwrap();
                    std::fs::write(dir.join(dst), named(&read(&reports.join(src), &root), names)).unwrap();
                }
                None => copy(&reports.join(src), &dir.join(dst), &root),
            }
        }
        for (path, text) in &work.files {
            std::fs::write(dir.join(path), text).unwrap();
        }
        if let Some(s) = &work.stdout {
            let text = read(&reports.join(s), &root);
            print!("{}", work.named.as_ref().map_or(text.clone(), |n| named(&text, n)));
        }
    }
    let exit = if fault.exit != 0 { fault.exit } else { work.exit };
    if exit != 0 {
        eprintln!("standin {step}: exiting {exit}");
    }
    std::process::exit(exit);
}

/// cargo-mutants' list (`--list --json`) or `outcomes.json`, with only the
/// mutants named (and the baseline) left in.
fn named(text: &str, kept: &Kept) -> String {
    let mut v: serde_json::Value = serde_json::from_str(text).unwrap();
    let listed = |name: &str| kept.list.iter().find(|m| m["name"] == name).is_some_and(|m| kept.keeps(m));
    let phases = kept.phases.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    match v.as_array_mut() {
        Some(list) => list.retain(|m| kept.keeps(m)),
        None => {
            let outcomes = v["outcomes"].as_array_mut().unwrap();
            outcomes.retain(|o| {
                o["scenario"]["Mutant"].is_null() || listed(o["scenario"]["Mutant"]["name"].as_str().unwrap_or(""))
            });
            for o in outcomes.iter_mut() {
                let own = phases.lines().filter_map(|l| l.split_once(' '));
                if let Some((summary, _)) = own.into_iter().find(|(_, n)| o["scenario"]["Mutant"]["name"] == *n) {
                    o["summary"] = summary.into();
                }
            }
        }
    }
    serde_json::to_string_pretty(&v).unwrap()
}

/// The names `-F` gives, as slimfit writes each: anchored, its metacharacters escaped.
fn names(args: &[String]) -> Result<Option<Vec<String>>, Refusal> {
    let mut out = Vec::new();
    for (i, _) in args.iter().enumerate().filter(|(_, a)| *a == "-F") {
        let re = args.get(i + 1).ok_or("-F needs a regex")?;
        let inner = re.strip_prefix('^').and_then(|r| r.strip_suffix('$')).ok_or(format!("-F {re} is not anchored"))?;
        let mut name = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            name.push(if c == '\\' { chars.next().ok_or(format!("-F {re} ends in a lone \\"))? } else { c });
        }
        out.push(name);
    }
    Ok((!out.is_empty()).then_some(out))
}

/// A report's text with the project root put in for `/REPO`.
fn read(src: &Path, root: &str) -> String {
    std::fs::read_to_string(src).unwrap_or_else(|e| panic!("{}: {e}", src.display())).replace("/REPO", root)
}

/// Copies a report file, or a directory of them, rooting it at `root`.
fn copy(src: &Path, dst: &Path, root: &str) {
    if src.is_dir() {
        std::fs::create_dir_all(dst).unwrap();
        for e in std::fs::read_dir(src).unwrap().flatten() {
            copy(&e.path(), &dst.join(e.file_name()), root);
        }
    } else {
        std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
        std::fs::write(dst, read(src, root)).unwrap();
    }
}

/// The value of `name`, given as `name value` or `name=value`.
fn value(args: &[String], name: &str) -> Option<String> {
    let at = args.iter().position(|a| a == name);
    at.and_then(|i| args.get(i + 1).cloned())
        .or_else(|| args.iter().find_map(|a| a.strip_prefix(&format!("{name}=")).map(String::from)))
}

/// Every value of `name`, each given as `name value` or `name=value`.
fn values(args: &[String], name: &str) -> Vec<String> {
    let prefix = format!("{name}=");
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a == name {
            out.extend(args.get(i + 1).cloned());
        } else if let Some(v) = a.strip_prefix(&prefix) {
            out.push(v.to_string());
        }
    }
    out
}

fn need(args: &[String], name: &str) -> Result<String, Refusal> {
    value(args, name).ok_or_else(|| format!("no {name}"))
}

fn has(args: &[String], flag: &str) -> Result<(), Refusal> {
    if args.iter().any(|a| a == flag) { Ok(()) } else { Err(format!("no {flag}")) }
}

fn sub_is(sub: &str, want: &str) -> Result<(), Refusal> {
    if sub == want { Ok(()) } else { Err(format!("no subcommand {sub:?}")) }
}

/// `cargo llvm-cov nextest-archive`, `cargo llvm-cov show-env`, `cargo mutants`, and `cargo nextest`.
fn cargo(sub: &str, args: &[String], dir: &Path, reports: &Path, own_outcomes: bool) -> Result<Work, Refusal> {
    match sub {
        // The environment the test run builds with, as the mutants command reads it.
        "llvm-cov" if args.get(1).map(String::as_str) == Some("show-env") => {
            has(args, "--sh")?;
            Ok(Work { stdout: Some("show-env.sh".into()), ..Work::default() })
        }
        // The tests, built (one binary, a script that records its test where
        // `LLVM_PROFILE_FILE` says) into the archive alone, as if a build
        // elsewhere had then taken the build directory's away.
        "llvm-cov" => {
            if args.get(1).map(String::as_str) != Some("nextest-archive") {
                return Err("only `llvm-cov nextest-archive` and `llvm-cov show-env` stand in".into());
            }
            has(args, "--workspace")?;
            let archive = need(args, "--archive-file")?;
            Ok(Work { files: vec![(archive.into(), format!("{ARCHIVED}\n{TEST_BINARY}"))], ..Work::default() })
        }
        "mutants" => {
            let out = PathBuf::from(need(args, "--output")?);
            // Every file, as it names them, whatever the diff.
            if args.iter().any(|a| a == "--list-files") {
                return Ok(Work { stdout: Some("mutants.files.txt".into()), ..Work::default() });
            }
            let lines = match value(args, "--in-diff") {
                Some(diff) => {
                    let text = std::fs::read_to_string(&diff).map_err(|e| format!("--in-diff {diff}: {e}"))?;
                    Some(in_diff(&text, dir)?)
                }
                None => None,
            };
            let list = std::fs::read_to_string(reports.join("mutants.list.json")).unwrap_or("[]".into());
            let list = serde_json::from_str(&list).unwrap_or_default();
            let kept =
                Kept { names: names(args)?, lines, list, phases: Some(out.join("standin-phases")), own_outcomes };
            // As cargo-mutants returns when `--in-diff` keeps no mutant: no report, exit 0.
            if kept.lines.is_some() && !kept.list.iter().any(|m| kept.keeps(m)) {
                eprintln!(" INFO No mutants to filter");
                return Ok(Work::default());
            }
            if args.iter().any(|a| a == "--list") {
                has(args, "--json")?;
                return Ok(Work { stdout: Some("mutants.list.json".into()), named: Some(kept), ..Work::default() });
            }
            let outcomes = out.join(CARGO_MUTANTS_OUTCOMES);
            // cargo-mutants exits 2 when a mutant was missed.
            let text = std::fs::read_to_string(reports.join("outcomes.json")).unwrap_or_default();
            let missed = named(&text, &kept).contains("\"MissedMutant\"");
            let (reports, dir) = (reports.to_path_buf(), dir.to_path_buf());
            let skip = value(args, "--baseline").is_some_and(|b| b == "skip");
            let only = kept.clone();
            let build_flags = cargo_build_flags(args);
            let test_args = values(args, "--cargo-test-arg");
            Ok(Work {
                copies: vec![("outcomes.json".into(), outcomes)],
                exit: if missed { 2 } else { 0 },
                prepare: vec![Box::new(move || {
                    test_mutants(&reports, &dir, &out, skip, &only, &build_flags, &test_args)
                })],
                named: Some(kept),
                ..Work::default()
            })
        }
        // As cargo runs a subcommand it does not have: `cargo-nextest` from PATH.
        "nextest" => {
            let status = std::process::Command::new("cargo-nextest").args(args).status();
            Ok(Work {
                exit: status.map_err(|e| format!("cargo-nextest: {e}"))?.code().unwrap_or(101),
                ..Work::default()
            })
        }
        _ => Err(format!("no subcommand {sub:?}")),
    }
}

/// cargo's build flags among cargo-mutants' `args` (`--features`,
/// `--all-features`, `--no-default-features`), each as one argument: it
/// gives them to every build and test run of a mutant.
fn cargo_build_flags(args: &[String]) -> Vec<String> {
    let mut out: Vec<String> = values(args, "--features").into_iter().map(|f| format!("--features={f}")).collect();
    out.extend(args.iter().filter(|a| *a == "--all-features" || *a == "--no-default-features").cloned());
    out
}

/// cargo-mutants' build and test phases, as `--test-tool nextest` runs them: in a build
/// directory under `out`, unmutated first unless `skip`, then once per
/// mutant of the real list `kept` keeps, in the list's order, with the
/// lines its diff takes out put back as its diff puts them in, `cargo
/// nextest run --no-run`, then, if that built, `cargo nextest run`, each
/// with `build_flags`, and the run with `test_args` (its
/// `--cargo-test-arg`s); the
/// outcomes that are theirs are written to `kept.phases`, and what a mutant's
/// phases print to its log, where the real report names it. Only
/// when there is a `cargo-nextest` to run.
fn test_mutants(
    reports: &Path,
    dir: &Path,
    out: &Path,
    skip: bool,
    kept: &Kept,
    build_flags: &[String],
    test_args: &[String],
) {
    let on_path =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join("cargo-nextest").is_file());
    if !on_path {
        return;
    }
    let listed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(reports.join("mutants.list.json")).unwrap()).unwrap();
    let build = out.join("standin-build");
    let outcomes = std::fs::read_to_string(reports.join("outcomes.json")).unwrap_or("{}".into());
    let outcomes: serde_json::Value = serde_json::from_str(&outcomes).unwrap();
    let log = out.join("standin.log");
    let nextest = |phase: &[&str]| {
        let to = std::fs::OpenOptions::new().append(true).create(true).open(&log).unwrap();
        let status = std::process::Command::new("cargo")
            .args(["nextest", "run"])
            .args(phase)
            .args(["--verbose", "--package=calc@0.1.0"])
            .args(build_flags)
            .args(if phase.is_empty() { test_args } else { &[] })
            .current_dir(&build)
            .stdout(to.try_clone().unwrap())
            .stderr(to)
            .status()
            .unwrap();
        status.code().expect("cargo nextest run was killed") == 0
    };
    // The build phase (`--no-run`), then, if it built, the test phase.
    let test = || {
        let built = nextest(&["--no-run"]);
        (built, built && !nextest(&[]))
    };
    let copy = |file: &str| {
        std::fs::create_dir_all(build.join(file).parent().unwrap()).unwrap();
        std::fs::copy(dir.join(file), build.join(file)).unwrap();
    };
    let files: std::collections::BTreeSet<&str> =
        listed.as_array().unwrap().iter().map(|m| m["file"].as_str().unwrap()).collect();
    files.iter().chain(dir.join(NEXTEST_CONFIG).exists().then_some(&NEXTEST_CONFIG)).for_each(|f| copy(f));
    if !skip {
        test();
    }
    let mut phases = String::new();
    for m in listed.as_array().unwrap().iter().filter(|m| kept.keeps(m)) {
        let file = m["file"].as_str().unwrap();
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        let (at, taken, put) = changed(m["diff"].as_str().unwrap());
        lines.splice(at - 1..at - 1 + taken, put);
        std::fs::write(build.join(file), lines.join("\n") + "\n").unwrap();
        let summary = match test() {
            (false, _) => Some("Unviable"),
            (_, caught) => kept.own_outcomes.then_some(if caught { "CaughtMutant" } else { "MissedMutant" }),
        };
        phases.extend(summary.map(|s| format!("{s} {}\n", m["name"].as_str().unwrap())));
        print!("{}", std::fs::read_to_string(&log).unwrap());
        let named = outcomes["outcomes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["scenario"]["Mutant"]["name"] == m["name"]);
        match named.and_then(|o| o["log_path"].as_str()) {
            Some(at) => {
                let at = out.join(CARGO_MUTANTS_OUTCOMES).with_file_name(at);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::fs::rename(&log, at).unwrap();
            }
            None => std::fs::remove_file(&log).unwrap(),
        }
        copy(file);
    }
    if let Some(p) = &kept.phases {
        std::fs::write(p, phases).unwrap();
    }
}

/// What a mutant's diff (one hunk) changes: the first line it takes out,
/// how many it takes out, and the lines it puts in.
fn changed(diff: &str) -> (usize, usize, Vec<String>) {
    let mut lines = diff.lines().skip_while(|l| !l.starts_with("@@ "));
    let header = lines.next().unwrap();
    let mut at: usize = header[4..].split([',', ' ']).next().unwrap().parse().unwrap();
    let mut lines = lines.peekable();
    while lines.next_if(|l| l.starts_with(' ')).is_some() {
        at += 1;
    }
    let (mut out, mut put) = (0, Vec::new());
    for l in lines {
        if l.starts_with('-') {
            out += 1;
        } else if let Some(p) = l.strip_prefix('+') {
            put.push(p.to_string());
        } else {
            break;
        }
    }
    (at, out, put)
}

/// The archive's one test binary, where it is under the build directory,
/// and its text: it records its test (`$T`) as a profile.
const ARCHIVED: &str = "target/debug/deps/calc-standin";
const TEST_BINARY: &str = "#!/bin/sh\nprintf %s \"$T\" > \"${LLVM_PROFILE_FILE%-%p-%m.profraw}-$$-1.profraw\"\n";
/// The repository's nextest configuration: its profiles.
const NEXTEST_CONFIG: &str = ".config/nextest.toml";

/// `cargo-nextest nextest run`: its tool configuration files must be
/// nextest's TOML, a `--profile` other than `default` one the repository
/// configures, and its filtersets (`-E`, any one of which runs a test) in
/// the grammar of [`matches`]. The tests are the reach report's, those
/// the filtersets match; every one passes but the first when
/// `first_fails`, and then, as nextest stops at a failure unless told how
/// many to take ([`stops_after`]), only it runs and the rest are said not
/// to. From `--archive-file`, it extracts the binary to `--extract-to` and
/// runs each test through the runner `--config` sets, writing the real
/// JUnit report, of those tests only, under the profile's store;
/// otherwise (cargo-mutants' copy) it prints each test it runs, those of
/// `copy_fails` fail, the JUnit report a tool configuration asks for says
/// which (the real one of a failed setup script, and no test, when
/// `copy_fails` holds that), and it fails with none to run unless `$NEXTEST_NO_TESTS` is `pass`. `nextest list -T oneline` of an
/// archive prints the tests, as `<binary> <name>`, and takes no flag of a
/// run's failures.
fn nextest(
    args: &[String],
    dir: &Path,
    reports: &Path,
    first_fails: bool,
    copy_fails: &BTreeMap<String, String>,
) -> Result<Work, Refusal> {
    let list = match (args.first().map(String::as_str), args.get(1).map(String::as_str)) {
        (Some("nextest"), Some("run")) => false,
        (Some("nextest"), Some("list")) => true,
        _ => return Err("only `nextest run` and `nextest list` stand in".into()),
    };
    let stops = if list {
        if let Some(f) = args.iter().find(|a| FAILURE_FLAGS.iter().any(|f| a.split('=').next() == Some(f))) {
            return Err(format!("unexpected argument '{f}' found"));
        }
        None
    } else {
        stops_after(args)?
    };
    let mut junit = None;
    for config in values(args, "--tool-config-file") {
        let (tool, path) = config.split_once(':').ok_or("--tool-config-file is not tool:path")?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        let toml: toml::Value = text.parse::<toml::Table>().map_err(|e| format!("{path}: {e}"))?.into();
        let path = ["profile", "default", "junit", "path"].iter().try_fold(&toml, |v, k| v.get(k));
        junit = junit.or(path.and_then(|p| p.as_str()).filter(|_| tool == "slimfit").map(String::from));
    }
    let profile = value(args, "--profile").unwrap_or("default".into());
    let configured = std::fs::read_to_string(dir.join(NEXTEST_CONFIG)).unwrap_or_default().parse::<toml::Table>();
    if profile != "default" && configured.ok().and_then(|c| c.get("profile")?.get(&profile).cloned()).is_none() {
        return Err(format!("profile {profile:?} not found in {NEXTEST_CONFIG}"));
    }
    let filters: Vec<String> = values(args, "-E").into_iter().chain(values(args, "--filterset")).collect();
    let reach = std::fs::read_to_string(reports.join(REACH)).unwrap();
    let mut tests = Vec::new();
    for (binary, name) in reach.lines().filter_map(|l| l.strip_prefix("test ")?.split_once('\t')) {
        let hits = filters.iter().map(|f| matches(f, binary, name)).collect::<Result<Vec<bool>, _>>()?;
        if filters.is_empty() || hits.contains(&true) {
            tests.push((binary.to_string(), name.to_string()));
        }
    }
    // nextest extracts an archive only where it is not yet.
    let into = value(args, "--extract-to").map(PathBuf::from);
    if let Some(at) = into.as_ref().map(|i| i.join("target")).filter(|t| t.exists()) {
        return Err(format!("destination `{}` already exists", at.display()));
    }
    if list {
        has(args, "-T")?;
        need(args, "--archive-file")?;
        tests.iter().for_each(|(b, n)| println!("{b} {n}"));
        return Ok(Work::default());
    }
    let listed = tests.len();
    let (no_run, archive) = (args.iter().any(|a| a == "--no-run"), value(args, "--archive-file"));
    let code = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap_or_default();
    let in_copy = |n: &str| archive.is_none() && State::fails(copy_fails, n, &code);
    let mut fails: Vec<bool> =
        tests.iter().enumerate().map(|(i, (_, n))| !no_run && (first_fails && i == 0 || in_copy(n))).collect();
    let failed = fails.iter().position(|f| *f);
    if let Some(at) = failed.filter(|_| stops == Some(1)) {
        tests.truncate(at + 1);
        fails.truncate(at + 1);
    }
    let not_run = listed - tests.len();
    let said = move || {
        if not_run > 0 {
            eprintln!(
                "warning: {not_run}/{listed} tests were not run due to test failure (run with --no-fail-fast to run all tests, or run with --max-fail)"
            );
        }
    };
    let exit = if failed.is_some() { 100 } else { 0 };
    let Some(archive) = archive else {
        if no_run {
            return Ok(Work::default());
        }
        if !tests.is_empty() && in_copy(SETUP_SCRIPT) {
            let store = dir.join(NEXTEST_STORE).join(&profile);
            std::fs::create_dir_all(&store).unwrap();
            let to = store.join(junit.ok_or("no slimfit junit path")?);
            return Ok(Work { copies: vec![("setup-script.junit.xml".into(), to)], exit: 105, ..Work::default() });
        }
        let mut cases = String::new();
        for ((b, n), fails) in tests.iter().zip(fails) {
            println!("standin nextest: runs {b} {n}");
            let failure = if fails { "<failure type=\"test failure\"/>" } else { "" };
            cases += &format!("<testcase name=\"{n}\" classname=\"{b}\" time=\"0.01\">{failure}</testcase>\n");
        }
        if let Some(junit) = junit {
            let store = dir.join(NEXTEST_STORE).join(&profile);
            std::fs::create_dir_all(&store).unwrap();
            std::fs::write(store.join(junit), format!("<testsuites>\n{cases}</testsuites>\n")).unwrap();
        }
        said();
        let none = tests.is_empty();
        if none && std::env::var("NEXTEST_NO_TESTS").as_deref() != Ok("pass") {
            eprintln!("error: no tests to run");
            return Ok(Work { exit: 4, ..Work::default() });
        }
        return Ok(Work { exit, ..Work::default() });
    };
    has(args, "--workspace-remap")?;
    if let Some(f) = args.iter().find(|a| CARGO_BUILD_FLAGS.contains(&a.split('=').next().unwrap_or(""))) {
        return Err(format!("the argument '--archive-file <PATH>' cannot be used with '{f}'"));
    }
    let into = into.ok_or("no --extract-to")?;
    let text = std::fs::read_to_string(dir.join(&archive)).map_err(|e| format!("--archive-file {archive}: {e}"))?;
    let (path, binary) = text.split_once('\n').ok_or("--archive-file: not a stand-in's archive")?;
    let into = into.canonicalize().map_err(|e| format!("--extract-to {}: {e}", into.display()))?.join(path);
    std::fs::create_dir_all(into.parent().unwrap()).unwrap();
    std::fs::write(&into, binary).unwrap();
    std::fs::set_permissions(&into, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let runner = runner(&need(args, "--config")?)?;
    let junit = junit.ok_or("the nextest config sets no profile.default.junit.path")?;
    let kept = std::fs::read_to_string(reports.join("junit.xml")).unwrap();
    let ran = |l: &&str| !l.contains("<testcase ") || tests.iter().any(|(_, n)| l.contains(&format!("name=\"{n}\"")));
    let report = kept.lines().filter(ran).map(|l| format!("{l}\n")).collect();
    let store = dir.join(NEXTEST_STORE).join(&profile);
    std::fs::create_dir_all(&store).unwrap();
    Ok(Work {
        files: vec![(store.join(junit), report)],
        prepare: vec![Box::new(move || run_tests(&runner, &tests, &into)), Box::new(said)],
        exit,
        ..Work::default()
    })
}

/// cargo's build flags, which nextest refuses beside `--archive-file`: the
/// archive was built with its own.
const CARGO_BUILD_FLAGS: &[&str] = &["--features", "-F", "--all-features", "--no-default-features"];

/// nextest's flags of a run's failures; it takes each once, and a number
/// of failures (`--max-fail`) beside no other.
const FAILURE_FLAGS: &[&str] = &["--no-fail-fast", "--nff", "--fail-fast", "--ff", "--max-fail"];

/// After how many failures a run stops: `None`, every test runs. One
/// unless a flag says otherwise; the last of `--fail-fast` and
/// `--no-fail-fast` wins.
fn stops_after(args: &[String]) -> Result<Option<usize>, Refusal> {
    let given: Vec<&str> =
        args.iter().filter_map(|a| FAILURE_FLAGS.iter().find(|f| a.split('=').next() == Some(**f)).copied()).collect();
    if let Some(f) = given.iter().find(|f| given.iter().filter(|g| g == f).count() > 1) {
        return Err(format!("the argument '{f}' cannot be used multiple times"));
    }
    if given.contains(&"--max-fail") && given.len() > 1 {
        return Err("the argument '--max-fail' cannot be used with another flag of failures".into());
    }
    if let Some(n) = value(args, "--max-fail") {
        let n = n.split(':').next().unwrap_or_default();
        return if n == "all" { Ok(None) } else { n.parse().map(Some).map_err(|_| format!("--max-fail {n}")) };
    }
    Ok(if matches!(given.last(), Some(&"--no-fail-fast" | &"--nff")) { None } else { Some(1) })
}

/// Whether filterset `expr` matches test `name` of `binary`: nextest's
/// grammar as far as slimfit's runs write it (`test(=name)`, `test(part)`,
/// `binary_id(=id)`, `all()`, `not`, `&`, `|`, parentheses, `\` escaping
/// in an argument).
fn matches(expr: &str, binary: &str, name: &str) -> Result<bool, Refusal> {
    struct P<'a> {
        rest: &'a str,
        binary: &'a str,
        name: &'a str,
    }
    impl P<'_> {
        fn eat(&mut self, t: &str) -> bool {
            self.rest = self.rest.trim_start();
            self.rest.strip_prefix(t).map(|r| self.rest = r).is_some()
        }
        fn or(&mut self) -> Result<bool, Refusal> {
            let mut v = self.and()?;
            while self.eat("|") {
                v |= self.and()?;
            }
            Ok(v)
        }
        fn and(&mut self) -> Result<bool, Refusal> {
            let mut v = self.atom()?;
            while self.eat("&") {
                v &= self.atom()?;
            }
            Ok(v)
        }
        fn atom(&mut self) -> Result<bool, Refusal> {
            if self.eat("not") {
                return Ok(!self.atom()?);
            }
            if self.eat("all()") {
                return Ok(true);
            }
            if self.eat("(") {
                let v = self.or()?;
                return if self.eat(")") { Ok(v) } else { Err(format!("no `)` before {:?}", self.rest)) };
            }
            let of = if self.eat("test(") {
                self.name
            } else if self.eat("binary_id(") {
                self.binary
            } else {
                return Err(format!("no filter at {:?}", self.rest));
            };
            let mut arg = String::new();
            let mut chars = self.rest.char_indices();
            loop {
                match chars.next() {
                    Some((i, ')')) => break self.rest = &self.rest[i + 1..],
                    Some((_, '\\')) => arg.extend(chars.next().map(|(_, c)| c)),
                    Some((_, c)) => arg.push(c),
                    None => return Err("an unclosed filter".into()),
                }
            }
            Ok(arg.strip_prefix('=').map_or(of.contains(&arg), |a| of == a))
        }
    }
    let mut p = P { rest: expr, binary, name };
    let v = p.or()?;
    if p.rest.trim().is_empty() { Ok(v) } else { Err(format!("filterset {expr:?}: {:?} is left over", p.rest)) }
}

/// The runner `--config` sets for every target (`target.'cfg(all())'.runner
/// = [...]`), as nextest takes it from cargo's configuration.
fn runner(config: &str) -> Result<Vec<String>, Refusal> {
    let table: toml::Table = config.parse().map_err(|e| format!("--config {config}: {e}"))?;
    let runner = table
        .get("target")
        .and_then(|t| t.get("cfg(all())"))
        .and_then(|t| t.get("runner"))
        .and_then(|r| r.as_array())
        .ok_or(format!("--config {config}: no target.'cfg(all())'.runner"))?;
    Ok(runner.iter().filter_map(|v| v.as_str().map(String::from)).collect())
}

/// nextest's run, as the runner sees it: each test run through `runner`
/// with the variables nextest sets, as the extracted `binary`, which
/// writes a profile where `LLVM_PROFILE_FILE` says (holding its test,
/// which the `llvm-cov` stand-in reads back).
fn run_tests(runner: &[String], tests: &[(String, String)], binary: &Path) {
    for (b, name) in tests {
        let ok = std::process::Command::new(&runner[0])
            .args(&runner[1..])
            .arg(binary)
            .env("NEXTEST_BINARY_ID", b)
            .env("NEXTEST_TEST_NAME", name)
            .env("T", format!("{b}\t{name}"))
            .status()
            .unwrap()
            .success();
        assert!(ok, "the runner failed on {b} {name}");
    }
}

/// `llvm-profdata merge -sparse <profile>... -o <out>`: the profiles
/// `run_tests` wrote each hold their test; the merged one holds it too.
/// Merged from a list (`-f`), of every test's: the whole run's, `MERGED`.
fn llvm_profdata(sub: &str, args: &[String]) -> Result<Work, Refusal> {
    sub_is(sub, "merge")?;
    has(args, "-sparse")?;
    let out = need(args, "-o")?;
    if let Some(list) = value(args, "-f") {
        std::fs::read_to_string(&list).map_err(|e| format!("-f {list}: {e}"))?;
        std::fs::write(out, MERGED).unwrap();
        return Ok(Work::default());
    }
    let profile = args.iter().skip_while(|a| *a != "-sparse").nth(1).ok_or("no profile")?;
    std::fs::copy(profile, out).map_err(|e| format!("{profile}: {e}"))?;
    Ok(Work::default())
}

const MERGED: &str = "every test";

/// `llvm-cov export -format=lcov -instr-profile=<profile> -object <binary>...`:
/// of a merged profile, the real report's section for its test; of the
/// whole run's, the real report. Each object must be there.
fn llvm_cov(sub: &str, args: &[String], reports: &Path) -> Result<Work, Refusal> {
    sub_is(sub, "export")?;
    has(args, "-format=lcov")?;
    has(args, "-object")?;
    if let Some(gone) = values(args, "-object").into_iter().find(|o| !Path::new(o).is_file()) {
        return Err(format!("{gone}: No such file or directory"));
    }
    let profile = args.iter().find_map(|a| a.strip_prefix("-instr-profile=")).ok_or("no -instr-profile")?;
    let test = std::fs::read_to_string(profile).map_err(|e| format!("{profile}: {e}"))?;
    if test == MERGED {
        return Ok(Work { stdout: Some("lcov.info".into()), ..Work::default() });
    }
    let reach = std::fs::read_to_string(reports.join(REACH)).unwrap();
    let section: Vec<&str> = reach
        .lines()
        .skip_while(|l| l.strip_prefix("test ") != Some(test.as_str()))
        .skip(1)
        .take_while(|l| !l.starts_with("test "))
        .collect();
    print!("{}", section.iter().map(|l| format!("{}\n", l.replace("/REPO", "."))).collect::<String>());
    Ok(Work::default())
}

/// `go test -json -coverpkg=./... -coverprofile=<file>`: the JSON on
/// stdout. With `-run '^$'` (the build, `-coverpkg=./...` too): no test
/// runs, and nothing is written. With `-c
/// -cover -coverpkg=./... -o <binary>`: the package's test binary, this stand-in under it.
/// `go list -f <template> ./...`: the sample's one package, by the import
/// path the real per-test report gives it, and its directory.
/// `go list -find .` prints that path alone. With `-vet=off`, a
/// mutant's test run ([`go_failures`]).
fn go(
    sub: &str,
    args: &[String],
    dir: &Path,
    reports: &Path,
    copy_fails: &BTreeMap<String, String>,
) -> Result<Work, Refusal> {
    let package = || go_tests(reports)[0].0.clone();
    if sub == "list" && args.iter().any(|a| a == "-find") {
        println!("{}", package());
        return Ok(Work::default());
    }
    if sub == "list" {
        need(args, "-f")?;
        println!("{}\t{}", package(), dir.display());
        return Ok(Work::default());
    }
    if sub == "build" {
        return go_build(args);
    }
    sub_is(sub, "test")?;
    if args.iter().any(|a| a == "-c") {
        has(args, "-cover")?;
        has(args, "-coverpkg=./...")?;
        let binary = PathBuf::from(need(args, "-o")?);
        if args.last() != Some(&package()) {
            return Err(format!("no package {} last", package()));
        }
        let me = std::env::current_exe().unwrap();
        let prepare: Box<dyn FnOnce()> = Box::new(move || std::os::unix::fs::symlink(me, binary).unwrap());
        return Ok(Work { prepare: vec![prepare], ..Work::default() });
    }
    if value(args, "-run").as_deref() == Some("^$") {
        has(args, "-coverpkg=./...")?;
        return Ok(Work::default());
    }
    has(args, "-json")?;
    if args.iter().any(|a| a == "-vet=off") {
        return go_failures(args, dir, reports, copy_fails);
    }
    has(args, "-coverpkg=./...")?;
    let cover = need(args, "-coverprofile")?;
    Ok(Work { copies: vec![("cover.out".into(), cover.into())], stdout: Some("test.json".into()), ..Work::default() })
}

/// `go test -json -vet=off [-overlay <file>] [-run <re>] [-skip <re>]
/// [-failfast] ./.`, the mutator's run or slimfit's shim's: the sample's tests
/// asked run, one of `copy_fails` failing while the source, the overlay's
/// when one is given, holds its text; their events as go 1.27.1 prints them.
fn go_failures(
    args: &[String],
    dir: &Path,
    reports: &Path,
    copy_fails: &BTreeMap<String, String>,
) -> Result<Work, Refusal> {
    let source = dir.join("calc.go");
    let source = match value(args, "-overlay") {
        Some(o) => {
            let overlay: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(o).unwrap()).unwrap();
            PathBuf::from(overlay["Replace"][source.to_str().unwrap()].as_str().ok_or("the overlay has no calc.go")?)
        }
        None => source,
    };
    let code = std::fs::read_to_string(source).unwrap();
    let names = |flag: &str| -> Result<Option<Vec<String>>, Refusal> {
        let Some(re) = value(args, flag) else { return Ok(None) };
        let names =
            re.strip_prefix("^(").and_then(|r| r.strip_suffix(")$")).ok_or(format!("{flag} {re}: not names"))?;
        Ok(Some(names.split('|').map(String::from).collect()))
    };
    let (asked, skipped) = (names("-run")?, names("-skip")?.unwrap_or_default());
    let mut exit = 0;
    for (package, test) in go_tests(reports) {
        if asked.as_ref().is_some_and(|a| !a.contains(&test)) || skipped.contains(&test) {
            continue;
        }
        let fails = State::fails(copy_fails, &test, &code);
        for action in ["run", if fails { "fail" } else { "pass" }] {
            println!("{}", serde_json::json!({"Action": action, "Package": package, "Test": test}));
        }
        if fails {
            exit = 1;
            if args.iter().any(|a| a == "-failfast") {
                break;
            }
        }
    }
    Ok(Work { exit, ..Work::default() })
}

/// The Go preset's mutator. With `own_outcomes`, each mutant's is that of
/// its tests, every one run by the `go` on PATH through an overlay.
fn go_mutants(args: &[String], dir: &Path, reports: &Path, own_outcomes: bool) -> Result<Work, Refusal> {
    let mut work = mutator(args, dir, reports, GO_MUTANTS_OUTCOMES)?;
    if let Some(kept) = work.named.as_mut().filter(|_| own_outcomes && work.stdout.is_none()) {
        let out = PathBuf::from(need(args, "--output")?).with_file_name("standin-go-mutants");
        kept.phases = Some(out.join("phases"));
        let (dir, kept) = (dir.to_path_buf(), kept.clone());
        work.prepare.push(Box::new(move || {
            std::fs::create_dir_all(&out).unwrap();
            let (mutated, overlay, source) = (out.join("0.go"), out.join("0.json"), dir.join("calc.go"));
            let replace = serde_json::json!({"Replace": {source.to_str().unwrap(): mutated}});
            std::fs::write(&overlay, replace.to_string()).unwrap();
            swapped(&std::fs::read_to_string(&source).unwrap(), &kept, |text| {
                std::fs::write(&mutated, text).unwrap();
                let mut go = std::process::Command::new("go");
                go.args(["test", "-overlay"]).arg(&overlay).args(["-count=1", "-vet=off", "-failfast", "./."]);
                !go.current_dir(&dir).stdout(std::io::stderr()).status().unwrap().success()
            });
        }));
    }
    Ok(work)
}

/// Writes to `kept.phases` the outcome of each mutant `kept` keeps: whether
/// `caught`, given `own` with the mutant's text in place.
fn swapped(own: &str, kept: &Kept, caught: impl Fn(&str) -> bool) {
    let mut phases = String::new();
    for m in kept.list.iter().filter(|m| kept.keeps(m)) {
        let (name, put) = (m["name"].as_str().unwrap(), m["replacement"].as_str().unwrap());
        let at = |k: &str| m["span"]["start"][k].as_u64().unwrap() as usize - 1;
        let old = name.split_once(": replace ").and_then(|(_, n)| n.split_once(" with ")).unwrap().0;
        let mut lines: Vec<String> = own.lines().map(String::from).collect();
        lines[at("line")].replace_range(at("column")..at("column") + old.len(), put);
        let caught = caught(&(lines.join("\n") + "\n"));
        phases += &format!("{} {name}\n", if caught { "CaughtMutant" } else { "MissedMutant" });
    }
    std::fs::write(kept.phases.as_ref().unwrap(), phases).unwrap();
}

/// The (package, name) of each test of the sample's real per-test report.
fn go_tests(reports: &Path) -> Vec<(String, String)> {
    let reach = std::fs::read_to_string(reports.join(REACH)).unwrap();
    let tests = reach.lines().filter_map(|l| l.strip_prefix("test ")?.split_once('\t'));
    tests.map(|(p, n)| (p.to_string(), n.to_string())).collect()
}

/// A Go test binary: `-test.list <regexp>` lists the sample's tests;
/// `-test.run ^<name>$ -test.coverprofile=<file>` writes, as that test's
/// profile, the real per-test report's blocks for it.
fn go_test_binary(args: &[String], reports: &Path) -> Result<Work, Refusal> {
    if value(args, "-test.list").is_some() {
        go_tests(reports).iter().for_each(|(_, t)| println!("{t}"));
        return Ok(Work::default());
    }
    let reach = std::fs::read_to_string(reports.join(REACH)).unwrap();
    let run = need(args, "-test.run")?;
    let name =
        run.strip_prefix('^').and_then(|r| r.strip_suffix('$')).ok_or(format!("-test.run {run}: not one test"))?;
    let profile = need(args, "-test.coverprofile")?;
    let section: String = reach
        .lines()
        .skip_while(|l| l.strip_prefix("test ").and_then(|t| t.split_once('\t')).map(|(_, n)| n) != Some(name))
        .skip(1)
        .take_while(|l| !l.starts_with("test "))
        .map(|l| format!("{l}\n"))
        .collect();
    Ok(Work { files: vec![(profile.into(), format!("mode: set\n{section}"))], ..Work::default() })
}

/// `go build -o go-mutants .` in the directory the Go preset writes its
/// mutator to, with no workspace or flags of the repo's: this stand-in,
/// under the mutator's name.
fn go_build(args: &[String]) -> Result<Work, Refusal> {
    let out = need(args, "-o")?;
    if out != "go-mutants" || args.last().map(String::as_str) != Some(".") {
        return Err(format!("go build: only `-o go-mutants .` stands in, not {args:?}"));
    }
    if std::env::var("GOWORK").as_deref() != Ok("off") || std::env::var("GOFLAGS").as_deref() != Ok("") {
        return Err("go build: the mutator builds with GOWORK=off and no GOFLAGS".into());
    }
    let here = std::env::current_dir().unwrap();
    for f in ["main.go", "go.mod"] {
        if !here.join(f).is_file() {
            return Err(format!("go build: no {f}"));
        }
    }
    Ok(Work { prepare: vec![built(here.join(out))], ..Work::default() })
}

/// Puts this stand-in where a mutator's build writes the mutator.
fn built(binary: PathBuf) -> Box<dyn FnOnce()> {
    let me = std::env::current_exe().unwrap();
    Box::new(move || {
        let _ = std::fs::remove_file(&binary);
        std::os::unix::fs::symlink(me, binary).unwrap();
    })
}

/// `swiftc -swift-version <the pinned one> -o swift-mutants main.swift` in
/// the directory the Swift preset writes its mutator to: this stand-in,
/// under the mutator's name.
fn swiftc(args: &[String]) -> Result<Work, Refusal> {
    let want = ["-swift-version", SWIFT_MUTANTS_SWIFT, "-o", "swift-mutants", "main.swift"];
    if args != want {
        return Err(format!("swiftc: only {want:?} stands in, not {args:?}"));
    }
    let here = std::env::current_dir().unwrap();
    if !here.join("main.swift").is_file() {
        return Err("swiftc: no main.swift".into());
    }
    Ok(Work { prepare: vec![built(here.join("swift-mutants"))], ..Work::default() })
}

/// The Go or Swift preset's mutator, given cargo-mutants' flags: lists the
/// real list's mutants the diff touches, or writes the real `outcomes` of
/// those `-F` names to `--output`, keeping beside it the plan
/// `$SLIMFIT_SELECT` names.
fn mutator(args: &[String], dir: &Path, reports: &Path, outcomes: &str) -> Result<Work, Refusal> {
    let output = PathBuf::from(need(args, "--output")?);
    let diff = need(args, "--in-diff")?;
    let text = std::fs::read_to_string(&diff).map_err(|e| format!("--in-diff {diff}: {e}"))?;
    let list = std::fs::read_to_string(reports.join("mutants.list.json")).unwrap();
    let list = serde_json::from_str(&list).unwrap();
    let kept = Kept { names: names(args)?, lines: Some(in_diff(&text, dir)?), list, phases: None, own_outcomes: false };
    if args.iter().any(|a| a == "--list") {
        has(args, "--json")?;
        return Ok(Work { stdout: Some("mutants.list.json".into()), named: Some(kept), ..Work::default() });
    }
    let mut files = Vec::new();
    if let Some(plan) = std::env::var_os("SLIMFIT_SELECT") {
        let text = std::fs::read_to_string(&plan).map_err(|e| format!("SLIMFIT_SELECT: {e}"))?;
        files.push((output.with_file_name("standin-plan.json"), text));
    }
    Ok(Work { copies: vec![(outcomes.into(), output)], named: Some(kept), files, ..Work::default() })
}

/// `swift test`: XCTest's xunit at the path given, swift-testing's beside
/// it, and the build a coverage export reads: a test bundle for each test
/// target (a directory of `Tests`) and the one profile of them all, under
/// `.build/debug`, a symlink as SwiftPM makes it.
/// `swift build --build-tests` (the build) writes nothing.
/// `swift package describe --type text`: each target's name, then its type.
fn swift(sub: &str, args: &[String], dir: &Path) -> Result<Work, Refusal> {
    if sub == "build" {
        has(args, "--build-tests")?;
        return Ok(Work::default());
    }
    let targets = std::fs::read_dir(dir.join("Tests")).unwrap();
    let mut targets: Vec<String> = targets.map(|t| t.unwrap().file_name().into_string().unwrap()).collect();
    targets.sort();
    if args == ["package", "describe", "--type", "text"] {
        println!("Name: Standin\nTargets:");
        targets.iter().for_each(|t| println!("    Name: {t}\n    Type: test\n    C99name: {t}\n"));
        println!("    Name: Lib\n    Type: library");
        return Ok(Work::default());
    }
    sub_is(sub, "test")?;
    has(args, "--enable-code-coverage")?;
    has(args, "--parallel")?;
    let xunit = PathBuf::from(need(args, "--xunit-output")?);
    let testing = xunit.with_file_name(format!("{}-swift-testing.xml", xunit.file_stem().unwrap().to_string_lossy()));
    let build = dir.join(".build");
    let prepare: Box<dyn FnOnce()> = Box::new(move || {
        let real = build.join("arm64-apple-macosx/debug");
        for target in targets {
            empty(real.join(format!("{target}.xctest/Contents/MacOS/{target}")))();
        }
        std::fs::create_dir_all(real.join("codecov")).unwrap();
        std::fs::write(real.join("codecov/default.profdata"), "").unwrap();
        let link = build.join("debug");
        if !link.exists() {
            std::os::unix::fs::symlink("arm64-apple-macosx/debug", link).unwrap();
        }
    });
    Ok(Work {
        copies: vec![("xunit.xml".into(), xunit), ("xunit-swift-testing.xml".into(), testing)],
        prepare: vec![prepare],
        ..Work::default()
    })
}

/// What SwiftPM runs Swift Testing's tests with, in its toolchain's `libexec`,
/// and the real list of a sample's tests, under its `reports`.
const SWIFT_HELPER: &str = "swiftpm-testing-helper";
const SWIFT_TESTS: &str = "swift-tests.txt";

/// `swiftpm-testing-helper --test-bundle-path <binary> <--list-tests | --filter
/// <regex>> --testing-library swift-testing <binary>`: the tests' list, or the
/// one test whose id the regex names, anchored: the sample's `burns()` spends
/// 0.6 s of CPU, every other only waits. No test named, exit 69, as the real one.
fn swift_helper(args: &[String], dir: &Path) -> Result<Work, Refusal> {
    let binary = need(args, "--test-bundle-path")?;
    if !dir.join(&binary).is_file() || args.last() != Some(&binary) {
        return Err(format!("Failed to open test bundle at path {binary}"));
    }
    if need(args, "--testing-library")? != "swift-testing" {
        return Err("only swift-testing stands in".into());
    }
    if args.iter().any(|a| a == "--list-tests") {
        return Ok(Work { stdout: Some(SWIFT_TESTS.into()), ..Work::default() });
    }
    match need(args, "--filter")?.as_str() {
        "^$" => return Ok(Work { exit: 69, ..Work::default() }),
        "^WaitsTests\\.WaitsTests/burns\\(\\)/" => {
            let spent = || {
                // SAFETY: an all-zero rusage is valid, and getrusage only writes it.
                let mut u: libc::rusage = unsafe { std::mem::zeroed() };
                // SAFETY: `u` is a valid rusage for the call to write.
                unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
                let secs = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
                secs(u.ru_utime) + secs(u.ru_stime)
            };
            while spent() < 0.6 {}
        }
        _ => std::thread::sleep(std::time::Duration::from_millis(20)),
    }
    Ok(Work::default())
}

/// `xcrun llvm-cov export -format=lcov -instr-profile=<p> <binary> [-object
/// <binary>]...`: the LCOV on stdout, when the profile and each binary exist.
/// `xcrun xcresulttool get test-results tests --compact --path <bundle>`:
/// the tests' JSON on stdout, when the result bundle exists.
/// `xcrun -f swift`: the path of a toolchain's `swift` beside the state, with
/// the helper that runs Swift Testing's tests where `reports` holds their
/// list. `xcrun --show-sdk-platform-path`: a path.
/// `xcrun xctest -XCTest <test> <bundle>`: nothing, when the bundle exists.
fn xcrun(args: &[String], dir: &Path, reports: &Path, home: &Path) -> Result<Work, Refusal> {
    let given: Vec<&str> = args.iter().map(String::as_str).collect();
    match given[..] {
        ["-f", "swift"] => {
            let usr = home.join("toolchain/usr");
            let helper = usr.join("libexec/swift/pm").join(SWIFT_HELPER);
            if reports.join(SWIFT_TESTS).is_file() && !helper.exists() {
                std::fs::create_dir_all(helper.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(std::env::current_exe().unwrap(), helper).unwrap();
            }
            println!("{}", usr.join("bin/swift").display());
            return Ok(Work::default());
        }
        ["--show-sdk-platform-path"] => {
            println!("{}", home.join("platform").display());
            return Ok(Work::default());
        }
        ["xctest", "-XCTest", _, bundle] if Path::new(bundle).is_dir() => return Ok(Work::default()),
        _ => {}
    }
    if args.starts_with(&["xcresulttool", "get", "test-results", "tests"].map(String::from)) {
        has(args, "--compact")?;
        let bundle = need(args, "--path")?;
        if !dir.join(&bundle).exists() {
            return Err(format!("Error: File or directory doesn't exist at path: {bundle}."));
        }
        return Ok(Work { stdout: Some(XCRESULT_TESTS.into()), ..Work::default() });
    }
    if args.first().map(String::as_str) != Some("llvm-cov") || args.get(1).map(String::as_str) != Some("export") {
        return Err("only `xcrun llvm-cov export` and `xcrun xcresulttool get test-results tests` stand in".into());
    }
    has(args, "-format=lcov")?;
    let profile = need(args, "-instr-profile")?;
    let binaries: Vec<&String> = args[2..].iter().filter(|a| !a.starts_with('-')).collect();
    if binaries.is_empty() {
        return Err("no binary".into());
    }
    for p in [&profile].into_iter().chain(binaries) {
        if !dir.join(p).is_file() {
            return Err(format!("{p}: no such file"));
        }
    }
    Ok(Work { stdout: Some("lcov.info".into()), ..Work::default() })
}

/// `xcodegen generate --quiet`: the project `project.yml` names.
fn xcodegen(sub: &str, args: &[String], dir: &Path) -> Result<Work, Refusal> {
    sub_is(sub, "generate")?;
    has(args, "--quiet")?;
    let spec = std::fs::read_to_string(dir.join("project.yml"))
        .map_err(|_| "No project spec found at project.yml".to_string())?;
    let name =
        spec.lines().find_map(|l| l.strip_prefix("name:")).map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Calc");
    Ok(Work { prepare: vec![empty(dir.join(format!("{name}.xcodeproj/project.pbxproj")))], ..Work::default() })
}

/// Writes an empty file at `path`, and the directories it is in.
fn empty(path: PathBuf) -> Box<dyn FnOnce()> {
    Box::new(move || {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    })
}

/// Writes `text` at `path`, and the directories it is in.
fn write_file(path: PathBuf, text: String) -> Box<dyn FnOnce()> {
    Box::new(move || {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    })
}

/// Minimal XML `Info.plist` naming `CFBundleExecutable`.
fn info_plist(exe: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>{exe}</string></dict></plist>\n"
    )
}

/// `xcodebuild -project <p> -scheme <s> -destination <d> -derivedDataPath <dir>
/// -enableCodeCoverage YES ... <action>`: `build-for-testing` builds the
/// project's bundles (each with its `Info.plist` and executable) unless
/// `Products/Debug` is already laid out; `test-without-building
/// -resultBundlePath <bundle>` runs the bundles built, writing the result
/// bundle and the coverage profile.
fn xcodebuild(args: &[String], dir: &Path) -> Result<Work, Refusal> {
    let project = need(args, "-project")?;
    if !dir.join(&project).join("project.pbxproj").is_file() {
        return Err(format!("'{project}' does not exist."));
    }
    need(args, "-scheme")?;
    need(args, "-destination")?;
    if value(args, "-enableCodeCoverage").as_deref() != Some("YES") {
        return Err("no -enableCodeCoverage YES".into());
    }
    if values(args, "-parallel-testing-enabled").len() > 1 {
        return Err("xcodebuild: duplicate -parallel-testing-enabled".into());
    }
    let derived = dir.join(need(args, "-derivedDataPath")?).join("Build");
    let products = derived.join("Products/Debug");
    match args.last().map(String::as_str) {
        Some("build-for-testing") => {
            if products.exists() {
                return Ok(Work::default());
            }
            let prepare = if project == "DemoApp.xcodeproj" {
                vec![
                    write_file(products.join("My App.app/Contents/Info.plist"), info_plist("MyAppExe")),
                    empty(products.join("My App.app/Contents/MacOS/MyAppExe")),
                    empty(products.join("My App.app/Contents/MacOS/MyAppExe.debug.dylib")),
                    write_file(products.join("Core.framework/Resources/Info.plist"), info_plist("CoreExe")),
                    empty(products.join("Core.framework/CoreExe")),
                    write_file(products.join("Core Tests.xctest/Contents/Info.plist"), info_plist("CoreTestsExe")),
                    empty(products.join("Core Tests.xctest/Contents/MacOS/CoreTestsExe")),
                ]
            } else {
                vec![
                    write_file(products.join("CalcTests.xctest/Contents/Info.plist"), info_plist("CalcTests")),
                    empty(products.join("CalcTests.xctest/Contents/MacOS/CalcTests")),
                ]
            };
            Ok(Work { prepare, ..Work::default() })
        }
        Some("test-without-building") => {
            if !products.is_dir() {
                return Err("There are no test bundles available to test.".into());
            }
            let result = dir.join(need(args, "-resultBundlePath")?);
            if result.exists() {
                return Err(format!("Existing file at -resultBundlePath \"{}\"", result.display()));
            }
            let prepare = empty(derived.join("ProfileData/00006050-001A21422604C01C/Coverage.profdata"));
            // The result bundle, a file standing for its directory, is its report.
            Ok(Work { prepare: vec![prepare], files: vec![(result, String::new())], ..Work::default() })
        }
        a => Err(format!("no action {a:?}")),
    }
}

/// `./gradlew <task>...`: each task's report where its plugin writes it.
fn gradlew(args: &[String]) -> Result<Work, Refusal> {
    let mut copies = Vec::new();
    for task in args.iter().filter(|a| !a.starts_with('-')) {
        match task.as_str() {
            "test" => copies.push((
                "junit-com.example.CalcTest.xml".into(),
                PathBuf::from(GRADLE_TEST_RESULTS).join("TEST-com.example.CalcTest.xml"),
            )),
            "koverXmlReport" => copies.push(("kover.xml".into(), KOVER_XML.into())),
            "pitest" => copies.push(("mutations.xml".into(), PITEST_XML.into())),
            "testClasses" => {}
            _ => return Err(format!("Task '{task}' not found in root project")),
        }
    }
    Ok(Work { copies, ..Work::default() })
}

/// `npx vitest run ...` and `npx stryker run ...`.
fn npx(sub: &str, args: &[String]) -> Result<Work, Refusal> {
    let run = args.get(1).map(String::as_str) == Some("run");
    match sub {
        "vitest" if run => {
            has(args, "--coverage.enabled")?;
            if value(args, "--coverage.reporter").as_deref() != Some("lcov") {
                return Err("no --coverage.reporter=lcov".into());
            }
            if value(args, "--reporter").as_deref() != Some("junit") {
                return Err("no --reporter=junit".into());
            }
            let cov = PathBuf::from(need(args, "--coverage.reportsDirectory")?);
            Ok(Work {
                copies: vec![
                    ("junit.xml".into(), need(args, "--outputFile")?.into()),
                    ("lcov.info".into(), cov.join("lcov.info")),
                ],
                ..Work::default()
            })
        }
        "stryker" if run => {
            if value(args, "--reporters").as_deref() != Some("json") {
                return Err("no --reporters json".into());
            }
            Ok(Work { copies: vec![("mutation.json".into(), STRYKER_JSON.into())], ..Work::default() })
        }
        _ => Err(format!("no `{sub} run`")),
    }
}

/// A `moon` call's step: its subcommand, then `coverage`'s own or
/// `test`'s `--build-only` or `--dry-run`.
fn moon_step(args: &[String]) -> String {
    let mut words = args.iter().filter(|a| !a.starts_with('-'));
    let sub = words.next().cloned().unwrap_or_default();
    match sub.as_str() {
        "coverage" => format!("moon coverage {}", words.next().map_or("", String::as_str)),
        "test" if args.iter().any(|a| a == "--build-only") => "moon test --build-only".into(),
        "test" if args.iter().any(|a| a == "--dry-run") => "moon test --dry-run".into(),
        _ => format!("moon {sub}"),
    }
}

/// `moon test --enable-coverage` (`--build-only`: the build, which writes
/// the package's trace under its target's directory; `--dry-run`: the
/// package's `moonc build-package` line, naming its `.core` there; `-v`: the
/// run, its line per test on stdout), with a `--target` moon knows; `moon
/// coverage clean`; and `moon coverage report -f cobertura
/// --absolute-file-paths -o <path> <trace>...`, the Cobertura at its path.
/// Given no trace, the real report reads every target's, and refuses
/// another target's built from an older tree: the stand-in refuses it.
/// `moon test --test-failure-json` is turtles': see [`moon_failures`].
fn moon(step: &str, args: &[String], dir: &Path, copy_fails: &BTreeMap<String, String>) -> Result<Work, Refusal> {
    if step == "moon test" && args.iter().any(|a| a == "--test-failure-json") {
        return moon_failures(args, dir, copy_fails);
    }
    let core = format!("_build/{}/debug/test/calc/calc", value(args, "--target").as_deref().unwrap_or("wasm-gc"));
    match step {
        "moon test --dry-run" => {
            has(args, "--enable-coverage")?;
            let line = format!("moonc build-package ./calc/calc.mbt -o ./{core}.core -pkg example/calc/calc\n");
            Ok(Work { prepare: vec![Box::new(move || print!("{line}"))], ..Work::default() })
        }
        "moon test --build-only" | "moon test" => {
            has(args, "--enable-coverage")?;
            if let Some(t) = value(args, "--target")
                && !["wasm", "wasm-gc", "js", "native", "llvm", "all"].contains(&t.as_str())
            {
                return Err(format!("--target {t}: no such target"));
            }
            if step == "moon test --build-only" {
                let trace = PathBuf::from(format!("{core}.trace.source"));
                let write = move || {
                    std::fs::create_dir_all(trace.parent().unwrap()).unwrap();
                    std::fs::write(&trace, "trace").unwrap();
                };
                return Ok(Work { prepare: vec![Box::new(write)], ..Work::default() });
            }
            has(args, "-v")?;
            let report = match value(args, "--filter").as_deref() {
                Some("adult") if args.iter().any(|a| a == "./calc/calc_test.mbt") => {
                    std::fs::write("_build/adult", "").unwrap();
                    format!("adult/{MOON_TEST}")
                }
                None => MOON_TEST.into(),
                _ => return Err("unknown test selection".into()),
            };
            Ok(Work { stdout: Some(report), ..Work::default() })
        }
        "moon coverage clean" => {
            let _ = std::fs::remove_file("_build/adult");
            Ok(Work::default())
        }
        "moon coverage report" => {
            if value(args, "-f").as_deref() != Some("cobertura") {
                return Err("no -f cobertura".into());
            }
            has(args, "--absolute-file-paths")?;
            let out = need(args, "-o")?;
            let traces: Vec<_> = args.iter().filter(|a| a.ends_with(".trace.source")).collect();
            if traces.is_empty() {
                return Err("no trace given: moon would read every target's".into());
            }
            if let Some(t) = traces.iter().find(|t| !Path::new(t).is_file()) {
                return Err(format!("{t}: no such trace"));
            }
            let report =
                if Path::new("_build/adult").exists() { format!("adult/{COBERTURA}") } else { COBERTURA.into() };
            Ok(Work { copies: vec![(report, out.into())], ..Work::default() })
        }
        step => Err(format!("no stand-in for `{step}`")),
    }
}

/// The directory turtles runs its mutants in, beside its unmutated tests' `baseline`.
const TURTLES_WORKER: &str = "worker-0";

/// `moon test --test-failure-json [-p <package>]...` in a copy of turtles':
/// every test runs, each that fails (in the mutants' copy, those of
/// `copy_fails`, as `<file>::<name>`) is a line of JSON as moon
/// 0.1.20261126 prints it, and any exits 2.
fn moon_failures(args: &[String], dir: &Path, copy_fails: &BTreeMap<String, String>) -> Result<Work, Refusal> {
    let package = "example/calc/calc";
    if let Some(p) = values(args, "-p").iter().find(|p| *p != package) {
        return Err(format!("-p {p}: no such package"));
    }
    let code = std::fs::read_to_string(dir.join("calc/calc.mbt")).map_err(|e| format!("calc/calc.mbt: {e}"))?;
    let failed: Vec<_> =
        copy_fails.keys().filter(|t| dir.ends_with(TURTLES_WORKER) && State::fails(copy_fails, t, &code)).collect();
    for (i, test) in failed.iter().enumerate() {
        let (file, name) = test.split_once("::").ok_or(format!("{test} is not <file>::<name>"))?;
        let index = i.to_string();
        println!(
            "{}",
            serde_json::json!({"package": package, "filename": file, "index": index, "test_name": name, "message": "FAILED"})
        );
    }
    println!("Total tests: 5, passed: {}, failed: {}.", 5 - failed.len(), failed.len());
    Ok(Work { exit: if failed.is_empty() { 0 } else { 2 }, ..Work::default() })
}

/// turtles' runs of the mutants `kept` keeps, as its driver starts them:
/// `moon test --test-failure-json` from PATH, twice with no mutant in one
/// copy of the module under `out`, then on each mutant in another; each
/// one's outcome is written to `kept.phases`.
fn turtles(dir: &Path, out: &Path, kept: &Kept) {
    let source = "calc/calc.mbt";
    let own = std::fs::read_to_string(dir.join(source)).unwrap();
    let fails = |copy: &str, text: &str| {
        let copy = out.join(copy);
        std::fs::create_dir_all(copy.join("calc")).unwrap();
        std::fs::write(copy.join(source), text).unwrap();
        let moon = std::process::Command::new("moon").args(["test", "--test-failure-json"]).current_dir(copy).status();
        !moon.unwrap().success()
    };
    assert!(!fails("baseline", &own) && !fails("baseline", &own), "the unmutated tests fail");
    swapped(&own, kept, |text| fails(TURTLES_WORKER, text));
}

/// What `uv run [--with <req>]... [--no-project] <program> <args>...` runs: the program,
/// named with its script for `python` (`python -`, stdin's, or the
/// script's file name), and the requirements `--with` adds.
fn uv_program(args: &[String]) -> Result<(String, Vec<String>), Refusal> {
    if args.first().map(String::as_str) != Some("run") {
        return Err("only `uv run` stands in".into());
    }
    let (mut with, mut i) = (Vec::new(), 1);
    while let Some(a) = args.get(i).filter(|a| a.starts_with('-')) {
        match a.as_str() {
            "--with" => {
                with.extend(args.get(i + 1).cloned());
                i += 1;
            }
            "--no-project" => {}
            _ => return Err(format!("uv run: no option {a}")),
        }
        i += 1;
    }
    let program = args.get(i).ok_or("uv run: no program")?;
    let script = args.get(i + 1).filter(|_| program == "python");
    let name = |s: &String| Path::new(s).file_name().map_or(s.clone(), |n| n.to_string_lossy().into_owned());
    Ok((script.map_or(program.clone(), |s| format!("python {}", name(s))), with))
}

/// A preset's driver, run by `python <script>` and given cargo-mutants'
/// flags: lists the real list's mutants the diff touches, or writes the
/// outcomes of those `-F` names (its real `outcomes`) to `--output`.
fn driver(args: &[String], dir: &Path, reports: &Path, outcomes: &str) -> Result<Work, Refusal> {
    if !Path::new(&args[0]).is_file() {
        return Err(format!("python: can't open file {:?}", args[0]));
    }
    let output = PathBuf::from(need(args, "--output")?);
    let diff = need(args, "--in-diff")?;
    let text = std::fs::read_to_string(&diff).map_err(|e| format!("--in-diff {diff}: {e}"))?;
    let list = std::fs::read_to_string(reports.join("mutants.list.json")).unwrap();
    let list = serde_json::from_str(&list).unwrap();
    let kept = Kept { names: names(args)?, lines: Some(in_diff(&text, dir)?), list, phases: None, own_outcomes: false };
    if args.iter().any(|a| a == "--list") {
        has(args, "--json")?;
        return Ok(Work { stdout: Some("mutants.list.json".into()), named: Some(kept), ..Work::default() });
    }
    Ok(Work { copies: vec![(outcomes.into(), output)], named: Some(kept), ..Work::default() })
}

/// `uv run` of the Python preset's commands: `true` (the build); pytest
/// with pytest-cov, writing the JUnit report and the LCOV where their
/// flags say (coverage.py's data file where `COVERAGE_FILE` says, test
/// contexts on); `python -` reading that data file, which prints what each
/// test ran; and the mutmut driver (the Python preset's) or the turtles
/// driver (the MoonBit preset's, `--no-project`), each a [`driver`]; with
/// `own_outcomes`, the turtles driver's picks run ([`turtles`]).
fn uv(args: &[String], dir: &Path, reports: &Path, own_outcomes: bool) -> Result<Work, Refusal> {
    let (program, with) = uv_program(args)?;
    let after = |p: &str| args.iter().position(|a| a == p).map_or(&[][..], |i| &args[i + 1..]);
    match program.as_str() {
        "true" => Ok(Work::default()),
        "pytest" => {
            if !with.iter().any(|w| w == "pytest-cov") || std::env::var_os("COVERAGE_FILE").is_none() {
                return Err("pytest: no pytest-cov, or no COVERAGE_FILE".into());
            }
            let args = after("pytest");
            if value(args, "--cov-context").as_deref() != Some("test") {
                return Err("pytest: no --cov-context=test".into());
            }
            let lcov = need(args, "--cov-report")?;
            let lcov = lcov.strip_prefix("lcov:").ok_or(format!("pytest: --cov-report={lcov} is not lcov"))?;
            let junit = need(args, "--junitxml")?;
            Ok(Work {
                copies: vec![("junit.xml".into(), junit.into()), ("lcov.info".into(), lcov.into())],
                ..Work::default()
            })
        }
        "python -" => {
            let data = after("python").get(1).ok_or("python -: no coverage data file")?;
            if Some(data.as_str()) != std::env::var("COVERAGE_FILE").ok().as_deref() {
                return Err(format!("python -: {data} is not COVERAGE_FILE"));
            }
            Ok(Work { stdout: Some(REACH.into()), ..Work::default() })
        }
        "python python-mutants.py" => {
            if with != [MUTMUT] {
                return Err(format!("the mutmut driver: --with {with:?}, not {MUTMUT}"));
            }
            driver(after("python"), dir, reports, MUTMUT_OUTCOMES)
        }
        "python moonbit-mutants.py" => {
            let args = after("python");
            if !with.is_empty() || value(args, "--turtles").as_deref() != Some(TURTLES) {
                return Err(format!("the turtles driver: --with {with:?}, not --turtles {TURTLES}"));
            }
            let mut work = driver(args, dir, reports, TURTLES_OUTCOMES)?;
            if let Some(kept) = work.named.as_mut().filter(|_| own_outcomes && work.stdout.is_none()) {
                let out = PathBuf::from(need(args, "--output")?).with_file_name("standin-turtles");
                kept.phases = Some(out.join("phases"));
                let (dir, kept) = (dir.to_path_buf(), kept.clone());
                work.prepare.push(Box::new(move || turtles(&dir, &out, &kept)));
            }
            Ok(work)
        }
        p => Err(format!("uv run: no stand-in for {p}")),
    }
}
