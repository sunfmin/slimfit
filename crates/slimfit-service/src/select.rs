//! Which tests each mutant runs (ADR 0007). A test that never runs the
//! mutated function cannot fail on it, so each mutant runs only the tests
//! the test run saw run its function (`Reach`), each under a timeout from
//! its own duration; a mutant whose function no test runs runs none, and is
//! missed once it builds.
//!
//! cargo-mutants runs one test command for every mutant, so the choice is
//! made where that command lands: slimfit puts itself first on PATH as
//! `cargo-nextest` (the shim). For each `cargo nextest run` cargo-mutants
//! makes, the shim finds the mutant by comparing the build directory with
//! the suite's own files (the first line that differs), takes the tests of
//! the functions around that line from the plan slimfit wrote, and runs the
//! real nextest on only those. Whatever it cannot tell (no file differs, a
//! line in no listed function, a function no profile names) runs every
//! test: never fewer tests than a mutant may need. When they fail, it asks
//! which of them fail again on it, and pass there with no mutant
//! ([`unmutated`]): only those catch it. A MoonBit or a Go mutant's tests
//! are asked the same ([`moon`], [`go`]). Each shim bounds the memory of the
//! tests it runs ([`memory`]).

pub mod go;
pub mod memory;
pub mod moon;
mod unmutated;

use crate::formats::JunitCase;
use crate::model::{Reach, TestCase};
use crate::tools::{NEXTEST_JUNIT, NEXTEST_STORE};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use unmutated::{Code, Known, Ran, Test, Tests, Verdict};

/// The environment variable naming the plan the shim reads.
pub const PLAN_ENV: &str = "SLIMFIT_SELECT";
/// The environment variable naming the real `cargo-nextest`.
pub const NEXTEST_ENV: &str = "SLIMFIT_NEXTEST";
/// The name the shim answers to.
pub const SHIM: &str = "cargo-nextest";

/// A test's timeout on a mutant: this many seconds, plus `TIMEOUT_FACTOR`
/// times its duration in the test run. A test the timeout ends fails: the
/// mutant is caught.
pub const TIMEOUT_FLOOR: f64 = 5.0;
pub const TIMEOUT_FACTOR: f64 = 5.0;
/// The timeout, in seconds, of a test whose duration is not known.
const TIMEOUT_UNKNOWN: u64 = 300;

/// nextest's exit when tests ran and some failed.
const TESTS_FAILED: i32 = 100;
/// What nextest's JUnit report puts before a setup script's name, as the
/// class of a case that is no test.
const SETUP_SCRIPT: &str = "@setup-script:";

/// The cargo configuration of a mutant's test run, beside the plan.
const CARGO_CONFIG: &str = "cargo.toml";

/// Before the tests that killed a mutant, a JSON array (empty: none did, or
/// none is named), on the last line a shim prints of it: in a Rust mutant's
/// own log.
const KILLED_BY: &str = "slimfit: killed by: ";

/// What the shim found of the tests, beside the plan.
const UNMUTATED: &str = "unmutated.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The suite's root: the unmutated files a build directory is compared with.
    pub root: PathBuf,
    /// The files its mutants are in, relative to `root`.
    #[serde(default)]
    pub files: Vec<String>,
    pub tests: Vec<PlanTest>,
    pub functions: Vec<PlanFunction>,
    /// A sample's stop, when the run holds more mutants than it wants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Budget>,
}

/// A run of a sample's draw and its replacements, all at once (ADR 0011):
/// the sample is the first `viable` of the draw that build, so a mutant
/// is not built once that many of those drawn before it have built.
/// cargo-mutants runs them in its own order, not the draw's, so one
/// drawn later may build before the draw is known to need it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub viable: usize,
    /// The ranks known to build before this run (another suite's run).
    pub known: Vec<usize>,
    pub mutants: Vec<PlanMutant>,
}

/// A drawn mutant, by its rank in the draw, and the text a build directory
/// holds with it applied: the lines its diff puts in, from line `start` of
/// `file`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanMutant {
    pub rank: usize,
    pub file: String,
    pub start: u32,
    pub text: Vec<String>,
}

/// The drawn mutants of a listing (`--list --json`), each with the lines
/// its diff puts in; `rank` gives a name's rank in the draw, `None` if not drawn.
pub fn drawn(listed: &str, rank: impl Fn(&str) -> Option<usize>) -> Result<Vec<PlanMutant>> {
    let listed: serde_json::Value = serde_json::from_str(listed).context("cargo mutants --list --json")?;
    let mutant = |m: &serde_json::Value| {
        let rank = rank(m["name"].as_str()?)?;
        let mut lines = m["diff"].as_str()?.lines().skip_while(|l| !l.starts_with("@@ "));
        let header = lines.next()?;
        let mut at: u32 = header.split(" +").nth(1)?.split([',', ' ']).next()?.parse().ok()?;
        // The new side's changed lines, from the first: context before them counts.
        let mut lines = lines.filter(|l| !l.starts_with('-')).peekable();
        while lines.next_if(|l| !l.starts_with('+')).is_some() {
            at += 1;
        }
        let text = lines.map_while(|l| l.strip_prefix('+')).map(String::from).collect();
        Some(PlanMutant { rank, file: m["file"].as_str()?.into(), start: at, text })
    };
    Ok(listed.as_array().into_iter().flatten().filter_map(mutant).collect())
}

impl Budget {
    /// The drawn mutant applied in build directory `dir`, if one is.
    fn applied(&self, dir: &Path) -> Option<usize> {
        self.mutants
            .iter()
            .find(|m| {
                let Ok(text) = std::fs::read_to_string(dir.join(&m.file)) else { return false };
                let at = text.lines().skip(m.start as usize - 1);
                at.take(m.text.len()).eq(m.text.iter().map(String::as_str))
            })
            .map(|m| m.rank)
    }

