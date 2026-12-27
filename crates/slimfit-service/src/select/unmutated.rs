//! What a mutant's failed tests prove, whichever tool runs them.
//! cargo-mutants and turtles run them in a copy of the tree no test has run
//! in (ADR 0007, 0023), Go's mutator in the tree (ADR 0018), but none as the
//! test run did: a test may fail with no mutant at all, one that needs git,
//! a variable only the gate sets, or a quieter host; or it may fail by
//! chance. So a failed test kills a mutant only once it has failed again on
//! it and passed there unmutated, and only the tests that failed are asked,
//! unmutated each once per run of the tool.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// A test as its tool names it: nextest's binary, or moon's or Go's package, and
/// its name there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Test {
    pub binary: String,
    pub name: String,
}

/// What the run has found so far of its tests, with no mutant but for
/// `failed_once`.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub passing: BTreeSet<Test>,
    pub failing: BTreeSet<Test>,
    /// The tool's exit when it fails with no mutant and names no test (a
    /// crash).
    #[serde(default)]
    pub exit: Option<i32>,
    /// What let no test run with no mutant ([`Ran::barred`]): nothing this
    /// run says of a mutant then holds.
    #[serde(default)]
    pub barred: Option<String>,
    /// The tests that failed on a mutant and passed when run again on it.
    #[serde(default)]
    pub failed_once: BTreeSet<Test>,
}

impl Test {
    /// As the answers name it.
    pub fn id(&self) -> String {
        format!("{}::{}", self.binary, self.name)
    }
}

/// What a mutant's tests came to.
#[derive(Debug, Default, PartialEq)]
pub struct Verdict {
    /// What its test run answers the mutation tool: 0 when no test catches it.
    pub exit: i32,
    /// The tests that failed on it twice, and pass unmutated.
    pub killed_by: BTreeSet<Test>,
    /// Those that failed on it, then passed.
    pub failed_once: BTreeSet<Test>,
}

impl Known {
    /// What fails with no mutant, as the answer names it.
    pub fn named(&self) -> Vec<String> {
        let tests = self.failing.iter().map(Test::id);
        tests.chain(self.exit.map(|c| format!("the test run itself (exit {c}, no failed test named)"))).collect()
    }
}

/// The code a test run is asked to test.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Code {
    Mutated,
    Unmutated,
}

