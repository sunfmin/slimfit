//! A MoonBit mutant's tests, judged as a Rust one's ([`super::unmutated`]).
//! turtles runs `moon` from PATH: first its tests with no mutant, in a copy
//! of their own, then each mutant's in another. slimfit puts itself first
//! on PATH as `moon` (the shim), so a mutant's `moon test` fails only for a
//! test that passes in the mutant's copy without it. Every other `moon` is
//! the real one's.

use super::unmutated::{Code, Ran, Test, Tests};
use super::{PLAN_ENV, TIMEOUT_FACTOR, TIMEOUT_UNKNOWN, UNMUTATED, applied, judged, known, read_plan};
use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// The name the shim answers to.
pub const SHIM: &str = "moon";
/// The environment variable naming the real `moon`.
pub const MOON_ENV: &str = "SLIMFIT_MOON";

/// moon's exit when every test ran and some failed, each named on a line of
/// `--test-failure-json`. A test program that crashes ends moon with
/// another, naming none, whatever else failed.
const TESTS_FAILED: i32 = 2;
/// The exit of a run ended at its limit, as `timeout` gives it.
const TIMED_OUT: i32 = 124;
/// A run's shortest limit, in seconds: turtles' own.
const LIMIT_FLOOR: f64 = 10.0;
/// The seconds the longest run with no mutant took, beside the plan.
const TOOK: &str = "moon-seconds";

/// How a run of moon ended, and what it printed.
struct Ended {
    exit: i32,
    seconds: f64,
    output: String,
}

/// The shim, run by turtles as `moon <args>`.
pub fn shim(args: Vec<OsString>) -> ! {
    let args: Vec<OsString> = args.into_iter().skip(1).collect();
    let tests = args.first().is_some_and(|a| a == "test") && args.iter().any(|a| a == "--test-failure-json");
    let judged = tests.then(|| {
        let plan = PathBuf::from(std::env::var_os(PLAN_ENV).context(format!("{PLAN_ENV} is not set"))?);
        tested(&plan, &std::env::current_dir()?, &args, |args, limit| ended(real()?.args(args), &plan, limit))
    });
    // Not exec: this process must exit to write its own coverage profile.
    let plain = || Ok(real()?.args(&args).status()?.code().unwrap_or(101));
    let exit = match judged {
        Some(Ok(exit)) => Ok(exit),
        Some(Err(e)) => {
            eprintln!("slimfit: {e:#}: moon's own verdict stands");
            plain()
        }
        None => plain(),
    };
    std::process::exit(exit.unwrap_or_else(|e: anyhow::Error| {
        eprintln!("slimfit: {e:#}");
        101
    }))
}

/// The real moon, the shim off its PATH: a test may run moon itself.
fn real() -> Result<Command> {
    let real = std::env::var_os(MOON_ENV).context(format!("{MOON_ENV} is not set: the real {SHIM} is unknown"))?;
    let shims = std::env::var_os(PLAN_ENV).and_then(|p| Some(Path::new(&p).parent()?.to_path_buf()));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::env::split_paths(&path).filter(|d| Some(d) != shims.as_ref()))?;
    let mut moon = Command::new(real);
    moon.env("PATH", path);
    Ok(moon)
}

