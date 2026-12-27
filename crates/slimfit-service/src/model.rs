//! What a measurement of one suite holds, in a shape every report format is
//! read into. Paths are relative to the repository root.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TestCase {
    /// `classname::name` when the report has a class, else `name`.
    pub id: String,
    /// Its duration as the report gives it: wall time, which a busy host
    /// stretches. A mutant's timeout for the test is set from it (ADR 0007).
    pub seconds: f64,
    pub passed: bool,
    /// What the run said of it failing, clipped (`failures::clip`); empty
    /// when it passed, or its report does not say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub said: String,
    /// The CPU time (user + sys) its own processes spent: what
    /// `test_seconds` and slow-test tasks count (ADR 0010). 0 as a report
    /// is read; the measurement sets it.
    #[serde(default)]
    pub cpu: f64,
}

/// Line hits per file, plus the functions the report names (some formats
/// name none).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Coverage {
    pub lines: BTreeMap<String, BTreeMap<u32, u64>>,
    pub functions: Vec<Function>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Function {
    pub file: String,
    pub name: String,
    pub line: u32,
    pub hits: u64,
    /// The name as the report gives it (a Rust symbol, mangled), when it
    /// differs from `name`: what a test's profile names the function by.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub symbol: String,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MutantStatus {
    /// A test failed, or timed out, on the mutant.
    Killed,
    /// Every test passed on the mutant, or none ran over it.
    Survived,
    /// The mutant did not build or was skipped; it says nothing about tests.
    #[default]
    Unviable,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Mutant {
    pub file: String,
    pub line: u32,
    /// Where on the line, as the tool's name for it says ([`column`]):
    /// `None` when its report names it without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    pub description: String,
    pub status: MutantStatus,
    /// The tests that killed this mutant, when the mutation tool or the shim names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub killed_by: Vec<String>,
    /// Tests that failed once on this mutant and passed when run again: they
    /// did not kill it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_once: Vec<String>,
    /// Its log, relative to the report's directory, until the run is read.
    #[serde(skip)]
    pub log: Option<String>,
}

/// The numbers `check` compares against the baseline.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Metrics {
    pub prod_lines: u64,
    pub test_lines: u64,
    pub tests: u64,
    pub failures: u64,
    /// The tests' CPU time, a trend and no bound: what it counts is the
    /// `test_seconds` row's help (`ratchet::Bound`), its one home.
    pub test_seconds: f64,
    pub covered_lines: u64,
    pub uncovered_lines: u64,
}

/// What a suite's [`Metrics`] print, as the command pages name them.
pub const METRICS_HELP: &str = "`prod_lines` and `test_lines` (lines of source and of tests, neither blank nor only a // comment), `tests`, `failures`, `test_seconds`, `covered_lines` and `uncovered_lines`";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MutantCounts {
    pub killed: u64,
    pub survived: u64,
    pub unviable: u64,
    /// Survivors kept as equivalent (`slimfit keep --mutant`): counted
    /// apart, not as survivors. Only a sample's counts hold any.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub equivalent: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_zero_f64(n: &f64) -> bool {
    *n == 0.0
}

impl MutantCounts {
    pub fn of(mutants: &[Mutant]) -> Self {
        let mut c = Self::default();
        for m in mutants {
            match m.status {
                MutantStatus::Killed => c.killed += 1,
                MutantStatus::Survived => c.survived += 1,
                MutantStatus::Unviable => c.unviable += 1,
            }
        }
        c
    }
}

/// A mutant of the change, as the suite's tool lists it: what the agent
/// picks from (`check --mutants` with no names).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Candidate {
    /// The tool's name for it: what `check --mutants <name>` picks it by.
    pub name: String,
    pub file: String,
    pub line: u32,
    /// The function it is in; empty when the tool names none.
    pub function: String,
    /// The code it puts in place of the original.
    pub replacement: String,
    /// Whether it changes a line the change adds; else only lines a test
    /// the change removes ran.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub added: bool,
    /// The tests the change removes that ran its lines (`file:line: name`,
    /// where the change starts): what it checks is whether the tests left
    /// notice it. Empty for a mutant of added lines alone.
    /// Listed as indexes into one table of them ([`crate::listing`]).
    #[serde(skip)]
    pub removed_tests: Vec<String>,
    /// The last line it changes (from `line`).
    #[serde(skip)]
    pub end: u32,
    /// A deletion of a field from a struct literal: cargo-mutants 27 runs
    /// those whatever its name filter says, so a run's diff must leave out
    /// the lines of those not picked.
    #[serde(skip)]
    pub field: bool,
}

/// A mutant's name without its line and column, nor the id turtles ends it
/// in (`file: change`): what it is still called after an edit above it moved it.
pub fn unplaced(name: &str) -> String {
    let Some((place, rest)) = untagged(name).split_once(": ") else { return name.to_string() };
    let file = place.rsplitn(3, ':').last().unwrap_or(place);
    format!("{file}: {rest}")
}

