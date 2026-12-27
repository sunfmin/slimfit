//! A Go mutant's tests, judged as a Rust one's ([`super::unmutated`]).
//! slimfit's mutator (`src/presets/go-mutants.go`) runs `go` from PATH, each
//! mutant in the tree itself through `go test -overlay`. slimfit puts itself
//! first on PATH as `go` (the shim), so that run fails only for a test that
//! passes without the overlay. Every other `go` is the real one's.

use super::unmutated::{Code, Ran, Test, Tests};
use super::{judged, memory, real_without_shims, stand_in};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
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
    stand_in(GO_ENV, &args[1..], runs_tests(&args[1..]), |plan, args| {
        tested(plan, args, |args| {
            let mut cmd = real_without_shims(GO_ENV)?;
            cmd.args(args).stdout(Stdio::piped());
            #[cfg(unix)]
            let mut go = cmd.spawn()?;
            #[cfg(windows)]
            let mut go = crate::windows::spawn(cmd)?;
            #[cfg(unix)]
            let mut stdout = go.stdout.take().context("go's stdout")?;
            #[cfg(windows)]
            let mut stdout = go.stdout().take().context("go's stdout")?;
            let mut read = Vec::new();
            let exit = std::thread::scope(|s| {
                s.spawn(|| stdout.read_to_end(&mut read));
                memory::wait(&mut go, None)
            })?;
            Ok((exit, String::from_utf8_lossy(&read).into_owned()))
        })
    })
}

/// Whether `args` are the mutator's run of a mutant's tests, not its build
/// of the mutant, nor a `go test` of a test's own.
fn runs_tests(args: &[OsString]) -> bool {
    args.first().is_some_and(|a| a == "test") && args.iter().any(|a| a == OVERLAY)
}