/// Runs `moon` to its end, or to `limit` seconds, when it and all it
/// started are killed; its output goes through a file beside `plan`.
fn ended(moon: &mut Command, plan: &Path, limit: Option<f64>) -> Result<Ended> {
    let log = plan.with_file_name(format!("moon-{}.log", std::process::id()));
    let file = std::fs::File::create(&log).with_context(|| format!("writing {}", log.display()))?;
    moon.stdout(file.try_clone()?).stderr(file);
    if limit.is_some() {
        moon.process_group(0);
    }
    let start = Instant::now();
    let mut child = moon.spawn().context("running moon")?;
    let exit = loop {
        if limit.is_none() {
            break child.wait()?;
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if limit.is_some_and(|l| start.elapsed().as_secs_f64() > l) {
            // SAFETY: signals the group `process_group(0)` made of the child, not yet waited for.
            unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
            child.wait()?;
            break std::process::ExitStatus::from_raw(TIMED_OUT << 8);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let output = String::from_utf8_lossy(&std::fs::read(&log)?).into_owned();
    let _ = std::fs::remove_file(&log);
    Ok(Ended { exit: exit.code().unwrap_or(101), seconds: start.elapsed().as_secs_f64(), output })
}

/// A `moon test` of turtles' (`args`) in its copy `dir`, by `moon` under a
/// limit in seconds, with the plan at `path`: its exit. With no mutant
/// applied, moon's own, and its time sets the mutants' limit; on a mutant,
/// as [`super::unmutated::judge`] answers it. Each run has the limit to
/// itself: turtles' own, over them all, would count a mutant it ended
/// killed. turtles reads what is printed for the tests that killed it.
fn tested(
    path: &Path,
    dir: &Path,
    args: &[OsString],
    mut moon: impl FnMut(&[OsString], Option<f64>) -> Result<Ended>,
) -> Result<i32> {
    let plan = read_plan(path)?;
    let took = path.with_file_name(TOOK);
    let longest = std::fs::read_to_string(&took).ok().and_then(|t| t.parse::<f64>().ok());
    let Some(mutant) = applied(&plan, dir) else {
        let ran = moon(args, None)?;
        std::fs::write(&took, longest.unwrap_or(0.0).max(ran.seconds).to_string())?;
        print!("{}", ran.output);
        return Ok(ran.exit);
    };
    let limit = longest.map_or(TIMEOUT_UNKNOWN as f64, |s| (TIMEOUT_FACTOR * s).max(LIMIT_FLOOR));
    let mut said = String::new();
    let exit = judged(path, dir, &mutant, |code, tests| {
        let mut args = args.to_vec();
        match tests {
            // moon stops at no failure: the run that named one ran them all.
            Tests::EveryBut(_) => return Ok(Ran::default()),
            Tests::But(_) => {}
            // moon takes one file's test at a time, but any number of packages.
            Tests::Only(these) => {
                let packages: BTreeSet<&str> = these.iter().map(|t| t.binary.as_str()).collect();
                args.extend(packages.into_iter().flat_map(|p| ["-p".into(), p.into()]));
            }
        }
        let ran = moon(&args, Some(limit))?;
        let named: BTreeSet<Test> =
            if ran.exit == TESTS_FAILED { ran.output.lines().filter_map(failure).collect() } else { BTreeSet::new() };
        if code == Code::Mutated {
            said = ran.output;
        }
        Ok(match tests {
            Tests::Only(these) if ran.exit == 0 || !named.is_empty() => {
                Ran { exit: ran.exit, passed: these - &named, failed: named }
            }
            Tests::But(left) if !named.is_empty() => {
                let failed = &named - left;
                Ran { exit: if failed.is_empty() { 0 } else { ran.exit }, failed, ..Ran::default() }
            }
            _ => Ran { exit: ran.exit, ..Ran::default() },
        })
    })?;
    let failing = known(&path.with_file_name(UNMUTATED)).failing;
    for line in said.lines().filter(|l| failure(l).is_none_or(|t| !failing.contains(&t))) {
        println!("{line}");
    }
    Ok(exit)
}

/// The failed test a line of `--test-failure-json` names, if it names one:
/// in its package, `<file>::<name>`; a doc test, which has no name, by its
/// index in the file.
fn failure(line: &str) -> Option<Test> {
    let line = line.trim();
    let v: serde_json::Value = line.starts_with('{').then(|| serde_json::from_str(line).ok())??;
    let field = |k: &str| v[k].as_str();
    let name = match field("test_name") {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => format!("#{}", field("index")?),
    };
    Some(Test { binary: field("package")?.into(), name: format!("{}::{name}", field("filename")?) })
}

#[cfg(test)]
mod tests {
    use super::super::{Plan, failing_unmutated};
    use super::*;

    const OWN: &str = "a + b\n";

    /// A failure as moon 0.1.20261126 printed it on the MoonBit sample.
    fn line(test: &str) -> String {
        format!(
            r#"{{"package":"example/calc/calc","filename":"calc_test.mbt","index":"0","test_name":"{test}","message":"calc/calc_test.mbt:4:3-4:33@example/calc FAILED: `true` is not false"}}"#
        )
    }

    /// turtles' runs through the shim: its copy, and a moon whose tests fail as `fails` says of
    /// the code there (an exit, the tests named), each run recorded as the code and its `-p`s.
    struct Turtles {
        own: tempfile::TempDir,
        copy: tempfile::TempDir,
        plans: tempfile::TempDir,
    }

    impl Turtles {
        fn new() -> Turtles {
            let dir = || tempfile::tempdir().unwrap();
            let t = Turtles { own: dir(), copy: dir(), plans: dir() };
            std::fs::write(t.own.path().join("calc.mbt"), OWN).unwrap();
            let root = t.own.path().into();
            let plan = Plan { root, files: vec!["calc.mbt".into()], tests: vec![], functions: vec![], budget: None };
            std::fs::write(t.plan(), serde_json::to_string(&plan).unwrap()).unwrap();
            t
        }

        fn plan(&self) -> PathBuf {
            self.plans.path().join("plan.json")
        }

        fn test(&self, code: &str, fails: impl Fn(&str) -> (i32, Vec<&'static str>)) -> (i32, String) {
            let at = self.copy.path().join("calc.mbt");
            std::fs::write(&at, code).unwrap();
            let mut runs = Vec::new();
            let args = ["test", "--test-failure-json"].map(OsString::from);
            let exit = tested(&self.plan(), self.copy.path(), &args, |args, limit| {
                let code = std::fs::read_to_string(&at).unwrap();
                let args: Vec<&str> = args[2..].iter().map(|a| a.to_str().unwrap()).collect();
                let limit = limit.map_or("-".into(), |l| l.to_string());
                runs.push([&[code.trim(), &limit], &args[..]].concat().join(" "));
                let (exit, named) = fails(code.trim());
                let output = named.into_iter().map(|t| line(t) + "\n").collect();
                Ok(Ended { exit, seconds: 4.0, output })
            });
            assert_eq!(std::fs::read_to_string(&at).unwrap(), code, "put back");
            (exit.unwrap(), runs.join(", "))
        }
    }

    /// A test that fails in the mutants' copy whatever the code kills none
    /// and is named; one that passes there without the mutant kills it, and
    /// is asked once. The run with no mutant sets the limit of each run.
    #[test]
    fn a_moon_test_that_fails_unmutated_kills_no_mutant() {
        let t = Turtles::new();
        assert_eq!(t.test(OWN, |_| (0, vec![])), (0, "a + b -".into()));
        let fails = |code: &str| (2, if code == "a - b" { vec!["bound", "adds"] } else { vec!["bound"] });
        let asked = "a + b 20 -p example/calc/calc";
        assert_eq!(t.test("a * b\n", fails), (0, format!("a * b 20, {asked}")));
        assert_eq!(failing_unmutated(t.plans.path()), ["example/calc/calc::calc_test.mbt::bound"]);
        assert_eq!(t.test("a / b\n", fails), (0, "a / b 20".into()));
        assert_eq!(t.test("a - b\n", fails), (2, format!("a - b 20, {asked}")));
        assert_eq!(t.test("a - b\n", fails), (2, "a - b 20".into()));
        // Met first on the mutant a good test catches, it hides nothing.
        let t = Turtles::new();
        assert_eq!(t.test("a - b\n", fails).0, 2);
        assert_eq!(failing_unmutated(t.plans.path()), ["example/calc/calc::calc_test.mbt::bound"]);
    }

    /// A crash or a hang names no test: it kills unless the tests end so
    /// with no mutant too, another test failing there or not.
    #[test]
    fn a_moon_run_that_names_no_test_is_compared_unmutated() {
        for exit in [255, TIMED_OUT] {
            let t = Turtles::new();
            let only_mutated = |code: &str| if code == "a + b" { (2, vec!["bound"]) } else { (exit, vec![]) };
            assert_eq!(t.test("a * b\n", only_mutated), (exit, "a * b 300, a + b 300".into()));
            assert_eq!(t.test("a * b\n", |_| (exit, vec![])).0, 0);
            assert_eq!(failing_unmutated(t.plans.path()).len(), 1);
        }
    }

    /// A doc test has no name: its index in the file tells it.
    #[test]
    fn a_failure_is_named_by_its_file_and_name_or_index() {
        let named = |l: &str| failure(l).map(|t| t.name);
        assert_eq!(named(&line("adds")).unwrap(), "calc_test.mbt::adds");
        assert_eq!(named(&line("")).unwrap(), "calc_test.mbt::#0");
        assert_eq!(named("Total tests: 7, passed: 6, failed: 1."), None);
    }

    /// A run past its limit ends there, with what it started.
    #[test]
    fn a_run_past_its_limit_is_killed_whole() {
        let t = Turtles::new();
        let run = |script: &str, limit| ended(Command::new("sh").args(["-c", script]), &t.plan(), limit).unwrap();
        let hung = run("sleep 30 & echo $!; wait", Some(0.2));
        assert_eq!(hung.exit, TIMED_OUT);
        assert!(hung.seconds < 10.0, "{}", hung.seconds);
        let alive = || Command::new("kill").args(["-0", hung.output.trim()]).output().unwrap().status.success();
        let start = Instant::now();
        while alive() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!alive());
        assert_eq!((run("echo a; exit 2", Some(9.0)).exit, run("echo a; exit 2", None).output), (2, "a\n".into()));
    }
}