/// A mutant's name or change without the id turtles ends it in
/// (` [m-<hex>]`), which changes when an edit above moves the mutant.
pub fn untagged(name: &str) -> &str {
    let tagged = name.strip_suffix(']').and_then(|n| n.rsplit_once(" [m-"));
    match tagged {
        Some((untagged, id)) if id.bytes().all(|b| b.is_ascii_hexdigit()) => untagged,
        _ => name,
    }
}

/// The file, line and column a mutant's name (`file:line:column: change`) places it at.
pub fn placed(name: &str) -> Option<(&str, u32, u32)> {
    let (place, _) = name.split_once(": ")?;
    let mut parts = place.rsplitn(3, ':');
    let (column, line, file) = (parts.next()?, parts.next()?, parts.next()?);
    Some((file, line.parse().ok()?, column.parse().ok()?))
}

/// The column a mutant's name (`file:line:column: change`) places it at: all
/// that tells two like changes of one line apart.
pub fn column(name: &str) -> Option<u32> {
    let (place, _) = name.split_once(": ")?;
    place.rsplit(':').next()?.parse().ok()
}

/// A mutant the agent picked, why, and what its run found.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Pick {
    pub name: String,
    pub why: String,
    /// `None` when its run reported no outcome for it.
    pub outcome: Option<MutantStatus>,
    /// In a record: its outcome on its first run on the change, before its
    /// author could answer a survivor; `None` in a measurement, and in
    /// records from before slimfit kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_outcome: Option<MutantStatus>,
    /// In a record: its code is gone from the change, deleted since its
    /// first run (an answer to a survivor), so the last run had no such
    /// mutant and `outcome` is `None`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    /// The tests that killed this mutant, when the mutation tool names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub killed_by: Vec<String>,
}

impl Pick {
    /// A pick not run yet.
    pub fn new(name: impl Into<String>, why: impl Into<String>) -> Self {
        Pick { name: name.into(), why: why.into(), ..Default::default() }
    }
}

/// What a [`Pick`] prints, as the command pages name it.
pub const PICK_HELP: &str = "each with `name`, `why` (the reason it was picked) and `outcome` (`killed`, \
     `survived` or `unviable`; `null` when the run reported none), and in a Rust, Swift or Xcode suite `killed_by` \
     (the tests that killed it), and in a record `first_outcome` (its outcome on the first run of the change, before a survivor was answered; absent in records from before it was kept) and `gone: true` when its code was deleted since that first run (then `outcome` is `null`)";

/// The picked mutants a run of the change ran, and what they came to.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Mutated {
    #[serde(default)]
    pub picks: Vec<Pick>,
    /// The picks by outcome: a survivor here is the change's own, and
    /// `check --mutants` holds them at 0.
    pub change: MutantCounts,
    /// The tests that fail where the mutants run with no mutant: they
    /// killed none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing_unmutated: Vec<String>,
    /// The tests that failed once on a mutant's run and passed when run
    /// again on it: they killed none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed_once: Vec<String>,
}

/// Who chose a mutant that ran: a second agent given the change (`picker`),
/// the agent that made the change (`author`: records from
/// before a second agent picked), or the random draw of a sample
/// (`sampled`). A task carries it in `evidence.source`, and `report`
/// tallies survival by it.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    Picker,
    Author,
    Sampled,
}

/// The lines of one file a suite's coverage counts, as runs of consecutive
/// line numbers, first to last: `(first, last, ran)`, `ran` whether its
/// tests ran them.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FileLines(pub Vec<(u32, u32, bool)>);

impl FileLines {
    /// From each counted line's hits.
    pub fn of(hits: &BTreeMap<u32, u64>) -> Self {
        let mut out: Vec<(u32, u32, bool)> = Vec::new();
        for (&n, &h) in hits {
            match out.last_mut() {
                Some((_, end, ran)) if *end + 1 == n && *ran == (h > 0) => *end = n,
                _ => out.push((n, n, h > 0)),
            }
        }
        Self(out)
    }

    /// Whether its tests ran `line`; `None` where the coverage does not count it.
    pub fn ran(&self, line: u32) -> Option<bool> {
        self.0.iter().find(|(a, b, _)| (*a..=*b).contains(&line)).map(|r| r.2)
    }
}

/// A run of uncovered lines in one file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Span {
    pub file: String,
    pub start: u32,
    pub end: u32,
    pub lines: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    /// A hash of the text of its lines, `start` to `end`: what a keep
    /// verdict on it holds to. `None` in a measurement from before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

