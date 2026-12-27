//! A MoonBit mutant's tests, judged as a Rust one's ([`super::unmutated`]).
//! turtles runs `moon` from PATH: first its tests with no mutant, in a copy
//! of their own, then each mutant's in another. slimfit puts itself first
//! on PATH as `moon` (the shim), so a mutant's `moon test` fails only for a
//! test that passes in the mutant's copy without it. Every other `moon` is
//! the real one's.

use super::unmutated::{Code, Ran, Test, Tests};
use super::{
    TIMEOUT_FACTOR, TIMEOUT_UNKNOWN, applied, judged_in_copy, memory, read_plan, real_without_shims, stand_in,
};
use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::ffi::OsString;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

/// The name the shim answers to.
pub const SHIM: &str = "moon";
/// The environment variable naming the real `moon`.
pub const MOON_ENV: &str = "SLIMFIT_MOON";

/// moon's exit when every test ran and some failed, each named on a line of
/// `--test-failure-json`. A test program that crashes ends moon with
/// another, naming none, whatever else failed.
const TESTS_FAILED: i32 = 2;
/// What moon prints of a run that found no test.
const NO_TEST: &str = "Total tests: 0,";
/// A run's shortest limit, in seconds: turtles' own.
const LIMIT_FLOOR: f64 = 10.0;
/// The seconds the longest run with no mutant took, beside the plan.
const TOOK: &str = "moon-seconds";
/// There once every test, in the mutants' copy with no mutant, was seen to
/// run to its end: no crash, no hang. Beside the plan.
const ENDS: &str = "moon-ends";

/// How a run of moon ended, and what it printed.
struct Ended {
    exit: i32,
    seconds: f64,
    output: String,
}

/// The shim, run by turtles as `moon <args>`.
pub fn shim(args: Vec<OsString>) -> ! {
    stand_in(MOON_ENV, &args[1..], runs_tests(&args[1..]), |plan, args| {
        let moon = |args: &[OsString], limit| {
            let mut cmd = real_without_shims(MOON_ENV)?;
            cmd.args(args);
            ended(cmd, plan, limit)
        };
        let (exit, output) = tested(plan, &std::env::current_dir()?, args, moon)?;
        print!("{output}");
        Ok(exit)
    })
}

/// Whether `args` are turtles' run of the tests, not its `moon check` or
/// its `moon test --dry-run`.
fn runs_tests(args: &[OsString]) -> bool {
    args.first().is_some_and(|a| a == "test") && args.iter().any(|a| a == "--test-failure-json")
}

/// Runs `moon` to its end, or, given `limit`, to that many seconds or the
/// suite's memory ([`memory::wait`]); its output goes through a file beside
/// `plan`.
fn ended(mut moon: Command, plan: &Path, limit: Option<f64>) -> Result<Ended> {
    let log = plan.with_file_name(format!("moon-{}.log", std::process::id()));
    let file = std::fs::File::create(&log).with_context(|| format!("writing {}", log.display()))?;
    moon.stdout(file.try_clone()?).stderr(file);
    #[cfg(unix)]
    if limit.is_some() {
        moon.process_group(0);
    }
    let start = Instant::now();
    #[cfg(unix)]
    let mut child = moon.spawn().context("running moon")?;
    #[cfg(windows)]
    let mut child = crate::windows::spawn(moon).context("running moon")?;
    let exit = match limit {
        None => child.wait()?.code().unwrap_or(101),
        limit => memory::wait(&mut child, limit)?,
    };
    let output = String::from_utf8_lossy(&std::fs::read(&log)?).into_owned();
    let _ = std::fs::remove_file(&log);
    Ok(Ended { exit, seconds: start.elapsed().as_secs_f64(), output })
}