    /// Whether a mutant of `rank` need not build, `built` the ranks known
    /// to have built: the draw before it already holds enough that build.
    fn spent(&self, rank: usize, built: impl Iterator<Item = usize>) -> bool {
        let before: BTreeSet<usize> = built.chain(self.known.iter().copied()).filter(|r| *r < rank).collect();
        before.len() >= self.viable
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanTest {
    pub binary: String,
    pub name: String,
    /// Seconds.
    pub timeout: u64,
}

/// A function some mutant is in, as cargo-mutants lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanFunction {
    /// Relative to the suite's root.
    pub file: String,
    pub start: u32,
    pub end: u32,
    /// The tests that ran it, by index into `tests`; `None`: unknown, every
    /// test runs.
    pub tests: Option<Vec<u32>>,
}

/// The plan for the mutants cargo-mutants lists (`--list --json`): each
/// listed function's tests are those that ran a function the coverage
/// report starts within its lines (closures and nested functions
/// included). `repo_path` maps a listed file, each `x/..` in it folded away,
/// to its path in the repository.
pub fn plan(
    root: &Path,
    listed: &str,
    repo_path: impl Fn(&str) -> String,
    reach: &Reach,
    tests: &[TestCase],
) -> Result<Plan> {
    let listed: serde_json::Value = serde_json::from_str(listed).context("cargo mutants --list --json")?;
    let seconds = |id: &str| tests.iter().find(|t| t.id == id).map(|t| t.seconds);
    let longest = tests.iter().map(|t| t.seconds).fold(0.0, f64::max);
    let plan_tests = reach
        .tests
        .iter()
        .map(|t| PlanTest {
            binary: t.binary.clone(),
            name: t.name.clone(),
            timeout: (TIMEOUT_FLOOR + TIMEOUT_FACTOR * seconds(&t.id()).unwrap_or(longest)).ceil() as u64,
        })
        .collect();
    let mut functions: Vec<PlanFunction> = Vec::new();
    for m in listed.as_array().into_iter().flatten() {
        let (Some(file), span) = (m["file"].as_str(), &m["function"]["span"]) else { continue };
        let line = |at: &str| span[at]["line"].as_u64().map(|l| l as u32);
        let (Some(start), Some(end)) = (line("start"), line("end")) else { continue };
        let file = crate::workspace::normal(file);
        if functions.iter().any(|f| f.file == file && f.start == start && f.end == end) {
            continue;
        }
        let source = std::fs::read_to_string(root.join(&file)).unwrap_or_default();
        let tests = match reach.functions.get(&repo_path(&file)) {
            _ if crate::rust_source::is_const(&source, start, end) => None,
            Some(f) => {
                let ran: Vec<&Vec<u32>> = f.range(start..=end).map(|(_, t)| t).collect();
                (!ran.is_empty())
                    .then(|| ran.into_iter().flatten().copied().collect::<BTreeSet<u32>>().into_iter().collect())
            }
            None if reach.functions.is_empty() => ran_lines(reach, &repo_path(&file), start..=end),
            None => None,
        };
        functions.push(PlanFunction { file, start, end, tests });
    }
    Ok(Plan { root: root.into(), files: Vec::new(), tests: plan_tests, functions, budget: None })
}

/// The tests that ran a line of `file` in `lines`, from the lines each test
/// ran: where the coverage report names no function at all (Go's). `None`, every
/// test, when that is not recorded, or when a test's profile could not be
/// read. A test that ran no source line is known to run none of `lines`.
fn ran_lines(reach: &Reach, file: &str, lines: std::ops::RangeInclusive<u32>) -> Option<Vec<u32>> {
    let each = reach.lines.as_ref()?;
    if !reach.unreadable.is_empty() {
        return None;
    }
    let ran = |l: &std::collections::BTreeMap<String, Vec<u32>>| {
        l.get(file).is_some_and(|ls| ls.iter().any(|n| lines.contains(n)))
    };
    Some((0..each.len() as u32).filter(|i| ran(&each[*i as usize])).collect())
}

/// The mutant applied in a build directory: the file it is in, the first
/// line it changes, and that file's text without it and with it.
struct Applied<'a> {
    file: &'a str,
    line: u32,
    own: String,
    mutated: String,
}

/// The mutant applied in build directory `dir`, if a file there differs
/// from the suite's own.
fn applied<'a>(plan: &'a Plan, dir: &Path) -> Option<Applied<'a>> {
    plan.files.iter().find_map(|file| {
        let mutated = std::fs::read_to_string(dir.join(file)).ok()?;
        let own = std::fs::read_to_string(plan.root.join(file)).ok()?;
        Some(Applied { file, line: first_difference(&own, &mutated)?, own, mutated })
    })
}

/// The tests to run on the mutant applied, and why: `None` runs every test.
fn choose(plan: &Plan, applied: Option<&Applied>) -> (Option<BTreeSet<u32>>, String) {
    let Some(Applied { file, line, .. }) = applied else {
        return (None, "no file differs from the suite's own: every test runs".into());
    };
    let around: Vec<&PlanFunction> =
        plan.functions.iter().filter(|f| f.file == *file && f.start <= *line && *line <= f.end).collect();
    if around.is_empty() {
        return (None, format!("{file}:{line} is in no function cargo-mutants listed: every test runs"));
    }
    if around.iter().any(|f| f.tests.is_none()) {
        return (None, format!("{file}:{line}: no test profile names its function: every test runs"));
    }
    let chosen: BTreeSet<u32> = around.iter().flat_map(|f| f.tests.iter().flatten().copied()).collect();
    let why = format!("{file}:{line}: {} of {} tests run its function", chosen.len(), plan.tests.len());
    (Some(chosen), why)
}

