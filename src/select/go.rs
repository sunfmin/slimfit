//! A Go mutant's tests, judged as a Rust one's ([`super::unmutated`]).
//! slimfit's mutator (`src/presets/go-mutants.go`) runs `go` from PATH, each
//! mutant in the tree itself through `go test -overlay`. slimfit puts itself
//! first on PATH as `go` (the shim), so that run fails only for a test that
//! passes without the overlay. Every other `go` is the real one's.

use super::unmutated::{Code, Ran, Test, Tests};
use super::{judged, real_without_shims, stand_in};
use anyhow::{Result, ensure};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;

/// The name the shim answers to.
pub const SHIM: &str = "go";
/// The environment variable naming the real `go`.
pub const GO_ENV: &str = "SLIMFIT_GO";

const OVERLAY: &str = "-overlay";
/// The exit [`tested`] gives a run that failed naming no test, where `go
/// test` exits 1 as for a failed one.
const NONE_NAMED: i32 = 2;

/// The shim, run by the mutator as `go <args>`.
pub fn shim(args: Vec<OsString>) -> ! {
    let mutants = args.get(1).is_some_and(|a| a == "test") && args.iter().any(|a| a == OVERLAY);
    stand_in(GO_ENV, &args[1..], mutants, |plan, args| {
        tested(plan, args, |args| {
            let ran = real_without_shims(GO_ENV)?.args(args).stderr(Stdio::inherit()).output()?;
            Ok((ran.status.code().unwrap_or(101), String::from_utf8_lossy(&ran.stdout).into_owned()))
        })
    })
}

/// A mutant's `go test` (`args`, its package last), by `go`, which answers
/// its exit and stdout, with the plan at `path`: its exit, as
/// [`super::unmutated::judge`] answers it. `go test` ends each run at the
/// `-timeout` in `args`.
fn tested(path: &Path, args: &[OsString], mut go: impl FnMut(&[OsString]) -> Result<(i32, String)>) -> Result<i32> {
    let (exit, listed) = go(&["list".into(), "-find".into(), args.last().cloned().unwrap_or_default()])?;
    ensure!(exit == 0, "go list exited {exit}");
    let package = listed.trim();
    let mut run = |args: &[OsString], more: &[OsString]| {
        let (exit, events) = go(&[&args[..1], &["-json".into()], more, &args[1..]].concat())?;
        Ok(ran(exit, &events))
    };
    let judged = judged(path, |code, tests| {
        let mut args = args.to_vec();
        if code == Code::Unmutated {
            without(&mut args, OVERLAY, 2);
        }
        let left = match tests {
            Tests::But(left) => left,
            Tests::EveryBut(left) => {
                without(&mut args, "-failfast", 1);
                left
            }
            // Each alone, until one passes: one that ends the test program hides no other.
            Tests::Only(these) => {
                without(&mut args, "-run", 2);
                let mut alone = Ran::default();
                for t in these {
                    alone.exit = run(&args, &only("-run", &[t]))?.exit;
                    if alone.exit == 0 {
                        alone.passed.insert(t.clone());
                        break;
                    }
                    alone.failed.insert(t.clone());
                }
                return Ok(alone);
            }
        };
        let here: Vec<&Test> = left.iter().filter(|t| t.binary == package).collect();
        run(&args, &if here.is_empty() { vec![] } else { only("-skip", &here) })
    });
    Ok(judged?.0)
}

/// Takes `flag` out of `args`, `len` arguments long with its value.
fn without(args: &mut Vec<OsString>, flag: &str, len: usize) {
    if let Some(i) = args.iter().position(|a| a == flag) {
        args.drain(i..i + len);
    }
}

/// `flag` (`-run`, `-skip`) of exactly `tests`.
fn only(flag: &str, tests: &[&Test]) -> Vec<OsString> {
    let names: Vec<&str> = tests.iter().map(|t| t.name.as_str()).collect();
    vec![flag.into(), format!("^({})$", names.join("|")).into()]
}

/// How a `go test -json` ended, from its exit and `events`, whose output is
/// printed. A test that ends the test program (`os.Exit`, the timeout) gets
/// no `fail` of its own: it is the one left running, when one alone is and
/// no other failed.
fn ran(exit: i32, events: &str) -> Ran {
    let (mut ran, mut running) = (Ran { exit, ..Ran::default() }, BTreeSet::new());
    for line in events.lines() {
        let e: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
        let field = |k: &str| e[k].as_str().unwrap_or_default();
        print!("{}", field("Output"));
        let test = Test { binary: field("Package").into(), name: field("Test").into() };
        // A subtest fails its test too.
        if test.name.is_empty() || test.name.contains('/') {
            continue;
        }
        match field("Action") {
            "run" | "cont" => {
                running.insert(test);
                continue;
            }
            "pause" => {}
            "pass" | "skip" => _ = ran.passed.insert(test.clone()),
            "fail" => _ = ran.failed.insert(test.clone()),
            _ => continue,
        }
        running.remove(&test);
    }
    if exit != 0 && ran.failed.is_empty() {
        match running.len() {
            1 => ran.failed = running,
            _ => ran.exit = NONE_NAMED,
        }
    }
    ran
}