/// The tests it is asked to run, of those the mutant runs.
#[derive(Debug, Clone, Copy)]
pub enum Tests<'a> {
    /// All but these, stopping at a failure as the suite says.
    But(&'a BTreeSet<Test>),
    /// All but these, whatever fails.
    EveryBut(&'a BTreeSet<Test>),
    /// These, whatever fails; unmutated, as many as it takes for one to pass.
    Only(&'a BTreeSet<Test>),
}

/// How a test run ended, and the tests its report names, setup scripts not
/// among them.
#[derive(Debug, Default)]
pub struct Ran {
    pub exit: i32,
    pub passed: BTreeSet<Test>,
    pub failed: BTreeSet<Test>,
    /// What failed before any test ran (a setup script), where the tool
    /// tells that from a test's failure.
    pub barred: Option<String>,
}

/// What a mutant's tests come to: `run`'s failure only when a test that
/// failed fails again on the mutant, which costs no build, and passes with
/// none. While none does, the tests not yet run on the mutant run, none
/// stopping the others: each round back to the mutant costs two builds. A
/// round that names no failed test but those left out would be the same
/// again: the rounds end there, with the whole run compared unmutated. Once
/// no test can run unmutated, no later mutant is run.
pub fn judge(known: &mut Known, mut run: impl FnMut(Code, Tests) -> Result<Ran>) -> Result<Verdict> {
    let mut verdict = Verdict::default();
    if known.barred.is_some() {
        return Ok(verdict);
    }
    let mut done = known.failing.clone();
    let mut ran = run(Code::Mutated, Tests::But(&done))?;
    while ran.exit != 0 {
        let failed = &ran.failed - &done;
        if failed.is_empty() {
            let own = run(Code::Unmutated, Tests::But(&done))?;
            if own.barred.is_none() && own.exit != ran.exit {
                verdict.exit = ran.exit;
                return Ok(verdict);
            }
            (known.exit, known.barred) = (own.barred.is_none().then_some(ran.exit), own.barred);
            return Ok(verdict);
        }
        done.extend(failed.iter().cloned().chain(ran.passed));
        // One the second run does not name passed stands as failed: it crashed, say.
        let again = run(Code::Mutated, Tests::Only(&failed))?;
        let once: BTreeSet<Test> = &failed & &again.passed;
        let failed = &failed - &once;
        known.failed_once.extend(once.iter().cloned());
        verdict.failed_once.extend(once);
        if !failed.is_empty() && failed.is_disjoint(&known.passing) {
            let alone = run(Code::Unmutated, Tests::Only(&failed))?;
            known.barred = alone.barred;
            if known.barred.is_some() {
                return Ok(verdict);
            }
            // One that passes is enough: `run` may then leave others unasked.
            known.failing.extend(if alone.passed.is_empty() { failed.clone() } else { alone.failed });
            known.passing.extend(alone.passed);
        }
        verdict.killed_by = &failed & &known.passing;
        if !verdict.killed_by.is_empty() {
            verdict.exit = ran.exit;
            return Ok(verdict);
        }
        ran = run(Code::Mutated, Tests::EveryBut(&done))?;
    }
    Ok(verdict)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<Test> {
        names.iter().map(|n| Test { binary: "b".into(), name: n.to_string() }).collect()
    }

    /// Judges a mutant on a suite of `a`, `b`, `c` and `d`, run in that order, of which
    /// `copy` fail with or without it, `caught` only on it and `once` the
    /// first time it runs: the verdict, and each run as its code and the
    /// tests that ran.
    fn verdict(known: &mut Known, copy: &[&str], caught: &[&str], once: &[&str]) -> (Verdict, Vec<String>) {
        let mut runs = Vec::new();
        let mut once = once.to_vec();
        let verdict = judge(known, |code, tests| {
            let mut ran = Ran::default();
            for t in set(&["a", "b", "c", "d"]) {
                let (asked, stops) = match tests {
                    Tests::But(left) => (!left.contains(&t), true),
                    Tests::EveryBut(left) => (!left.contains(&t), false),
                    Tests::Only(these) => (these.contains(&t), false),
                };
                if !asked || stops && ran.exit != 0 {
                    continue;
                }
                let n = t.name.as_str();
                let flaked = once.iter().position(|o| *o == n).map(|i| once.remove(i)).is_some();
                if flaked || copy.contains(&n) || code == Code::Mutated && caught.contains(&n) {
                    (ran.exit, _) = (100, ran.failed.insert(t));
                } else {
                    ran.passed.insert(t);
                }
            }
            let names: String = ran.passed.union(&ran.failed).map(|t| t.name.as_str()).collect();
            runs.push(format!("{code:?} {names}"));
            Ok(ran)
        });
        (verdict.unwrap(), runs)
    }

    /// [`verdict`]'s exit and runs, no test failing once.
    fn judged(known: &mut Known, copy: &[&str], caught: &[&str]) -> (i32, Vec<String>) {
        let (verdict, runs) = verdict(known, copy, caught, &[]);
        (verdict.exit, runs)
    }

    /// A test that passes when run again on the mutant kills none, is asked
    /// nothing unmutated, and hides none behind it; it kills the next mutant
    /// it fails on twice.
    #[test]
    fn a_test_that_fails_once_on_a_mutant_does_not_kill_it() {
        let mut known = Known::default();
        let (v, runs) = verdict(&mut known, &[], &[], &["b"]);
        assert_eq!(runs.join(", "), "Mutated ab, Mutated b, Mutated cd");
        assert_eq!(v, Verdict { failed_once: set(&["b"]), ..Verdict::default() });
        let (v, runs) = verdict(&mut known, &[], &["b", "d"], &["a", "c"]);
        assert_eq!(runs.join(", "), "Mutated a, Mutated a, Mutated bcd, Mutated bcd, Unmutated bd");
        assert_eq!(v, Verdict { exit: 100, killed_by: set(&["b", "d"]), failed_once: set(&["a", "c"]) });
        // Known to pass, `b` is not named by a mutant it does not fail on.
        let (v, _) = verdict(&mut known, &[], &["d"], &[]);
        assert_eq!(v, Verdict { exit: 100, killed_by: set(&["d"]), failed_once: set(&[]) });
        assert_eq!((known.failed_once, known.failing), (set(&["a", "b", "c"]), set(&[])));
    }

    /// Only a test that passes unmutated kills; each test that failed is
    /// asked once, and one that fails unmutated is left out from then on.
    #[test]
    fn a_test_that_fails_unmutated_kills_no_mutant() {
        let mut known = Known::default();
        let (exit, runs) = judged(&mut known, &["b", "c"], &[]);
        assert_eq!(
            (exit, runs.join(", ").as_str()),
            (0, "Mutated ab, Mutated b, Unmutated b, Mutated cd, Mutated c, Unmutated c, Mutated ")
        );
        assert_eq!(known.named(), ["b::b", "b::c"]);
        // The next mutant runs neither; what catches it is asked once, then known.
        let (exit, runs) = judged(&mut known, &["b", "c"], &["d"]);
        assert_eq!((exit, runs.join(", ").as_str()), (100, "Mutated ad, Mutated d, Unmutated d"));
        let (exit, runs) = judged(&mut known, &["b", "c"], &["d"]);
        assert_eq!((exit, runs.join(", ").as_str()), (100, "Mutated ad, Mutated d"));
        // A test that catches it behind one that fails anyway still does.
        let (exit, runs) = judged(&mut Known::default(), &["a"], &["d"]);
        assert_eq!(
            (exit, runs.join(", ").as_str()),
            (100, "Mutated a, Mutated a, Unmutated a, Mutated bcd, Mutated d, Unmutated d")
        );
    }

    /// A run failing before any test does is the mutant's only when it does
    /// not fail so without it.
    #[test]
    fn a_run_that_names_no_failed_test_is_compared_unmutated() {
        let mut known = Known::default();
        let fails = |on: Option<Code>| {
            move |code: Code, _: Tests| {
                Ok(Ran { exit: if on.is_none_or(|c| c == code) { 105 } else { 0 }, ..Ran::default() })
            }
        };
        assert_eq!((judge(&mut known, fails(Some(Code::Mutated))).unwrap().exit, known.named().len()), (105, 0));
        assert_eq!(judge(&mut known, fails(None)).unwrap().exit, 0);
        assert_eq!(known.named(), ["the test run itself (exit 105, no failed test named)"]);
    }

    /// Tests that could not run unmutated, all of them or those that failed
    /// on the mutant, neither passed nor failed there: what barred them is
    /// kept, no test is blamed, and the next mutant is not run. A script
    /// that fails on the mutant alone kills it.
    #[test]
    fn tests_barred_unmutated_judge_nothing() {
        let barred = || Ran { exit: 105, barred: Some("script".into()), ..Ran::default() };
        let failed = || Ran { exit: 100, failed: set(&["a"]), ..Ran::default() };
        let judged = |known: &mut Known, mutated: fn() -> Ran, unmutated: fn() -> Ran| {
            let mut runs = 0;
            let exit = judge(known, |code, _| {
                runs += 1;
                Ok(if code == Code::Mutated { mutated() } else { unmutated() })
            });
            (exit.unwrap().exit, runs)
        };
        for (mutated, rounds) in [(barred as fn() -> Ran, 2), (failed, 3)] {
            let mut known = Known::default();
            assert_eq!(judged(&mut known, mutated, barred), (0, rounds));
            assert_eq!((known.barred.as_deref(), known.named().len()), (Some("script"), 0));
            assert_eq!(judged(&mut known, mutated, barred), (0, 0));
        }
        let mut known = Known::default();
        assert_eq!((judged(&mut known, barred, Ran::default), known), ((105, 2), Known::default()));
    }

    /// A tool that names one failed test whatever it is asked, none of the
    /// suite's, does not keep the judge asking.
    #[test]
    fn a_name_that_no_run_leaves_out_ends_the_rounds() {
        let (mut known, mut runs) = (Known::default(), 0);
        let exit = judge(&mut known, |_, _| {
            runs += 1;
            anyhow::ensure!(runs < 20, "still asking");
            Ok(Ran { exit: 100, failed: set(&["ghost"]), ..Ran::default() })
        });
        assert_eq!((exit.unwrap().exit, runs), (0, 5));
    }
}