impl Span {
    /// Whether it holds a line of `lines` (by file).
    pub fn holds_any(&self, lines: &crate::landing::Lines) -> bool {
        lines.get(&self.file).is_some_and(|l| l.range(self.start..=self.end).next().is_some())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SuiteMeasurement {
    pub suite: String,
    pub metrics: Metrics,
    pub tests: Vec<TestCase>,
    pub uncovered: Vec<Span>,
    /// Per source file, the lines its coverage report counts: which its
    /// tests ran and which they did not. What `measure::untested` reads
    /// across suites; empty in a measurement from before it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lines: BTreeMap<String, FileLines>,
    /// The spans of `uncovered` an `uncovered` task is due for, as
    /// `measure::untested` cuts them across the measurement's suites: set
    /// where a measurement is taken or read, never stored.
    #[serde(skip)]
    pub untested: Vec<Span>,
    /// Empty when mutants were not run.
    pub mutants: Vec<Mutant>,
    /// What each test ran, when the test run records coverage per test (the
    /// Rust preset): the one per-test record, which each mutant's tests are
    /// chosen from (ADR 0007) and redundant tests are proposed from (ADR 0006).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<Reach>,
    /// A bounded sample for discovery alone. A partial suite cannot inform
    /// redundant-test proposals or mutant selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenarios: Option<Scenarios>,
    /// The picks the mutation run ran; `None` without mutants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutated: Option<Mutated>,
    pub command_seconds: f64,
    /// Where the test command's process tree is measured (no per-test
    /// record), the CPU seconds it spent outside its tests' reported
    /// durations, a process starting most of it: the suite's own, in no
    /// test's `cpu` nor in `test_seconds`. 0 where the tests
    /// cover the command's wall time.
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub startup_seconds: f64,
    /// The test run ran inside a `--mutants` run, at background priority by
    /// the rule: its `test_seconds` is not what a gate measures, so it is
    /// neither checked nor ratcheted. A plain `check` of the tree runs the
    /// tests again and keeps the mutants.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untimed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Scenarios {
    pub pending: Vec<ReachTest>,
    pub started: bool,
    pub reach: Reach,
    pub skipped: BTreeMap<String, usize>,
}

/// Which tests ran which functions, from a test run that gives every test a
/// coverage profile of its own.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Reach {
    /// Each test, as nextest names it.
    pub tests: Vec<ReachTest>,
    /// Per source file, per function's first line (as the coverage report
    /// names it), the tests that ran it, by index into `tests`. Every
    /// function the coverage report names is here, those no test ran with
    /// none. A test whose profile could not be read counts as running every
    /// function.
    pub functions: BTreeMap<String, BTreeMap<u32, Vec<u32>>>,
    /// The source lines each test ran (test code left out), by file, in the
    /// order of `tests`: what redundant-test candidates are found from (ADR
    /// 0006). `None` when the test run records functions only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<BTreeMap<String, Vec<u32>>>>,
    /// The tests whose profile could not be read, by index into `tests`:
    /// what they ran is unknown. A test that ran no source line is not one.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub unreadable: BTreeSet<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReachTest {
    /// The test binary's id: the JUnit report's classname.
    pub binary: String,
    pub name: String,
    /// Where the test's own function is, and a hash of its text: what a
    /// keep verdict is recorded against. `None` when the coverage report
    /// names no function of the test's path, or its end is not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TestSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TestSource {
    pub file: String,
    /// The line of its `fn`.
    pub line: u32,
    /// FNV-1a 64 of its lines, from its `fn` to its closing brace, in hex.
    pub hash: String,
    /// Its shape, where a grammar reads its language (`test_shape`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<crate::test_shape::Shape>,
}

impl TestSource {
    /// Which function it is: tests of one place are one function run on
    /// different things (a scenario on each store), not several tests.
    pub fn place(&self) -> (&str, u32) {
        (&self.file, self.line)
    }
}

impl ReachTest {
    /// The id the tests report gives it.
    pub fn id(&self) -> String {
        format!("{}::{}", self.binary, self.name)
    }

    /// The hash of its own function's text, when found.
    pub fn hash(&self) -> Option<&str> {
        self.source.as_ref().map(|s| s.hash.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Measurement {
    /// Identifies the working tree measured: HEAD plus a hash of local changes.
    pub tree: String,
    /// Picked mutants of the change ran (ADR 0008).
    pub with_mutants: bool,
    pub suites: Vec<SuiteMeasurement>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each status counts in its own field.
    #[test]
    fn mutant_counts_count_each_status() {
        let m = |status| Mutant { file: "a".into(), line: 1, status, ..Default::default() };
        use MutantStatus::*;
        let all = [m(Killed), m(Unviable), m(Unviable), m(Survived), m(Killed), m(Killed)];
        assert_eq!(MutantCounts::of(&all), MutantCounts { killed: 3, survived: 1, unviable: 2, equivalent: 0 });
    }
}