/// The first line (from 1) where `b` differs from `a`.
fn first_difference(a: &str, b: &str) -> Option<u32> {
    if a == b {
        return None;
    }
    let (mut x, mut y) = (a.lines(), b.lines());
    let mut n = 1;
    loop {
        match (x.next(), y.next()) {
            (Some(p), Some(q)) if p == q => n += 1,
            _ => return Some(n),
        }
    }
}

/// A nextest filterset matching test `name` of `binary` alone.
fn one(binary: &str, name: &str) -> String {
    format!("binary_id(={}) & test(={})", escape(binary), escape(name))
}

/// A nextest filterset matching exactly `tests`.
fn filter<'a>(tests: impl IntoIterator<Item = &'a Test>) -> String {
    tests.into_iter().map(|t| format!("({})", one(&t.binary, &t.name))).collect::<Vec<_>>().join(" | ")
}

/// `args` with their own flags of when a failure stops the run (before
/// `--`; nextest takes one) replaced: none does.
fn whatever_fails(args: &mut Vec<OsString>) {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut number = false;
    let mut kept: Vec<OsString> = args.drain(..end).collect();
    kept.retain(|a| {
        let a = a.to_string_lossy();
        let flag = matches!(&*a, "--no-fail-fast" | "--nff" | "--fail-fast" | "--ff" | "--max-fail");
        !std::mem::replace(&mut number, a == "--max-fail") && !flag && !a.starts_with("--max-fail=")
    });
    kept.push("--no-fail-fast".into());
    args.splice(..0, kept);
}

/// `filter` within the filtersets `args` give before `--` (a suite's
/// `test_args`), which it takes out of them: nextest runs the tests of any
/// one of its `-E`s, so another beside them would add theirs.
fn within(args: &mut Vec<OsString>, filter: String) -> String {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let mut given = Vec::new();
    let mut rest = args.drain(..end).collect::<Vec<_>>().into_iter();
    let mut kept = Vec::new();
    while let Some(a) = rest.next() {
        let a = a.to_string_lossy().into_owned();
        match a.strip_prefix("--filterset=") {
            Some(v) => given.push(v.to_string()),
            None if a == "-E" || a == "--filterset" => given.extend(rest.next().map(|v| v.to_string_lossy().into())),
            None => kept.push(a.into()),
        }
    }
    args.splice(..0, kept);
    if given.is_empty() { filter } else { format!("(({})) & ({filter})", given.join(") | (")) }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace(',', "\\,").replace(')', "\\)")
}

/// nextest configuration giving each test of `chosen` (every test: `None`)
/// its own timeout, after which it is ended and fails; any other test,
/// [`TIMEOUT_UNKNOWN`] (nextest takes the first override that matches).
fn timeouts(plan: &Plan, chosen: Option<&BTreeSet<u32>>) -> String {
    let own = plan.tests.iter().enumerate().filter(|(i, _)| chosen.is_none_or(|c| c.contains(&(*i as u32))));
    own.map(|(_, t)| (one(&t.binary, &t.name), t.timeout))
        .chain([("all()".to_string(), TIMEOUT_UNKNOWN)])
        .map(|(filter, timeout)| {
            format!(
                "[[profile.default.overrides]]\nfilter = {}\nslow-timeout = {{ period = \"{timeout}s\", terminate-after = 1 }}\n\n",
                toml::Value::String(filter)
            )
        })
        .collect()
}

/// Writes, in `shim_dir`, the cargo configuration that gives what a
/// mutant's test run starts (tests, nextest's setup scripts) `wrapper` as
/// its `RUSTC_WRAPPER`, slimfit's own (none: empty), as the test run does.
/// The mutants build through `cargo llvm-cov`'s, which would instrument
/// what a script builds, for a target that may have no profiler runtime.
/// `[env]` reaches what cargo and nextest start, never cargo's own choice
/// of wrapper: the mutants' build stays the test run's, and warm.
pub fn own_wrapper(shim_dir: &Path, wrapper: Option<OsString>) -> Result<()> {
    let wrapper = toml::Value::String(wrapper.unwrap_or_default().to_string_lossy().into());
    let config = format!("[env]\nRUSTC_WRAPPER = {{ value = {wrapper}, force = true }}\n");
    Ok(std::fs::write(shim_dir.join(CARGO_CONFIG), config)?)
}

/// The shim, run by cargo as `cargo-nextest nextest <args>`: a test run
/// (`nextest run`, not `--no-run`) runs only the mutant's tests, and fails
/// only for one that passes with no mutant; anything else goes to the real
/// nextest as it came.
pub fn shim(args: Vec<OsString>) -> ! {
    let args: Vec<OsString> = args.into_iter().skip(1).collect();
    let test_run = args.first().is_some_and(|a| a == "nextest")
        && args.get(1).is_some_and(|a| a == "run")
        && !args.iter().any(|a| a == "--no-run");
    let build = args.first().is_some_and(|a| a == "nextest") && args.iter().any(|a| a == "--no-run");
    if build {
        let (plan, here) = (std::env::var_os(PLAN_ENV).map(PathBuf::from), std::env::current_dir().ok());
        std::process::exit(budgeted(plan, here, || real_or_fail(&args)));
    }
    let tested = test_run.then(|| {
        let plan = PathBuf::from(std::env::var_os(PLAN_ENV).context(format!("{PLAN_ENV} is not set"))?);
        tested(&plan, &std::env::current_dir()?, &args, real_or_fail)
    });
    // Not exec: this process must exit to write its own coverage profile.
    std::process::exit(match tested {
        Some(Ok(code)) => code,
        Some(Err(e)) => {
            eprintln!("slimfit: {e:#}: every test runs");
            real_or_fail(&args)
        }
        None => real_or_fail(&args),
    });
}