#[cfg(test)]
mod tests {
    use super::super::failing_unmutated;
    use super::*;

    /// What a test of the fake `go` does on a run: passes, fails, or ends the program unnamed.
    #[derive(Clone, Copy, PartialEq)]
    enum Does {
        Pass,
        Fail,
        Exit,
    }
    use Does::*;

    /// The shim's exit on a mutant of package `m/<dir>` whose tests do as
    /// given on it and without it, in order, and each `go test` it made,
    /// as its arguments but the constant ones.
    fn test(dir: &Path, package: &str, tests: &[(&str, Does, Does)]) -> (i32, Vec<String>) {
        let args = ["test", OVERLAY, "o", "-failfast", "-run", "^(A|B|C)$", package].map(OsString::from);
        let mut runs = Vec::new();
        let exit = tested(&dir.join("plan.json"), &args, |args| {
            let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
            if args[0] == "list" {
                return Ok((0, format!("m/{}\n", args[2])));
            }
            assert_eq!((&args[..2], args.last()), (&["test", "-json"][..], Some(&package)));
            runs.push(args[2..args.len() - 1].join(" "));
            let names = |flag: &str| {
                let at = args.iter().position(|a| *a == flag)?;
                Some(args[at + 1].trim_matches(&['^', '$', '(', ')'][..]).split('|').collect::<Vec<_>>())
            };
            let (asked, skipped) = (names("-run").unwrap(), names("-skip").unwrap_or_default());
            let (mut exit, mut events) = (0, String::new());
            for (name, on, off) in tests.iter().filter(|t| asked.contains(&t.0) && !skipped.contains(&t.0)) {
                let mut event = |action: &str| {
                    events += &format!("{{\"Action\":\"{action}\",\"Package\":\"m/{package}\",\"Test\":\"{name}\"}}\n")
                };
                event("run");
                let does = if args.contains(&OVERLAY) { *on } else { *off };
                match does {
                    Pass => event("pass"),
                    Fail => event("fail"),
                    Exit => {}
                }
                exit = exit.max((does != Pass) as i32);
                if does == Exit || does == Fail && args.contains(&"-failfast") {
                    break;
                }
            }
            Ok((exit, events))
        });
        (exit.unwrap(), runs)
    }

    /// A test that fails without the overlay too kills no mutant and is
    /// named, whether it fails or ends the program; one behind it that
    /// passes without it still kills. It is left out of the later mutants
    /// of its package, not of another's of that name.
    #[test]
    fn a_go_test_that_fails_unmutated_kills_no_mutant() {
        for bad in [Fail, Exit] {
            let dir = tempfile::tempdir().unwrap();
            let (exit, runs) = test(dir.path(), "a", &[("A", bad, bad), ("B", Pass, Pass), ("C", Fail, Pass)]);
            let want = [
                "-overlay o -failfast -run ^(A|B|C)$",
                "-run ^(A)$ -failfast",
                "-skip ^(A)$ -overlay o -run ^(A|B|C)$",
                "-run ^(C)$ -failfast",
            ];
            assert_eq!((exit, runs), (1, want.map(String::from).to_vec()));
            let (exit, runs) = test(dir.path(), "a", &[("A", bad, bad), ("B", Pass, Pass)]);
            assert_eq!((exit, runs), (0, vec!["-skip ^(A)$ -overlay o -failfast -run ^(A|B|C)$".into()]));
            assert_eq!(failing_unmutated(dir.path()), ["m/a::A"]);
            assert_eq!(test(dir.path(), "b", &[("A", bad, Pass)]).0, 1);
        }
    }

    /// Of tests that fail together, each is asked alone until one passes.
    #[test]
    fn a_test_that_ends_the_program_unmutated_hides_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let tests = [("A", Fail, Fail), ("B", Fail, Exit), ("C", Fail, Pass)];
        assert_eq!(test(dir.path(), "a", &tests).0, 1);
        assert_eq!(failing_unmutated(dir.path()), ["m/a::A", "m/a::B"]);
    }

    /// The events of go 1.27.1: a subtest is its test's, a paused test is
    /// not running, and where several ran when the program ended, or none,
    /// no test is named.
    #[test]
    fn the_test_that_ended_the_program_is_the_one_left_running() {
        let ended = |events: &[(&str, &str)]| {
            let line = |(a, t): &(&str, &str)| format!("{{\"Action\":\"{a}\",\"Package\":\"m\",\"Test\":\"{t}\"}}\n");
            let ran = ran(1, &events.iter().map(line).collect::<String>());
            (ran.exit, ran.failed.into_iter().map(|t| t.name).collect::<Vec<_>>().join(" "))
        };
        let paused = [("run", "P"), ("pause", "P"), ("run", "A"), ("run", "A/s")];
        assert_eq!(ended(&paused), (1, "A".into()));
        assert_eq!(ended(&[&paused[..], &[("cont", "P")]].concat()), (NONE_NAMED, "".into()));
        assert_eq!(ended(&[&paused[..], &[("fail", "B")]].concat()), (1, "B".into()));
        assert_eq!(ended(&[("run", "A"), ("skip", "A")]), (NONE_NAMED, "".into()));
    }
}