/// A mutant's `go test` (`args`, its package, or `./...`, last), by `go`, which answers
/// its exit and stdout, with the plan at `path`: its exit, as
/// [`super::unmutated::judge`] answers it. `go test` ends each run at the
/// `-timeout` in `args`.
fn tested(path: &Path, args: &[OsString], mut go: impl FnMut(&[OsString]) -> Result<(i32, String)>) -> Result<i32> {
    let (exit, listed) = go(&["list".into(), "-find".into(), args.last().cloned().unwrap_or_default()])?;
    ensure!(exit == 0, "go list exited {exit}");
    // `-skip` names tests, not packages: under `./...` it leaves out a
    // test of that name in each package.
    let packages: BTreeSet<&str> = listed.lines().map(str::trim).collect();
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
            // Each alone, unmutated until one passes: one that ends the test program hides no other.
            Tests::Only(these) => {
                without(&mut args, "-run", 2);
                let mut alone = Ran::default();
                for t in these {
                    alone.exit = run(&args, &only("-run", &[t]))?.exit;
                    if alone.exit == 0 {
                        alone.passed.insert(t.clone());
                        if code == Code::Unmutated {
                            break;
                        }
                    } else {
                        alone.failed.insert(t.clone());
                    }
                }
                return Ok(alone);
            }
        };
        let here: Vec<&Test> = left.iter().filter(|t| packages.contains(t.binary.as_str())).collect();
        run(&args, &if here.is_empty() { vec![] } else { only("-skip", &here) })
    });
    Ok(judged?.0.exit)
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
/// no other failed. A run past its memory names none ([`memory::OVER`]).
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
    if exit == memory::OVER {
        return Ran { exit, ..Ran::default() };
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

    /// `go test -json`'s events of package `m/<package>`, each given as `<action>:<test>`.
    fn events(package: &str, given: &str) -> String {
        let line = |e: &str| {
            let (action, test) = e.split_once(':').unwrap();
            serde_json::json!({"Action": action, "Package": format!("m/{package}"), "Test": test}).to_string() + "\n"
        };
        given.split(' ').map(line).collect()
    }

    /// The shim's exit on a mutant of `package`, given each `go test` it is
    /// to make: its arguments but the constant ones, its exit and events.
    fn test(dir: &Path, package: &str, runs: &[(&str, i32, &str)]) -> i32 {
        let args = ["test", OVERLAY, "o", "-failfast", "-run", "^(A|B|C)$", package].map(OsString::from);
        let mut left = runs.iter();
        let exit = tested(&dir.join("plan.json"), &args, |args| {
            let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
            if args == ["list", "-find", package] {
                return Ok((0, format!("m/{package}\n")));
            }
            let (want, exit, given) = left.next().unwrap_or_else(|| panic!("one more run: {args:?}"));
            assert_eq!(args.join(" "), format!("test -json {want} {package}"));
            Ok((*exit, events(package, given)))
        });
        assert_eq!(left.next(), None, "a run not made");
        exit.unwrap()
    }

    #[test]
    fn every_other_go_is_the_real_one() {
        let judged = |args: &str| runs_tests(&args.split(' ').map(OsString::from).collect::<Vec<_>>());
        assert_eq!(["test -overlay o ./a", "build -overlay o ./a", "test ./a"].map(judged), [true, false, false]);
    }

    const FIRST: &str = "-overlay o -failfast -run ^(A|B|C)$";

    /// A test that fails without the overlay too kills no mutant and is
    /// named, whether it fails or ends the program; one behind it that
    /// passes without it still kills. It is left out of the later mutants
    /// of its package, not of another's of that name. A mutant whose tests
    /// are not known runs every package's (`./...`): a test known to fail
    /// with no mutant, in any of them, is left out.
    #[test]
    fn a_go_test_that_fails_unmutated_kills_no_mutant() {
        for bad in ["run:A fail:A", "run:A"] {
            let dir = tempfile::tempdir().unwrap();
            let runs = [
                (FIRST, 1, bad),
                ("-run ^(A)$ -overlay o -failfast", 1, bad),
                ("-run ^(A)$ -failfast", 1, bad),
                ("-skip ^(A)$ -overlay o -run ^(A|B|C)$", 1, "pass:B fail:C"),
                ("-run ^(C)$ -overlay o -failfast", 1, "fail:C"),
                ("-run ^(C)$ -failfast", 0, "pass:C"),
            ];
            assert_eq!(test(dir.path(), "a", &runs), 1);
            let skips = "-skip ^(A)$ -overlay o -failfast -run ^(A|B|C)$";
            assert_eq!(test(dir.path(), "a", &[(skips, 0, "pass:B pass:C")]), 0);
            assert_eq!(failing_unmutated(dir.path()), ["m/a::A"]);
            let again = ("-run ^(A)$ -overlay o -failfast", 1, bad);
            assert_eq!(test(dir.path(), "b", &[(FIRST, 1, bad), again, ("-run ^(A)$ -failfast", 0, "pass:A")]), 1);
            let args = ["test", OVERLAY, "o", "-failfast", "./..."].map(OsString::from);
            let mut made = vec![];
            let exit = tested(&dir.path().join("plan.json"), &args, |args| {
                let args: Vec<&str> = args.iter().map(|a| a.to_str().unwrap()).collect();
                if args[0] == "list" {
                    return Ok((0, "m/a\nm/b\n".into()));
                }
                made.push(args.join(" "));
                Ok((0, events("b", "pass:B")))
            });
            let every = vec!["test -json -skip ^(A)$ -overlay o -failfast ./...".to_string()];
            assert_eq!((exit.unwrap(), made), (0, every), "{bad}: ./... leaves out A");
        }
    }

    /// Of tests that fail together, each is run again alone on the mutant,
    /// and one that then passes kills none.
    #[test]
    fn a_go_test_that_fails_once_on_a_mutant_does_not_kill_it() {
        let dir = tempfile::tempdir().unwrap();
        let runs = [
            (FIRST, 1, "fail:A fail:B"),
            ("-run ^(A)$ -overlay o -failfast", 0, "pass:A"),
            ("-run ^(B)$ -overlay o -failfast", 0, "pass:B"),
            ("-skip ^(A|B)$ -overlay o -run ^(A|B|C)$", 0, "pass:C"),
        ];
        assert_eq!(test(dir.path(), "a", &runs), 0);
        assert_eq!(super::super::failed_once(dir.path()), ["m/a::A", "m/a::B"]);
        assert_eq!(failing_unmutated(dir.path()), [""; 0]);
    }

    /// Of tests that fail together, each is asked alone until one passes.
    #[test]
    fn a_test_that_ends_the_program_unmutated_hides_no_other() {
        let dir = tempfile::tempdir().unwrap();
        let runs = [
            (FIRST, 1, "fail:A fail:B fail:C"),
            ("-run ^(A)$ -overlay o -failfast", 1, "fail:A"),
            ("-run ^(B)$ -overlay o -failfast", 1, "run:B"),
            ("-run ^(C)$ -overlay o -failfast", 1, "fail:C"),
            ("-run ^(A)$ -failfast", 1, "fail:A"),
            ("-run ^(B)$ -failfast", 1, "run:B"),
            ("-run ^(C)$ -failfast", 0, "pass:C"),
        ];
        assert_eq!(test(dir.path(), "a", &runs), 1);
        assert_eq!(failing_unmutated(dir.path()), ["m/a::A", "m/a::B"]);
    }

    /// As go 1.27.1 prints them: a subtest is its test's, a paused test is
    /// not running, and where several ran when the program ended, or none,
    /// no test is named.
    #[test]
    fn the_test_that_ended_the_program_is_the_one_left_running() {
        for (given, exit, failed) in [
            ("run:P pause:P run:A run:A/s", 1, "A"),
            ("run:P pause:P run:A cont:P", NONE_NAMED, ""),
            ("run:A fail:B", 1, "B"),
            ("run:A skip:A", NONE_NAMED, ""),
        ] {
            let ran = ran(1, &events("a", given));
            let names: Vec<&str> = ran.failed.iter().map(|t| t.name.as_str()).collect();
            assert_eq!((ran.exit, names.join(" ").as_str()), (exit, failed), "{given}");
        }
        let over = ran(memory::OVER, &events("a", "run:A"));
        assert_eq!((over.exit, over.failed.len()), (memory::OVER, 0));
    }
}