/// A build (`--no-run`) in build directory `here`, under the plan at
/// `plan`: not made, and failed, when the plan's budget is spent before the
/// drawn mutant applied; else the `real` one, recording a drawn mutant that
/// built.
fn budgeted(plan: Option<PathBuf>, here: Option<PathBuf>, real: impl FnOnce() -> i32) -> i32 {
    let read = |p: &PathBuf| serde_json::from_str::<Plan>(&std::fs::read_to_string(p).ok()?).ok();
    let budget = plan.as_ref().and_then(|p| Some((p.parent()?.to_path_buf(), read(p)?.budget?)));
    let rank = budget.as_ref().and_then(|(_, b)| b.applied(here.as_ref()?));
    let (Some((dir, budget)), Some(rank)) = (budget, rank) else { return real() };
    if budget.spent(rank, built(&dir)) {
        eprintln!(
            "slimfit: drawn mutant {rank}: {} drawn before it built: not built, and not in the sample",
            budget.viable
        );
        return 1;
    }
    eprintln!("slimfit: drawn mutant {rank}: building");
    let code = real();
    let _ = (code == 0).then(|| std::fs::write(dir.join(format!("built-{rank}")), ""));
    code
}

/// The ranks recorded as built in `dir`.
fn built(dir: &Path) -> impl Iterator<Item = usize> {
    let names = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name());
    names.filter_map(|n| n.to_str()?.strip_prefix("built-")?.parse().ok())
}

fn real_or_fail(args: &[OsString]) -> i32 {
    real(args).unwrap_or_else(|e| {
        eprintln!("slimfit: {e:#}");
        101
    })
}

/// Runs the real nextest with `args`: its exit code, as [`memory::wait`] answers it.
fn real(args: &[OsString]) -> Result<i32> {
    let real =
        std::env::var_os(NEXTEST_ENV).context(format!("{NEXTEST_ENV} is not set: the real {SHIM} is unknown"))?;
    // A run left with no test catches nothing: nextest would fail it.
    let mut cmd = Command::new(&real);
    cmd.args(args).env("NEXTEST_NO_TESTS", "pass");
    #[cfg(unix)]
    let nextest = cmd.spawn();
    #[cfg(windows)]
    let nextest = crate::windows::spawn(cmd);
    memory::wait(&mut nextest.with_context(|| format!("running {}", Path::new(&real).display()))?, None)
}

/// A mutant's test run (`args`) in build directory `dir`, by `nextest`,
/// under the plan at `path`: its exit, as [`unmutated::judge`] answers it
/// of the mutant's tests. No test to run: 0, and nextest is not run. Where
/// no file differs there is no mutant to take out: nextest's own exit.
fn tested(path: &Path, dir: &Path, args: &[OsString], nextest: impl Fn(&[OsString]) -> i32) -> Result<i32> {
    let plan = read_plan(path)?;
    let mutant = applied(&plan, dir);
    let (chosen, why) = choose(&plan, mutant.as_ref());
    eprintln!("slimfit: {why}");
    let config = path.with_file_name(format!("nextest-{}.toml", std::process::id()));
    let junit = format!("[profile.default.junit]\npath = \"{NEXTEST_JUNIT}\"\n\n");
    std::fs::write(&config, junit + &timeouts(&plan, chosen.as_ref()))?;
    let chosen: Option<BTreeSet<Test>> = chosen.map(|c| {
        let tests = c.iter().filter_map(|i| plan.tests.get(*i as usize));
        tests.map(|t| Test { binary: t.binary.clone(), name: t.name.clone() }).collect()
    });
    let run = |tests: Tests| {
        let filter = match (tests, &chosen) {
            (Tests::Only(these), _) => Some(filter(these)),
            (Tests::But(left) | Tests::EveryBut(left), Some(c)) => {
                if c.is_subset(left) {
                    return Ran::default();
                }
                Some(filter(c.difference(left)))
            }
            (Tests::But(left) | Tests::EveryBut(left), None) => {
                (!left.is_empty()).then(|| format!("not ({})", filter(left)))
            }
        };
        let mut args = args.to_vec();
        if !matches!(tests, Tests::But(_)) {
            whatever_fails(&mut args);
        }
        let tool = format!("slimfit:{}", config.display());
        let cargo = path.with_file_name(CARGO_CONFIG);
        let mut extra: Vec<OsString> = vec!["--tool-config-file".into(), tool.into(), "--config".into(), cargo.into()];
        if let Some(f) = filter {
            extra.extend(["-E".into(), within(&mut args, f).into()]);
        }
        let at = args.iter().position(|a| a == "--").unwrap_or(args.len());
        args.splice(at..at, extra);
        for report in reports(dir) {
            let _ = std::fs::remove_file(report);
        }
        let exit = nextest(&args);
        let cases = reports(dir).filter_map(|r| crate::formats::read_junit(&std::fs::read_to_string(r).ok()?).ok());
        ran(exit, cases.flatten().collect())
    };
    let Some(mutant) = mutant else { return Ok(run(Tests::But(&BTreeSet::new())).exit) };
    Ok(judged_in_copy(path, dir, &mutant, |_, tests| Ok(run(tests)))?.0.exit)
}

