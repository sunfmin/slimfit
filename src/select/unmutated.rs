//! What a mutant's failed tests prove, whichever tool runs them.
//! cargo-mutants and turtles run them in a copy of the tree no test has run
//! in (ADR 0007, 0023), Go's mutator in the tree (ADR 0018), but none as the
//! test run did: a test may fail with no mutant at all, one that needs git,
//! a variable only the gate sets, or a quieter host. So a failed test kills
//! a mutant only once it has passed there unmutated, and only the tests that
//! failed are asked, each once per run of the tool.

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

/// What the run has found so far of its tests with no mutant.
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
}

impl Known {
    /// What fails with no mutant, as the answer names it.
    pub fn named(&self) -> Vec<String> {
        let tests = self.failing.iter().map(|t| format!("{}::{}", t.binary, t.name));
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
    /// These, whatever fails, or as many as it takes for one to pass.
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

/// The exit a mutant's test run answers the mutation tool, 0 when no test
/// catches it: `run`'s failure only when a test that failed passes with no
/// mutant. While none does, the tests not yet run on the mutant run, none
/// stopping the others: each round back to the mutant costs two builds. A
/// round that names no failed test but those left out would be the same
/// again: the rounds end there, with the whole run compared unmutated. Once
/// no test can run unmutated, no later mutant is run.
pub fn judge(known: &mut Known, mut run: impl FnMut(Code, Tests) -> Result<Ran>) -> Result<i32> {
    if known.barred.is_some() {
        return Ok(0);
    }
    let mut done = known.failing.clone();
    let mut ran = run(Code::Mutated, Tests::But(&done))?;
    while ran.exit != 0 {
        let failed = &ran.failed - &done;
        if failed.is_empty() {
            let own = run(Code::Unmutated, Tests::But(&done))?;
            if own.barred.is_some() {
                known.barred = own.barred;
            } else if own.exit == ran.exit {
                known.exit = Some(ran.exit);
            } else {
                return Ok(ran.exit);
            }
            return Ok(0);
        }
        if failed.is_disjoint(&known.passing) {
            let alone = run(Code::Unmutated, Tests::Only(&failed))?;
            if alone.barred.is_some() {
                known.barred = alone.barred;
                return Ok(0);
            }
            // One that passes is enough: `run` may then leave others unasked.
            known.failing.extend(if alone.passed.is_empty() { failed.clone() } else { alone.failed });
            known.passing.extend(alone.passed);
        }
        if !failed.is_disjoint(&known.passing) {
            return Ok(ran.exit);
        }
        done.extend(failed.into_iter().chain(ran.passed));
        ran = run(Code::Mutated, Tests::EveryBut(&done))?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<Test> {
        names.iter().map(|n| Test { binary: "b".into(), name: n.to_string() }).collect()
    }

    /// Judges a mutant on a suite of `a`, `b`, `c` and `d`, run in that order, of which
    /// `copy` fail with or without it and `caught` only on it: the exit,
    /// and each run as its code and the tests that ran.
    fn judged(known: &mut Known, copy: &[&str], caught: &[&str]) -> (i32, Vec<String>) {
        let mut runs = Vec::new();
        let exit = judge(known, |code, tests| {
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
                if copy.contains(&n) || code == Code::Mutated && caught.contains(&n) {
                    (ran.exit, _) = (100, ran.failed.insert(t));
                } else {
                    ran.passed.insert(t);
                }
            }
            let names: String = ran.passed.union(&ran.failed).map(|t| t.name.as_str()).collect();
            runs.push(format!("{code:?} {names}"));
            Ok(ran)
        });
        (exit.unwrap(), runs)
    }

    /// Only a test that passes unmutated kills; each test that failed is
    /// asked once, and one that fails unmutated is left out from then on.
    #[test]
    fn a_test_that_fails_unmutated_kills_no_mutant() {
        let mut known = Known::default();
        let (exit, runs) = judged(&mut known, &["b", "c"], &[]);
        assert_eq!((exit, runs.join(", ").as_str()), (0, "Mutated ab, Unmutated b, Mutated cd, Unmutated c, Mutated "));
        assert_eq!(known.named(), ["b::b", "b::c"]);
        // The next mutant runs neither; what catches it is asked once, then known.
        let (exit, runs) = judged(&mut known, &["b", "c"], &["d"]);
        assert_eq!((exit, runs.join(", ").as_str()), (100, "Mutated ad, Unmutated d"));
        let (exit, runs) = judged(&mut known, &["b", "c"], &["d"]);
        assert_eq!((exit, runs.join(", ").as_str()), (100, "Mutated ad"));
        // A test that catches it behind one that fails anyway still does.
        let (exit, runs) = judged(&mut Known::default(), &["a"], &["d"]);
        assert_eq!((exit, runs.join(", ").as_str()), (100, "Mutated a, Unmutated a, Mutated bcd, Unmutated d"));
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
        assert_eq!((judge(&mut known, fails(Some(Code::Mutated))).unwrap(), known.named().len()), (105, 0));
        assert_eq!(judge(&mut known, fails(None)).unwrap(), 0);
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
            (exit.unwrap(), runs)
        };
        for mutated in [barred as fn() -> Ran, failed] {
            let mut known = Known::default();
            assert_eq!(judged(&mut known, mutated, barred), (0, 2));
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
        assert_eq!((exit.unwrap(), runs), (0, 4));
    }
}