/// A `moon test` of turtles' (`args`) in its copy `dir`, by `moon` under a
/// limit in seconds, with the plan at `path`: its exit, and what turtles is
/// to read of it, the tests that killed the mutant. With no mutant
/// applied, moon's own, and its time sets the mutants' limit; on a mutant,
/// as [`super::unmutated::judge`] answers it. Each run has the limit to
/// itself: turtles' own, over them all, would count a mutant it ended
/// killed.
fn tested(
    path: &Path,
    dir: &Path,
    args: &[OsString],
    mut moon: impl FnMut(&[OsString], Option<f64>) -> Result<Ended>,
) -> Result<(i32, String)> {
    let plan = read_plan(path)?;
    let took = path.with_file_name(TOOK);
    let longest = std::fs::read_to_string(&took).ok().and_then(|t| t.parse::<f64>().ok());
    let Some(mutant) = applied(&plan, dir) else {
        let ran = moon(args, None)?;
        std::fs::write(&took, longest.unwrap_or(0.0).max(ran.seconds).to_string())?;
        return Ok((ran.exit, ran.output));
    };
    let limit = longest.map_or(TIMEOUT_UNKNOWN as f64, |s| (TIMEOUT_FACTOR * s).max(LIMIT_FLOOR));
    let ends = path.with_file_name(ENDS);
    let mut said = String::new();
    let (verdict, known) = judged_in_copy(path, dir, &mutant, |code, tests| {
        let mut args = args.to_vec();
        match tests {
            // moon stops at no failure: the run that named one ran them all.
            Tests::EveryBut(_) => return Ok(Ran::default()),
            // Every mutant runs every test: they were seen to end by themselves.
            Tests::But(_) if code == Code::Unmutated && ends.exists() => return Ok(Ran::default()),
            Tests::But(_) => {}
            // Unmutated, one that passes is enough, and one alone costs
            // least, in the mutant's own package least of all. Else their
            // packages: moon takes one name at a time.
            Tests::Only(these) => {
                let own = Path::new(mutant.file).parent().unwrap_or(Path::new(""));
                let first = these.iter().min_by_key(|t| !Path::new(&t.binary).ends_with(own));
                if let Some(t) = first.filter(|_| code == Code::Unmutated || these.len() == 1) {
                    let name = t.name.split_once("::").map_or("", |(_, n)| n);
                    let one = ["-p", &t.binary, "-f", name].map(OsString::from);
                    let ran = moon(&[&args[..], &one].concat(), Some(limit))?;
                    // A name moon finds no test by (a doc test's) passes none.
                    if ran.exit == 0 && !ran.output.contains(NO_TEST) {
                        return Ok(Ran { passed: [t.clone()].into(), ..Ran::default() });
                    }
                    if these.len() == 1 && ran.output.lines().filter_map(failure).any(|f| f == *t) {
                        return Ok(Ran { exit: ran.exit, failed: these.clone(), ..Ran::default() });
                    }
                }
                let packages: BTreeSet<&str> = these.iter().map(|t| t.binary.as_str()).collect();
                args.extend(packages.into_iter().flat_map(|p| ["-p".into(), p.into()]));
            }
        }
        let ran = moon(&args, Some(limit))?;
        let named: BTreeSet<Test> =
            if ran.exit == TESTS_FAILED { ran.output.lines().filter_map(failure).collect() } else { BTreeSet::new() };
        if code == Code::Mutated && matches!(tests, Tests::But(_)) {
            said = ran.output;
        } else if matches!(tests, Tests::But(_)) && (ran.exit == 0 || !named.is_empty()) {
            std::fs::write(&ends, "")?;
        }
        Ok(match tests {
            Tests::Only(these) if ran.exit == 0 || !named.is_empty() => {
                Ran { exit: ran.exit, passed: these - &named, failed: named, barred: None }
            }
            Tests::But(left) if !named.is_empty() => {
                let failed = &named - left;
                Ran { exit: if failed.is_empty() { 0 } else { ran.exit }, failed, ..Ran::default() }
            }
            _ => Ran { exit: ran.exit, ..Ran::default() },
        })
    })?;
    let caught = |t: Test| !known.failing.contains(&t) && !verdict.failed_once.contains(&t);
    let caught = said.lines().filter(|l| failure(l).is_none_or(caught));
    Ok((verdict.exit, caught.map(|l| format!("{l}\n")).collect()))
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
    use super::super::memory::{OVER, TIMED_OUT};
    use super::super::{Plan, failing_unmutated, without_shims};
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    const OWN: &str = "a + b\n";

    /// A failure as moon 0.1.20261126 printed it on the MoonBit sample, of `<package> <test>`.
    fn line(test: &str) -> String {
        let (package, test) = test.split_once(' ').unwrap();
        format!(
            r#"{{"package":"example/calc/{package}","filename":"calc_test.mbt","index":"0","test_name":"{test}","message":"calc/calc_test.mbt:4:3-4:33@example/calc FAILED: `true` is not false"}}"#
        )
    }

    /// turtles' runs through the shim, in its copy.
    struct Turtles {
        own: tempfile::TempDir,
        copy: tempfile::TempDir,
        plans: tempfile::TempDir,
    }

    impl Turtles {
        fn new() -> Turtles {
            let dir = || tempfile::tempdir().unwrap();
            let t = Turtles { own: dir(), copy: dir(), plans: dir() };
            for d in [&t.own, &t.copy] {
                std::fs::create_dir(d.path().join("calc")).unwrap();
            }
            std::fs::write(t.own.path().join("calc/calc.mbt"), OWN).unwrap();
            let files = vec!["calc/calc.mbt".into()];
            let plan = Plan { root: t.own.path().into(), files, tests: vec![], functions: vec![], budget: None };
            std::fs::write(t.plan(), serde_json::to_string(&plan).unwrap()).unwrap();
            t
        }

        fn plan(&self) -> PathBuf {
            self.plans.path().join("plan.json")
        }

        /// The shim's exit and output on `code`, and each run of a moon whose
        /// tests fail as `fails` says of the code there (an exit, the tests
        /// named), of those asked: its code, limit, and what it asks.
        fn test(&self, code: &str, fails: impl Fn(&str) -> (i32, Vec<&'static str>)) -> (i32, String, String) {
            let at = self.copy.path().join("calc/calc.mbt");
            std::fs::write(&at, code).unwrap();
            let mut runs = Vec::new();
            let args = ["test", "--test-failure-json"].map(OsString::from);
            let ran = tested(&self.plan(), self.copy.path(), &args, |args, limit| {
                let code = std::fs::read_to_string(&at).unwrap();
                let args: Vec<&str> = args[2..].iter().map(|a| a.to_str().unwrap()).collect();
                let limit = limit.map_or("-".into(), |l| l.to_string());
                runs.push([&[code.trim(), &limit], &args[..]].concat().join(" ").replace("example/calc/", ""));
                let (exit, mut named) = fails(code.trim());
                let named_one = args.iter().position(|a| *a == "-f").map(|i| args[i + 1]);
                if exit == TESTS_FAILED {
                    named.retain(|t| named_one.is_none_or(|n| t.ends_with(&format!(" {n}"))));
                }
                let exit = if exit == TESTS_FAILED && named.is_empty() { 0 } else { exit };
                let total = if named_one.is_some_and(|n| n.starts_with('#')) { NO_TEST } else { "Total tests: 5," };
                let output = named.into_iter().map(|t| line(t) + "\n").collect::<String>() + total;
                Ok(Ended { exit, seconds: 4.0, output })
            });
            assert_eq!(std::fs::read_to_string(&at).unwrap(), code, "put back");
            let (exit, output) = ran.unwrap();
            (exit, runs.join(", "), output)
        }

        fn failing(&self) -> Vec<String> {
            failing_unmutated(self.plans.path())
        }
    }

    const BOUND: &str = "example/calc/calc::calc_test.mbt::bound";

    /// A test that fails in the mutants' copy whatever the code kills none
    /// and is named; one that passes there without the mutant kills it, and
    /// is asked once, alone. The run with no mutant sets each run's limit.
    #[test]
    fn a_moon_test_that_fails_unmutated_kills_no_mutant() {
        let t = Turtles::new();
        let ran = |t: &Turtles, code: &str, fails: fn(&str) -> (i32, Vec<&'static str>)| {
            let (exit, runs, _) = t.test(code, fails);
            (exit, runs)
        };
        let fails =
            |code: &str| (2, if code == "a - b" { vec!["calc bound", "calc sums"] } else { vec!["calc bound"] });
        assert_eq!(ran(&t, OWN, |_| (0, vec![])), (0, "a + b -".into()));
        assert_eq!(
            ran(&t, "a * b\n", fails),
            (0, "a * b 20, a * b 20 -p calc -f bound, a + b 20 -p calc -f bound".into())
        );
        assert_eq!(t.failing(), [BOUND]);
        assert_eq!(ran(&t, "a / b\n", fails), (0, "a / b 20".into()));
        let (exit, runs, output) = t.test("a - b\n", fails);
        assert_eq!((exit, runs.as_str()), (2, "a - b 20, a - b 20 -p calc -f sums, a + b 20 -p calc -f sums"));
        assert_eq!(output.lines().filter_map(failure).map(|t| t.name).collect::<Vec<_>>(), ["calc_test.mbt::sums"]);
        assert_eq!(ran(&t, "a - b\n", fails), (2, "a - b 20, a - b 20 -p calc -f sums".into()));
        // Met first on the mutant a good test catches, it hides nothing.
        let t = Turtles::new();
        let asked = "a - b 300, a - b 300 -p calc, a + b 300 -p calc -f bound, a + b 300 -p calc";
        assert_eq!(ran(&t, "a - b\n", fails), (2, asked.into()));
        assert_eq!(t.failing(), [BOUND]);
    }

    /// A test that fails once on a mutant, then passes on it, kills none:
    /// turtles reads only the one that failed again, or none, and not one
    /// that fails only beside it the second time.
    #[test]
    fn a_moon_test_that_fails_once_on_a_mutant_does_not_kill_it() {
        for (again, exit, caught) in
            [(vec!["calc sums", "calc late"], 2, vec!["calc_test.mbt::sums"]), (vec![], 0, vec![])]
        {
            let (t, first) = (Turtles::new(), std::cell::Cell::new(true));
            let (killed, _, output) = t.test("a - b\n", |code| match code {
                "a + b" => (0, vec![]),
                _ if first.replace(false) => (2, vec!["calc bound", "calc sums"]),
                _ => (2, again.clone()),
            });
            assert_eq!(killed, exit);
            assert_eq!(output.lines().filter_map(failure).map(|t| t.name).collect::<Vec<_>>(), caught);
            assert_eq!(super::super::failed_once(t.plans.path())[0], BOUND);
        }
    }

    /// The test asked alone is one of the mutant's own package, if one
    /// failed; a doc test, which no name finds, is asked with its package.
    #[test]
    fn the_cheapest_failed_test_is_asked_first() {
        let runs = |named: Vec<&'static str>| {
            let t = Turtles::new();
            let (exit, runs, _) =
                t.test("a - b\n", |code| if code == "a + b" { (0, vec![]) } else { (2, named.clone()) });
            assert_eq!((exit, t.failing().len()), (2, 0));
            runs
        };
        assert_eq!(
            runs(vec!["app slow", "calc sums"]),
            "a - b 300, a - b 300 -p app -p calc, a + b 300 -p calc -f sums"
        );
        let doc = "a - b 300, a - b 300 -p calc -f #0, a - b 300 -p calc, a + b 300 -p calc -f #0, a + b 300 -p calc";
        assert_eq!(runs(vec!["calc "]), doc);
    }

    /// A crash or a hang names no test: it kills unless the tests end so
    /// with no mutant too, another test failing there or not; once they are
    /// seen to end by themselves, the next is not asked. A failed test whose
    /// package crashes with no mutant has not passed.
    #[test]
    fn a_moon_run_that_names_no_test_is_compared_unmutated() {
        for exit in [255, TIMED_OUT, OVER] {
            let t = Turtles::new();
            for _ in 0..2 {
                assert_eq!(t.test("a * b\n", |_| (exit, vec![])).0, 0);
            }
            assert_eq!(t.failing().len(), 1);
            let t = Turtles::new();
            let only_mutated = |code: &str| if code == "a + b" { (2, vec!["calc bound"]) } else { (exit, vec![]) };
            let (killed, runs, _) = t.test("a * b\n", only_mutated);
            assert_eq!((killed, runs.as_str()), (exit, "a * b 300, a + b 300"));
            assert_eq!(t.test("a * b\n", only_mutated).1, "a * b 300");
            let t = Turtles::new();
            let crashes = |code: &str| if code == "a + b" { (exit, vec![]) } else { (2, vec!["calc bound"]) };
            assert_eq!((t.test("a * b\n", crashes).0, t.failing()), (0, vec![BOUND.to_string()]));
        }
    }

    /// Only turtles' run of the tests is judged, and what it starts finds
    /// the real moon, and every other tool, on PATH.
    #[test]
    fn every_other_moon_is_the_real_one() {
        let judged = |args: &[&str]| runs_tests(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert!(judged(&["test", "--test-failure-json", "--target", "native"]));
        assert!(!judged(&["test", "--dry-run"]) && !judged(&["check", "--test-failure-json"]) && !judged(&[]));
        assert_eq!(without_shims("/out/shim:/bin:/m".as_ref(), Path::new("/out/shim/plan.json")).unwrap(), "/bin:/m");
    }

    /// A run past its limit ends there, with what it started.
    #[test]
    fn a_run_past_its_limit_is_killed_whole() {
        let t = Turtles::new();
        let run = |script: &str, limit| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", script]);
            ended(cmd, &t.plan(), limit).unwrap()
        };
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