/// How a nextest run ended, from its exit and its report's `cases`.
fn ran(exit: i32, cases: Vec<JunitCase>) -> Ran {
    let (scripts, tests): (Vec<JunitCase>, Vec<_>) = cases.into_iter().partition(|c| c.class.starts_with(SETUP_SCRIPT));
    let barred = (tests.is_empty() && ![0, TESTS_FAILED, memory::OVER].contains(&exit)).then(|| {
        // nextest stops at the first that fails.
        let script = scripts.iter().find(|s| !s.passed);
        script.map_or(format!("nextest exited {exit}"), |s| format!("nextest's setup script `{}` failed", s.name))
    });
    let (passed, failed): (Vec<JunitCase>, _) = tests.into_iter().partition(|c| c.passed);
    let tests = |cases: Vec<JunitCase>| cases.into_iter().map(|c| Test { binary: c.class, name: c.name }).collect();
    Ran { exit, passed: tests(passed), failed: tests(failed), barred }
}

fn read_plan(path: &Path) -> Result<Plan> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))
}

/// What a mutant's tests come to, as [`unmutated::judge`] answers it:
/// `run` runs the tests asked on the code it names. What the run finds of
/// its tests is answered, and kept beside the plan at `path`.
fn judged(path: &Path, run: impl FnMut(Code, Tests) -> Result<Ran>) -> Result<(Verdict, Known)> {
    let found = path.with_file_name(UNMUTATED);
    let mut known = known(&found);
    let verdict = unmutated::judge(&mut known, run)?;
    for t in known.named() {
        eprintln!("slimfit: fails here with no mutant, so it catches none: {t}");
    }
    std::fs::write(&found, serde_json::to_string_pretty(&known)?)?;
    eprintln!("{KILLED_BY}{}", serde_json::json!(ids(&verdict.killed_by)));
    Ok((verdict, known))
}

fn ids(tests: &BTreeSet<Test>) -> Vec<String> {
    tests.iter().map(Test::id).collect()
}

/// The tests a mutant's `log` says killed it; none where no shim ran.
pub fn killed_by(log: &str) -> Vec<String> {
    let said = log.lines().rev().find_map(|l| l.strip_prefix(KILLED_BY));
    said.and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

/// [`judged`], of `mutant`, applied in build directory `dir`: the code `run`
/// is asked to test is in `dir` by then.
fn judged_in_copy(
    path: &Path,
    dir: &Path,
    mutant: &Applied,
    mut run: impl FnMut(Code, Tests) -> Result<Ran>,
) -> Result<(Verdict, Known)> {
    let at = dir.join(mutant.file);
    let put = |text: &str| std::fs::write(&at, text).with_context(|| format!("writing {}", at.display()));
    judged(path, |code, tests| {
        if code == Code::Mutated {
            return run(code, tests);
        }
        eprintln!("slimfit: {} without the mutant: do the tests that failed on it pass here?", mutant.file);
        put(&mutant.own)?;
        let ran = run(code, tests);
        put(&mutant.mutated)?;
        ran
    })
}

/// A shim, run as `<tool> <args>`, the real tool named by `real_env`:
/// `tested`, given the plan and `args`, answers the exit of a run of a
/// mutant's tests (`tests`); when it cannot, and for any other run, the
/// real tool does.
fn stand_in(
    real_env: &str,
    args: &[OsString],
    tests: bool,
    tested: impl FnOnce(&Path, &[OsString]) -> Result<i32>,
) -> ! {
    // Not exec: this process must exit to write its own coverage profile.
    if tests {
        let plan = std::env::var_os(PLAN_ENV).context(format!("{PLAN_ENV} is not set"));
        match plan.and_then(|plan| tested(Path::new(&plan), args)) {
            Ok(exit) => std::process::exit(exit),
            Err(e) => eprintln!("slimfit: {e:#}: the tool's own verdict stands"),
        }
    }
    let real = real_without_shims(real_env).and_then(|mut c| Ok(c.args(args).status()?.code().unwrap_or(101)));
    std::process::exit(real.unwrap_or_else(|e| {
        eprintln!("slimfit: {e:#}");
        101
    }))
}

/// The real tool `real_env` names, its shim off its PATH: a test may run
/// the tool itself.
fn real_without_shims(real_env: &str) -> Result<Command> {
    let real = std::env::var_os(real_env).context(format!("{real_env} is not set: the real tool is unknown"))?;
    let plan = std::env::var_os(PLAN_ENV).unwrap_or_default();
    let mut tool = Command::new(real);
    tool.env("PATH", without_shims(&std::env::var_os("PATH").unwrap_or_default(), Path::new(&plan))?);
    Ok(tool)
}

/// `path` without the shims' directory, where the `plan` is.
fn without_shims(path: &OsStr, plan: &Path) -> Result<OsString> {
    Ok(std::env::join_paths(std::env::split_paths(path).filter(|d| Some(d.as_path()) != plan.parent()))?)
}

/// nextest's JUnit reports in build directory `dir`, one per profile that ran.
fn reports(dir: &Path) -> impl Iterator<Item = PathBuf> {
    let profiles = std::fs::read_dir(dir.join(NEXTEST_STORE)).into_iter().flatten().flatten();
    profiles.map(|p| p.path().join(NEXTEST_JUNIT)).filter(|r| r.is_file())
}

fn known(path: &Path) -> Known {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The tests the run whose shim is in `shim_dir` found to fail with no
/// mutant: they caught none.
pub fn failing_unmutated(shim_dir: &Path) -> Vec<String> {
    known(&shim_dir.join(UNMUTATED)).named()
}

/// The tests the run whose shim is in `shim_dir` found to fail on a mutant
/// and pass when run again on it.
pub fn failed_once(shim_dir: &Path) -> Vec<String> {
    ids(&known(&shim_dir.join(UNMUTATED)).failed_once)
}

/// What let no test run with no mutant in the run whose shim is in
/// `shim_dir`: its mutants' outcomes say nothing.
pub fn barred(shim_dir: &Path) -> Option<String> {
    known(&shim_dir.join(UNMUTATED)).barred
}

/// The real tool `shim` stands before on `path`, where a suite's commands
/// find their tools, outside `shim_dir`.
pub fn real_tool(shim: &str, path: &[PathBuf], shim_dir: &Path) -> Option<PathBuf> {
    crate::doctor::find(&path.iter().filter(|d| *d != shim_dir).cloned().collect::<Vec<_>>(), shim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ReachTest;

    fn reach() -> Reach {
        let t = |n: &str| ReachTest { binary: "calc".into(), name: n.into(), source: None };
        Reach {
            tests: vec![t("tests::adds"), t("tests::adult"), t("tests::slow")],
            functions: [("sub/src/lib.rs".into(), [(1, vec![0, 2]), (5, vec![]), (11, vec![1]), (12, vec![2])].into())]
                .into(),
            lines: None,
            unreadable: Default::default(),
        }
    }

    /// The real list of the Rust sample's mutants, read into a plan: a
    /// function's tests are those that ran a function starting in its
    /// lines; one no profile names, or a `const fn`, is unknown; each test's
    /// timeout comes from its own duration.
    #[test]
    fn plans_each_listed_functions_tests() {
        let dir = tempfile::tempdir().unwrap();
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust");
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let lib = std::fs::read_to_string(sample.join("src/lib.rs")).unwrap();
        std::fs::write(dir.path().join("src/lib.rs"), lib.replace("pub fn is_adult", "pub const fn is_adult")).unwrap();
        let listed = std::fs::read_to_string(sample.join("reports/mutants.list.json")).unwrap();
        let tests =
            vec![TestCase { id: "calc::tests::slow".into(), seconds: 0.62, passed: true, ..Default::default() }];
        let p = plan(dir.path(), &listed, |f| format!("sub/{f}"), &reach(), &tests).unwrap();
        let got: Vec<(u32, u32, Option<Vec<u32>>)> =
            p.functions.iter().map(|f| (f.start, f.end, f.tests.clone())).collect();
        assert_eq!(
            got,
            [(1, 3, Some(vec![0, 2])), (5, 9, Some(vec![])), (11, 13, None), (15, 17, None), (19, 21, None)]
        );
        assert_eq!(p.tests.iter().map(|t| t.timeout).collect::<Vec<_>>(), [9, 9, 9]);
        let mut unknown = reach();
        unknown.functions.clear();
        let p = plan(dir.path(), &listed, |f| f.into(), &unknown, &tests).unwrap();
        assert!(p.functions.iter().all(|f| f.tests.is_none()), "{p:?}");
    }

    /// Go's coverage names no function: the real list of the Go sample's
    /// mutants gives each function's span, and its tests are those that
    /// ran one of its lines; none ran `Unused`. A test that ran no source
    /// line (one that only reads the tree's files) leaves the others known;
    /// one whose profile could not be read makes every function unknown.
    /// So does a report that names functions, but none of the file.
    #[test]
    fn plans_go_functions_from_the_lines_each_test_ran() {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/go");
        let listed = std::fs::read_to_string(sample.join("reports/mutants.list.json")).unwrap();
        let t = |n: &str| ReachTest { binary: "example.com/calc".into(), name: n.into(), source: None };
        let ran = |l: &[u32]| [("calc.go".to_string(), l.to_vec())].into();
        let mut reach = Reach {
            tests: vec![t("TestAdds"), t("TestAdult"), t("TestSlow")],
            functions: Default::default(),
            lines: Some(vec![ran(&[4]), ran(&[14]), ran(&[4])]),
            unreadable: Default::default(),
        };
        let p = plan(&sample, &listed, |f| f.into(), &reach, &[]).unwrap();
        let got: Vec<(u32, Option<Vec<u32>>)> = p.functions.iter().map(|f| (f.start, f.tests.clone())).collect();
        let want =
            [(3, Some(vec![0, 2])), (7, Some(vec![])), (13, Some(vec![1])), (17, Some(vec![])), (21, Some(vec![]))];
        assert_eq!(got, want);
        let named = Reach { functions: [("other.go".to_string(), Default::default())].into(), ..reach.clone() };
        let p = plan(&sample, &listed, |f| f.into(), &named, &[]).unwrap();
        assert!(p.functions.iter().all(|f| f.tests.is_none()), "{p:?}");
        reach.lines.as_mut().unwrap()[2].clear();
        let p = plan(&sample, &listed, |f| f.into(), &reach, &[]).unwrap();
        let got: Vec<Option<Vec<u32>>> = p.functions.iter().map(|f| f.tests.clone()).collect();
        assert_eq!(got, [Some(vec![0]), Some(vec![]), Some(vec![1]), Some(vec![]), Some(vec![])]);
        reach.unreadable = [2].into();
        let p = plan(&sample, &listed, |f| f.into(), &reach, &[]).unwrap();
        assert!(p.functions.iter().all(|f| f.tests.is_none()), "{p:?}");
    }

    /// The mutant is found at the first line that differs from the suite's
    /// own file; its function's tests run, each under its timeout. A line
    /// in no function, a function of unknown tests, or no difference at
    /// all: every test.
    /// A sample's build is found by the lines its diff puts in (the real
    /// list's), and not made once as many drawn before it as the sample
    /// wants have built, here or in an earlier run.
    #[test]
    fn a_sample_builds_none_once_enough_drawn_before_it_built() {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust");
        let list = std::fs::read_to_string(sample.join("reports/mutants.list.json")).unwrap();
        let names = ["src/lib.rs:12:9: replace >= with < in is_adult", "src/lib.rs:2:5: replace add -> i64 with 1"];
        let mutants = drawn(&list, |n| names.iter().position(|d| *d == n)).unwrap();
        let b = Budget { viable: 2, known: vec![], mutants };
        let build = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(build.path().join("src")).unwrap();
        let own = std::fs::read_to_string(sample.join("src/lib.rs")).unwrap();
        let applied = |from: &str, to: &str| {
            std::fs::write(build.path().join("src/lib.rs"), own.replacen(from, to, 1)).unwrap();
            b.applied(build.path())
        };
        assert_eq!(applied("age >= 18", "age < /* ~ changed by cargo-mutants ~ */ 18"), Some(0));
        assert_eq!(applied("    a + b", "    1 /* ~ changed by cargo-mutants ~ */"), Some(1));
        assert_eq!(applied("    a + b", "    0 /* ~ changed by cargo-mutants ~ */"), None);
        assert!(!b.spent(1, [0, 3].into_iter()));
        assert!(b.spent(4, [0, 3].into_iter()));
        assert!(Budget { known: vec![2], ..b.clone() }.spent(3, [0].into_iter()));
        // The shim's build of drawn mutant 1, of a sample of 1: made by the
        // real nextest and recorded until mutant 0 has built, then refused,
        // failing, without the real one.
        assert_eq!(applied("    a + b", "    1 /* ~ changed by cargo-mutants ~ */"), Some(1));
        let plans = tempfile::tempdir().unwrap();
        let plan = plans.path().join("plan.json");
        let budget = Budget { viable: 1, ..b };
        let p =
            Plan { root: build.path().into(), files: vec![], tests: vec![], functions: vec![], budget: Some(budget) };
        std::fs::write(&plan, serde_json::to_string(&p).unwrap()).unwrap();
        let ran = std::cell::Cell::new(0);
        let build_of = |plan: &Path| {
            budgeted(Some(plan.into()), Some(build.path().into()), || {
                ran.set(ran.get() + 1);
                0
            })
        };
        assert_eq!((build_of(&plan), ran.get()), (0, 1));
        assert!(plans.path().join("built-1").exists());
        std::fs::write(plans.path().join("built-0"), "").unwrap();
        assert_eq!((build_of(&plan), ran.get()), (1, 1));
        assert_eq!((build_of(&plans.path().join("none.json")), ran.get()), (0, 2), "no plan: the real build");
    }

    #[test]
    fn chooses_the_tests_of_the_mutated_function() {
        let (own, build) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let text = "fn a() {\n    1\n}\n\nfn b() {\n    2\n}\n// c\n";
        for d in [&own, &build] {
            std::fs::write(d.path().join("lib.rs"), text).unwrap();
        }
        let f = |start, end, tests: Option<Vec<u32>>| PlanFunction { file: "lib.rs".into(), start, end, tests };
        let t = |b: &str, n: &str| PlanTest { binary: b.into(), name: n.into(), timeout: 7 };
        let plan = Plan {
            root: own.path().into(),
            files: vec!["gone.rs".into(), "lib.rs".into()],
            tests: vec![t("calc", "x"), t("calc::it", "a,b)\\"), t("calc", "z")],
            functions: vec![f(1, 3, Some(vec![0, 1])), f(5, 7, None), f(5, 5, Some(vec![]))],
            budget: None,
        };
        let choose_at = |plan: &Plan, from: &str, to: &str| {
            std::fs::write(build.path().join("lib.rs"), text.replacen(from, to, 1)).unwrap();
            choose(plan, applied(plan, build.path()).as_ref())
        };
        assert_eq!(choose_at(&plan, "", "").0, None);
        let (chosen, why) = choose_at(&plan, "    1", "    0 /* ~ changed by cargo-mutants ~ */");
        assert_eq!((chosen.clone(), why.as_str()), (Some([0, 1].into()), "lib.rs:2: 2 of 3 tests run its function"));
        assert_eq!(
            filter(&[("calc", "x"), ("calc::it", "a,b)\\")].map(|(b, n)| Test { binary: b.into(), name: n.into() })),
            r"(binary_id(=calc) & test(=x)) | (binary_id(=calc::it) & test(=a\,b\)\\))"
        );
        assert_eq!(choose_at(&plan, "    2", "    3").0, None, "a function of unknown tests");
        assert!(choose_at(&plan, "// c", "// d").1.contains("lib.rs:8 is in no function"));
        let gone = PlanFunction { file: "gone.rs".into(), start: 1, end: 9, tests: Some(vec![0]) };
        let plan = Plan { functions: vec![gone, f(5, 7, Some(vec![]))], ..plan };
        assert_eq!(choose(&plan, applied(&plan, build.path()).as_ref()).0, None, "line 8 again");
        assert_eq!(choose_at(&plan, "    2", "    3").0, Some(BTreeSet::new()));

        let config = timeouts(&plan, Some(&[2].into()));
        assert_eq!(
            config,
            "[[profile.default.overrides]]\nfilter = \"binary_id(=calc) & test(=z)\"\n\
             slow-timeout = { period = \"7s\", terminate-after = 1 }\n\n\
             [[profile.default.overrides]]\nfilter = \"all()\"\n\
             slow-timeout = { period = \"300s\", terminate-after = 1 }\n\n"
        );
        // A run's own filtersets (a suite's `test_args`) hold the chosen tests in.
        let mut args: Vec<OsString> =
            ["run", "-E", "a", "--profile", "fast", "--filterset=b", "--", "-E", "c"].map(Into::into).into();
        assert_eq!(within(&mut args, "x".into()), "((a) | (b)) & (x)");
        assert_eq!(args, ["run", "--profile", "fast", "--", "-E", "c"].map(OsString::from));
        assert_eq!(within(&mut args, "x".into()), "x");
        let all: toml::Table = timeouts(&plan, None).parse().unwrap();
        assert_eq!(all["profile"]["default"]["overrides"].as_array().unwrap().len(), 4);
    }

    /// The real report of a failed setup script names no test, and says
    /// what barred them; one that passed is no test either. With no case
    /// read, nextest's exit tells whether tests ran.
    #[test]
    fn a_setup_script_is_no_test() {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports/setup-script.junit.xml");
        let script = || crate::formats::read_junit(&std::fs::read_to_string(&sample).unwrap()).unwrap();
        let of = |exit, cases| {
            let r = ran(exit, cases);
            (r.passed.len(), r.failed.len(), r.barred)
        };
        assert_eq!(of(105, script()), (0, 0, Some("nextest's setup script `workers` failed".into())));
        let mut passed = script();
        passed[0].passed = true;
        passed.push(JunitCase {
            class: "calc".into(),
            name: "t".into(),
            seconds: 0.1,
            passed: false,
            said: String::new(),
        });
        assert_eq!(of(TESTS_FAILED, passed), (0, 1, None));
        assert_eq!(of(104, vec![]).2.as_deref(), Some("nextest exited 104"));
        for exit in [TESTS_FAILED, 0, memory::OVER] {
            assert_eq!(of(exit, vec![]), (0, 0, None), "{exit}");
        }
    }

    /// The shim's test run of a const's mutant, which every test runs, in a
    /// copy where `needs_git` fails whatever the code: the mutant is taken
    /// out to ask, put back for the tests left, and caught by none; the
    /// test is named, and left out of the next mutant's run, which
    /// `asserts` catches. A suite's own flag of failures gives way.
    #[test]
    fn a_test_that_fails_in_the_copy_anyway_catches_no_mutant() {
        let (own, copy, plans) =
            (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let write = |d: &tempfile::TempDir, text: &str| std::fs::write(d.path().join("lib.rs"), text).unwrap();
        write(&own, "const WEEK: u64 = 7 * 86_400;\n");
        let plan = Plan {
            root: own.path().into(),
            files: vec!["lib.rs".into()],
            tests: vec![],
            functions: vec![],
            budget: None,
        };
        let path = plans.path().join("plan.json");
        std::fs::write(&path, serde_json::to_string(&plan).unwrap()).unwrap();
        // nextest, of `needs_git` then `asserts`, which catches a `-`.
        let ran = std::cell::RefCell::new(Vec::new());
        let nextest = |args: &[OsString]| {
            let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
            let filter = args.iter().position(|a| *a == "-E").map_or("", |i| args[i + 1]);
            let code = std::fs::read_to_string(copy.path().join("lib.rs")).unwrap();
            let (mut exit, mut cases) = (0, String::new());
            for test in ["needs_git", "asserts"] {
                let stops = exit != 0 && !args.contains(&"--no-fail-fast");
                if stops || !filter.is_empty() && filter.contains(test) == filter.starts_with("not ") {
                    continue;
                }
                let failed = test == "needs_git" || code.contains("7 - ");
                exit = if failed { 100 } else { exit };
                let failure = if failed { "<failure/>" } else { "" };
                cases += &format!("<testcase classname=\"calc\" name=\"{test}\">{failure}</testcase>");
                ran.borrow_mut().push(format!("{test} {}", code.split_whitespace().nth(5).unwrap()));
            }
            assert!(args.iter().filter(|a| a.contains("fail")).count() == 1, "{args:?}");
            let store = copy.path().join(NEXTEST_STORE).join("default");
            std::fs::create_dir_all(&store).unwrap();
            std::fs::write(store.join(NEXTEST_JUNIT), format!("<testsuites>{cases}</testsuites>")).unwrap();
            exit
        };
        let judged = |mutated: &str| {
            write(&copy, mutated);
            let exit = tested(&path, copy.path(), &["nextest", "run", "--max-fail", "1"].map(OsString::from), nextest);
            assert_eq!(std::fs::read_to_string(copy.path().join("lib.rs")).unwrap(), mutated, "put back");
            (exit.unwrap(), ran.take().join(", "))
        };
        let plus = judged("const WEEK: u64 = 7 + 86_400;\n");
        assert_eq!(plus, (0, "needs_git +, needs_git +, needs_git *, asserts +".into()));
        assert_eq!(failing_unmutated(plans.path()), ["calc::needs_git"]);
        assert_eq!(judged("const WEEK: u64 = 7 - 86_400;\n"), (100, "asserts -, asserts -, asserts *".into()));
        // Of a function's own tests, too, the one left out does not run;
        // with none but it, nextest does not.
        let reached_by = |tests: &[u32]| {
            let test = |name: &str| PlanTest { binary: "calc".into(), name: name.into(), timeout: 7 };
            let function = PlanFunction { file: "lib.rs".into(), start: 1, end: 1, tests: Some(tests.to_vec()) };
            let tests = vec![test("needs_git"), test("asserts")];
            let plan = Plan { tests, functions: vec![function], ..plan.clone() };
            std::fs::write(&path, serde_json::to_string(&plan).unwrap()).unwrap();
            judged("const WEEK: u64 = 7 - 86_400;\n")
        };
        assert_eq!(reached_by(&[0, 1]), (100, "asserts -, asserts -".into()));
        assert_eq!(reached_by(&[0]), (0, String::new()));
    }
}
