//! The baseline (`.slimfit/baseline.json`, committed) and the two things
//! done with it: `check` a measurement against it, and `ratchet` it to a
//! better measurement. Bounds only tighten unless loosened with a reason.

use crate::config::CheckConfig;
use crate::fault::{Fault, Faults, fault};
use crate::keep::{Kept, KeptFile, KeptLevel, KeptMutant, KeptSpan};
use crate::landing::Held;
use crate::model::{Measurement, Metrics, Span, SuiteMeasurement};
use anyhow::Result;
use serde::{Deserialize, Serialize};
pub use slimfit_core::Bound;
use std::collections::BTreeMap;
use std::path::Path;

pub const FILE: &str = ".slimfit/baseline.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Baseline {
    pub suites: BTreeMap<String, Metrics>,
    /// Every time a bound was raised, and why.
    #[serde(default)]
    pub loosened: Vec<Loosening>,
    /// Tests the agent decided to keep as redundant-test or slow-test
    /// candidates (`slimfit keep`), a redundant one against its test's
    /// text, a slow one against its share of the suite's time: not proposed
    /// again as that kind until it changes ([`Kept::keeps`]).
    /// Written even when empty, so `report`'s history tells none kept from
    /// a baseline older than verdicts.
    #[serde(default)]
    pub kept: Vec<Kept>,
    /// Deepen candidates the agent judged deep enough (`slimfit keep <file>`),
    /// each against the file's size and churn then: not proposed again until
    /// it has grown or churned well past them ([`KeptFile::holds`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_files: Vec<KeptFile>,
    /// Uncovered spans the agent judged worth no fast test (`slimfit keep
    /// <file>:<start>-<end>`), each against its lines' text: not proposed
    /// again until it changes ([`KeptSpan::holds`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_spans: Vec<KeptSpan>,
    /// Sampled survivors the agent judged equivalent (`slimfit keep
    /// --mutant`): no input tells the mutated code from the original. Each
    /// against its function's text: not proposed, nor counted a survivor,
    /// until it changes ([`KeptMutant::holds`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_mutants: Vec<KeptMutant>,
    /// Risen levels of a trend a person accepted (`slimfit keep
    /// <suite>:<metric> --kind rising-trend`): the trend's rising-trend task
    /// stays away until it rises past one by its noise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_levels: Vec<KeptLevel>,
    /// The commit whose code no landing is charged to a mutants run for:
    /// what was there before the rule came in (ADR 0008). It counts only
    /// while the target has not reached it; set by hand, once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutants_from: Option<String>,
    /// What the measurement the baseline was last written from measured of
    /// each suite's trends, beside the bounds it keeps: those only tighten,
    /// so a rise shows here, landing by landing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub measured: BTreeMap<String, Measured>,
}

impl Baseline {
    /// The baseline that follows `old` with `suites`' bounds, written from
    /// measurement `m`: the only place one is built from another. The
    /// verdicts carry over (loosenings, kept files, `mutants_from`, and each
    /// keep verdict whose test is unchanged); the trends are `m`'s.
    pub fn next(old: &Baseline, suites: BTreeMap<String, Metrics>, m: &Measurement) -> Baseline {
        // A keep verdict whose test is gone, or changed where it is kept against its text, holds no more.
        let kept = old
            .kept
            .iter()
            .filter(|k| {
                let Some(s) = m.suites.iter().find(|s| s.suite == k.suite) else { return true };
                let Some(reach) = &s.reach else { return true };
                reach.tests.iter().any(|t| k.holds(&s.suite, &t.id(), t.hash()))
            })
            .cloned()
            .collect();
        // A kept span no untested span of its suite is now, as kept, holds no more.
        let mut kept_spans = old.kept_spans.clone();
        kept_spans.retain(|k| {
            m.suites
                .iter()
                .find(|s| s.suite == k.suite)
                .is_none_or(|s| s.untested.iter().any(|sp| k.holds(&s.suite, sp)))
        });
        Baseline {
            suites,
            loosened: old.loosened.clone(),
            kept,
            kept_files: old.kept_files.clone(),
            kept_spans,
            kept_mutants: old.kept_mutants.clone(),
            kept_levels: old.kept_levels.clone(),
            mutants_from: old.mutants_from.clone(),
            measured: Measured::of(m),
        }
    }
}

/// A suite's trends as measured, not as ratcheted: `uncovered_lines`, and
/// `test_seconds` when the tests were timed (not run inside `--mutants`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Measured {
    pub uncovered_lines: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_seconds: Option<f64>,
    /// Why `test_seconds` is absent, when the measurement held no time: a
    /// landing not timed, told from one whose time was dropped unsaid
    /// (as in older baselines).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untimed: Option<String>,
}

/// Why a measurement holds no `test_seconds` of a suite.
pub const UNTIMED: &str = "its tests ran inside `--mutants`, at background priority, and no test run of a gate's \
     priority timed the same files";

impl Measured {
    /// Each suite's trends in `m`.
    pub fn of(m: &Measurement) -> BTreeMap<String, Measured> {
        let of = |s: &SuiteMeasurement| Measured {
            uncovered_lines: s.metrics.uncovered_lines,
            test_seconds: (!s.untimed).then_some(s.metrics.test_seconds),
            untimed: s.untimed.then(|| UNTIMED.to_string()),
        };
        m.suites.iter().map(|s| (s.suite.clone(), of(s))).collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Loosening {
    pub suite: String,
    pub metric: Bound,
    pub from: f64,
    pub to: f64,
    pub reason: String,
}

/// What a [`Loosening`] prints, as the command pages name it.
pub const LOOSENING_HELP: &str =
    "each with `suite`, `metric`, `from` (the bound before), `to` (the bound after) and `reason`";

/// What a [`Violation`] prints, as the command pages name it.
pub const VIOLATION_HELP: &str =
    "each with `suite`, `metric`, `baseline`, `limit` (the most it may be), `current` and `fix` (what to do)";

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Violation {
    pub suite: String,
    pub metric: Bound,
    pub baseline: f64,
    pub limit: f64,
    pub current: f64,
    pub fix: String,
}

#[cfg(test)]
impl Violation {
    /// A violation of no substance: what help lists the keys of.
    pub fn example() -> Self {
        Violation {
            suite: String::new(),
            metric: Bound::Failures,
            baseline: 0.0,
            limit: 0.0,
            current: 0.0,
            fix: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Change {
    pub suite: String,
    pub metric: Bound,
    pub baseline: f64,
    pub current: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Verdict {
    pub ok: bool,
    pub violations: Vec<Violation>,
    /// Bounded metrics that got better: `slimfit ratchet` locks them in.
    pub improved: Vec<Change>,
    /// Suites with no baseline yet: `slimfit ratchet` records them.
    pub new_suites: Vec<String>,
    /// Mutants were not measured, so their bound was not checked.
    pub mutants_unchecked: bool,
    /// Suites whose `test_seconds` was not checked: their tests ran inside
    /// `--mutants` (see [`SuiteMeasurement::untimed`]).
    pub time_unchecked: Vec<String>,
    /// Each timed suite's `test_seconds` against the baseline's: a trend,
    /// which fails nothing.
    pub test_seconds: Vec<Trend>,
    /// Each suite's `uncovered_lines` against the baseline's: a trend, which
    /// fails nothing; where it rose, with the spans the change adds.
    pub uncovered_lines: Vec<Trend>,
}

impl Verdict {
    /// Sets beside each trend what the `landings` measured of it.
    pub fn read_landings(&mut self, landings: &crate::tasks::Landings) {
        let time = self.test_seconds.iter_mut().map(|t| ("test_seconds", t));
        let lines = self.uncovered_lines.iter_mut().map(|t| ("uncovered_lines", t));
        for (metric, t) in time.chain(lines) {
            (t.last, t.reference) = landings.compared(&t.suite, metric);
        }
    }
}

/// A metric shown against the baseline and recent landings, which fails nothing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Trend {
    pub suite: String,
    /// None for a suite new to the baseline.
    pub baseline: Option<f64>,
    /// The last landing's level and the reference (ADR 0019), which
    /// [`Verdict::read_landings`] sets; None where no landing measured it.
    pub last: Option<f64>,
    pub reference: Option<f64>,
    pub current: f64,
    /// For `uncovered_lines` that rose: the uncovered spans holding a line
    /// the change adds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub new_spans: Vec<Span>,
}

impl Trend {
    fn of(suite: &str, baseline: Option<f64>, current: f64) -> Self {
        Trend { suite: suite.into(), baseline, last: None, reference: None, current, new_spans: vec![] }
    }

    fn rose(&self) -> bool {
        self.baseline.is_none_or(|b| self.current > b + 1e-9)
    }
}

/// What a [`Trend`] prints, as the command pages name it.
pub const TREND_HELP: &str = "each with `suite`, `baseline` (the best ever ratcheted, so a repo that grew reads above \
     it; `null` for a suite with no baseline yet), `last` (as the last landing measured it: compare `current` with \
     this for what changed since; once the change's own ratchet is committed, that is the last landing), `reference` \
     (the median of the landings two weeks back that `slimfit report`'s `trends` reads; `last` and `reference` are \
     `null` where no landing read measured it) and `current`";

/// What `uncovered_lines`' trend prints besides.
pub const NEW_SPANS_HELP: &str = "where it rose past `baseline`, `new_spans`: each uncovered span that holds a line the change \
     adds since `landing.from`, with `file`, `start`, `end`, `lines`, `function`, when known, and `hash`, of its lines' text (none without a landing)";

impl Trend {
    /// Names, when it rose, the uncovered spans of `s` holding a line of
    /// `added` (the landing's lines, by file).
    fn name_new_spans(&mut self, s: &SuiteMeasurement, added: &crate::landing::Lines) {
        if self.rose() {
            self.new_spans = s.uncovered.iter().filter(|sp| sp.holds_any(added)).cloned().collect();
        }
    }
}

pub fn load(repo: &Path) -> Result<Baseline> {
    match std::fs::read_to_string(repo.join(FILE)) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| {
            fault(
                format!("{FILE} is not a baseline: {e}"),
                format!("restore it: `git checkout -- {FILE}`; with none committed, delete it and run `slimfit init`"),
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Baseline::default()),
        Err(e) => Err(e.into()),
    }
}

/// The baseline file's text.
pub fn render(b: &Baseline) -> Result<String> {
    Ok(serde_json::to_string_pretty(b)? + "\n")
}

/// The mutants that survive in the lines of the change, when measured.
fn survivors(s: &SuiteMeasurement) -> Option<f64> {
    s.mutated.as_ref().map(|m| m.change.survived as f64)
}

/// What `Bound`, a type of the pure crate, does here: see its impl.
trait Rule {
    fn kept(self, b: Option<&Metrics>) -> Option<f64>;
    fn current(self, s: &SuiteMeasurement, held: Option<&Held>) -> Option<f64>;
    fn keep(self, m: &mut Metrics, v: f64);
    fn limit(self) -> Option<(f64, Fix)>;
    fn gain(self, cfg: &CheckConfig, kept: f64, current: f64) -> bool;
    fn never_loosened(self) -> Option<String>;
    fn name(self) -> String;
}

/// Each bound's rule, which `check` and `ratchet` both derive from: what the
/// baseline keeps of it, what a measurement holds, its limit (none for a trend), when it is a
/// gain (what `check` calls improved and `ratchet` locks in) and whether it
/// may be loosened.
impl Rule for Bound {
    /// What the baseline keeps of it: a suite's metrics, none for a suite
    /// new to the baseline; 0 for the mutants bounds, which no baseline keeps.
    fn kept(self, b: Option<&Metrics>) -> Option<f64> {
        match self {
            Bound::Failures => b.map(|m| m.failures as f64),
            Bound::TestSeconds => b.map(|m| m.test_seconds),
            Bound::UncoveredLines => b.map(|m| m.uncovered_lines as f64),
            Bound::SurvivedMutants | Bound::UnrecordedMutants | Bound::UnrecordedGrowth => Some(0.0),
        }
    }

    /// What a measurement holds of it, and the landing `held` (none when
    /// there is no branch it lands on); none when it was not measured: the
    /// time of tests run inside `--mutants`, the survivors of a run without
    /// picks, and `unrecorded_mutants` without a landing.
    fn current(self, s: &SuiteMeasurement, held: Option<&Held>) -> Option<f64> {
        match self {
            Bound::TestSeconds if s.untimed => None,
            Bound::SurvivedMutants => survivors(s),
            Bound::UnrecordedMutants => {
                held.map(|h| h.unrecorded.get(&s.suite).map_or(0.0, |u| (u.lines + u.tests) as f64))
            }
            // Of the change as a whole, not of a suite: `check` holds it once.
            Bound::UnrecordedGrowth => None,
            _ => self.kept(Some(&s.metrics)),
        }
    }

    /// Writes what the new baseline keeps of it; no-op for those it keeps none of.
    fn keep(self, m: &mut Metrics, v: f64) {
        match self {
            Bound::Failures => m.failures = v as u64,
            Bound::TestSeconds => m.test_seconds = v,
            Bound::UncoveredLines => m.uncovered_lines = v as u64,
            Bound::SurvivedMutants | Bound::UnrecordedMutants | Bound::UnrecordedGrowth => {}
        }
    }

    /// The most it may be, whatever the baseline keeps, and what to do past
    /// it; none for a trend, and none for `unrecorded_growth`, held of the
    /// change as a whole by `growth_violation`.
    fn limit(self) -> Option<(f64, Fix)> {
        match self {
            Bound::TestSeconds | Bound::UncoveredLines | Bound::UnrecordedGrowth => None,
            Bound::Failures => Some((0.0, fix_failures)),
            Bound::SurvivedMutants => Some((0.0, fix_survived)),
            Bound::UnrecordedMutants => Some((0.0, fix_unrecorded)),
        }
    }

    /// Whether `current` is a gain over what the baseline keeps. Coverage
    /// must drop by more than the slack, or a line that flaps would be
    /// locked in and then fail the next run.
    fn gain(self, cfg: &CheckConfig, kept: f64, current: f64) -> bool {
        let below = match self {
            Bound::UncoveredLines => kept - cfg.coverage_slack as f64,
            _ => kept,
        };
        current < below - 1e-9
    }

    /// Why it is never loosened, as the fix to do instead; none when it may be.
    fn never_loosened(self) -> Option<String> {
        match self {
            Bound::Failures => Some(format!("make the failing tests pass, or delete them; {}", list("failing-test"))),
            Bound::UnrecordedMutants => Some(format!(
                "{PICK_THE_MUTANTS}; a survivor that changes nothing observable is loosened as `--loosen survived_mutants`"
            )),
            Bound::UnrecordedGrowth => Some(crate::growth::JUSTIFY_GROWTH.into()),
            Bound::TestSeconds => Some(SLOW_TESTS.into()),
            Bound::UncoveredLines => Some(UNCOVERED.into()),
            Bound::SurvivedMutants => None,
        }
    }

    fn name(self) -> String {
        serde_json::to_value(self).unwrap_or_default().as_str().unwrap_or("").to_string()
    }
}

fn list(kind: &str) -> String {
    format!("`slimfit next --all --kind {kind}` lists them")
}

/// What to do about a suite over a bound's limit.
type Fix = fn(&SuiteMeasurement, Option<&Held>) -> String;

fn fix_failures(s: &SuiteMeasurement, _: Option<&Held>) -> String {
    let failing: Vec<&str> = s.tests.iter().filter(|t| !t.passed).map(|t| t.id.as_str()).take(10).collect();
    format!("make these tests pass: {}; {}", failing.join(", "), list("failing-test"))
}

fn fix_survived(_: &SuiteMeasurement, _: Option<&Held>) -> String {
    format!(
        "picked mutants of the change survive: assert the behaviour each one changes, or simplify the code until it cannot exist; {}",
        list("surviving-mutant")
    )
}

fn fix_unrecorded(s: &SuiteMeasurement, held: Option<&Held>) -> String {
    let h = held.expect("unrecorded_mutants is measured of a landing");
    let u = &h.unrecorded[&s.suite];
    let missing = if h.records.is_empty() {
        "no record of its mutants"
    } else {
        "no record of its mutants that names a picker other than its author"
    };
    let what = match (u.lines, u.tests) {
        (n, 0) => format!("adds {n} source line(s)"),
        (0, t) => format!("removes {t} test(s)"),
        (n, t) => format!("adds {n} source line(s) and removes {t} test(s)"),
    };
    let unsure = h.unsure.as_ref().map(|why| format!(" (its listing does not show there is nothing to pick: {why})"));
    let unsure = unsure.unwrap_or_default();
    format!(
        "the change {what} since {} ({}), the first at {}, and {missing}{unsure}: {PICK_THE_MUTANTS}",
        h.from, h.target, u.first
    )
}

/// What to do about `test_seconds`, which bounds nothing.
const SLOW_TESTS: &str = "test_seconds is a trend, not a bound: `slimfit check` never fails on it; to lower it, \
     make the slow tests cheaper (`slimfit next --all --kind slow-test` lists them)";

/// What to do about `uncovered_lines`, which bounds nothing.
pub const UNCOVERED: &str = "uncovered_lines is a trend, not a bound: `slimfit check` never fails on it; to lower \
     it, add a fast test through the module's interface that asserts what the lines decide, or delete the lines if \
     nothing needs them; a test that only runs them is no fix (`slimfit next --all --kind uncovered` lists them)";

/// What clears `unrecorded_mutants`: the rule of every change to source.
pub const PICK_THE_MUTANTS: &str = "list the change's mutants (`slimfit check --mutants`). Use `ringmaster start` \
     for a second agent to pick, giving it only the goal (`slimfit help picker`), the diff and the candidates. \
     Outside the gate run `nice -n 19 slimfit check --mutants <name>... --why <why>...`, then `slimfit ratchet` \
     and `slimfit record-mutants --picker <its id> --author <yours>`. If none is worth running, use \
     `slimfit record-mutants --no-mutants \"<its why>\" --picker <its id> --author <yours>`. Commit \
     .slimfit/mutants/ with the change";

/// What times a tree's tests after `--mutants` ran them (`untimed`).
pub const TIME_THE_TESTS: &str =
    "run a plain `slimfit check` (not at background priority): it runs the tests again and keeps the mutants";

/// The verdict of `m` against `base`, and of the landing `held` when there
/// is a branch it lands on: its records, and the uncovered spans it adds.
pub fn check(base: &Baseline, m: &Measurement, cfg: &CheckConfig, held: Option<&Held>) -> Verdict {
    let mut v = Verdict {
        ok: true,
        violations: vec![],
        improved: vec![],
        new_suites: vec![],
        mutants_unchecked: !m.with_mutants,
        time_unchecked: m.suites.iter().filter(|s| s.untimed).map(|s| s.suite.clone()).collect(),
        test_seconds: vec![],
        uncovered_lines: vec![],
    };
    for s in &m.suites {
        let kept = base.suites.get(&s.suite);
        if kept.is_none() {
            v.new_suites.push(s.suite.clone());
        }
        for &bound in <Bound as clap::ValueEnum>::value_variants() {
            let Some(cur) = bound.current(s, held) else { continue };
            let was = bound.kept(kept);
            match bound {
                Bound::TestSeconds => v.test_seconds.push(Trend::of(&s.suite, was, cur)),
                Bound::UncoveredLines => {
                    let mut t = Trend::of(&s.suite, was, cur);
                    if let Some(h) = held {
                        t.name_new_spans(s, &h.added);
                    }
                    v.uncovered_lines.push(t);
                }
                _ => {}
            }
            if let Some((lim, fix)) = bound.limit()
                && cur > lim + 1e-9
            {
                v.violations.push(Violation {
                    suite: s.suite.clone(),
                    metric: bound,
                    baseline: was.unwrap_or(0.0),
                    limit: lim,
                    current: cur,
                    fix: fix(s, held),
                });
            } else if let Some(was) = was.filter(|w| bound.gain(cfg, *w, cur)) {
                v.improved.push(Change { suite: s.suite.clone(), metric: bound, baseline: was, current: cur });
            }
        }
    }
    v.violations.extend(held.and_then(|h| growth_violation(h, cfg.growth_allowance)));
    v.ok = v.violations.is_empty();
    v
}

/// `unrecorded_growth` of the landing `h`: when it adds more source lines net
/// than `allowance` and no complete growth record (ADR 0012).
pub fn growth_violation(h: &Held, allowance: u64) -> Option<Violation> {
    if !h.growth_due(allowance) {
        return None;
    }
    let grew: Vec<&str> =
        h.grown.iter().filter(|(_, f)| f.values().sum::<i64>() > 0).map(|(s, _)| s.as_str()).collect();
    Some(Violation {
        suite: grew.join(", "),
        metric: Bound::UnrecordedGrowth,
        baseline: 0.0,
        limit: allowance as f64,
        current: h.growth as f64,
        fix: format!(
            "the change adds {} source line(s) net since {} ({}), more than growth_allowance ({allowance}), and \
             {}: {}",
            h.growth,
            h.from,
            h.target,
            h.missing_growth(),
            crate::growth::JUSTIFY_GROWTH
        ),
    })
}

/// The new baseline: each bound at current where that is a gain (as `check`
/// calls it improved), else at the baseline's; a loosened bound at current, recorded with its reason. Refuses while
/// any other bound is violated, but for one a loosening the change made
/// (in `base`, not in `start`, the baseline where the change starts)
/// already raised to at least current: that one is not loosened again. The
/// picks a mutants run ran are recorded by the caller (`landing::Record`),
/// not in the baseline.
pub fn ratchet(
    base: &Baseline,
    start: &Baseline,
    m: &Measurement,
    cfg: &CheckConfig,
    loosen: &[Bound],
    reason: Option<&str>,
) -> Result<Baseline> {
    let verdict = check(base, m, cfg, None);
    let loosened = |b: Bound| loosen.contains(&b) && b.never_loosened().is_none();
    let by_change = |suite: &str, b: Bound, n: f64| {
        base.loosened.iter().any(|l| l.metric == b && l.suite == suite && l.to >= n && !start.loosened.contains(l))
    };
    let mut faults: Vec<Fault> = verdict
        .violations
        .iter()
        .filter(|v| !loosened(v.metric) && !by_change(&v.suite, v.metric, v.current))
        .map(|v| {
            let name = v.metric.name();
            let raise = if v.metric.never_loosened().is_some() {
                String::new()
            } else {
                format!("; or, if the rise is right, `slimfit ratchet --loosen {name} --reason \"<why>\"`")
            };
            Fault {
                fault: format!("cannot ratchet: {} {name} is {}, over its bound {}", v.suite, v.current, v.limit),
                fix: format!("{}{raise}", v.fix),
            }
        })
        .collect();
    for &b in loosen {
        if let Some(fix) = b.never_loosened() {
            faults.push(Fault { fault: format!("--loosen {}: it is never loosened", b.name()), fix });
        }
    }
    // `test_seconds` is set only from a test run at a gate's priority.
    for s in m.suites.iter().filter(|s| s.untimed) {
        if !base.suites.contains_key(&s.suite) {
            faults.push(Fault {
                fault: format!(
                    "{}: its tests ran inside `--mutants`, at background priority: its test_seconds is no bound",
                    s.suite
                ),
                fix: format!("{TIME_THE_TESTS}, then `slimfit ratchet` again"),
            });
        }
    }
    if !loosen.is_empty() && reason.is_none_or(|r| r.trim().is_empty()) {
        faults.push(Fault {
            fault: "--loosen without --reason".into(),
            fix: "add `--reason \"<why the bound must rise>\"`: it is kept in the baseline for whoever reads it next"
                .into(),
        });
    }
    if !faults.is_empty() {
        return Err(Faults(faults).into());
    }
    let mut loosenings = Vec::new();
    let mut suites = BTreeMap::new();
    for s in &m.suites {
        let old = base.suites.get(&s.suite);
        let mut metrics = s.metrics.clone();
        for &bound in <Bound as clap::ValueEnum>::value_variants() {
            let (was, cur) = (bound.kept(old), bound.current(s, None));
            if loosened(bound)
                && let (Some(from), Some(to)) = (was, cur)
                && to > from
                && !by_change(&s.suite, bound, to)
            {
                loosenings.push(Loosening {
                    suite: s.suite.clone(),
                    metric: bound,
                    from,
                    to,
                    reason: reason.unwrap_or_default().into(),
                });
            }
            let Some(was) = was.filter(|_| old.is_some()) else { continue };
            let gained = cur.filter(|c| loosened(bound) || bound.gain(cfg, was, *c));
            bound.keep(&mut metrics, gained.unwrap_or(was));
        }
        suites.insert(s.suite.clone(), metrics);
    }
    let mut next = Baseline::next(base, suites, m);
    next.loosened.extend(loosenings);
    Ok(next)
}

#[cfg(test)]
mod t {
    use super::*;
    use crate::model::{MutantCounts, Mutated};

    fn suite(name: &str, metrics: Metrics, survived: Option<u64>) -> SuiteMeasurement {
        let change = |n| MutantCounts { killed: 3, survived: n, unviable: 0, equivalent: 0 };
        SuiteMeasurement {
            suite: name.into(),
            metrics,
            tests: vec![],
            uncovered: vec![],
            lines: Default::default(),
            untested: vec![],
            mutants: vec![],
            reach: None,
            scenarios: None,
            mutated: survived.map(|n| Mutated { change: change(n), ..Default::default() }),
            command_seconds: 0.0,
            startup_seconds: 0.0,
            untimed: false,
        }
    }

    /// `survived`: the change's survivors, when mutants were measured.
    fn measurement(metrics: Metrics, survived: Option<u64>) -> Measurement {
        Measurement { tree: "t".into(), with_mutants: survived.is_some(), suites: vec![suite("s", metrics, survived)] }
    }

    /// A baseline, and a cached measurement, written before whole-codebase
    /// runs, the kill matrix, `mutants_at` and per-line records were removed still load: the
    /// removed fields are ignored, and the next ratchet writes the baseline
    /// without them.
    #[test]
    fn old_files_with_removed_fields_still_load() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".slimfit")).unwrap();
        let old = r#"{"suites":{"rust":{"prod_lines":1,"test_lines":1,"tests":1,"failures":0,"test_seconds":1.0,
            "covered_lines":1,"uncovered_lines":0,"mutants":{"killed":3},"mutant_files":{"a.rs":{}},"mutants_pending":["b.rs"]}},
            "mutants_at":{"commit":"c","dirty":["x"]}}"#;
        std::fs::write(dir.path().join(FILE), old).unwrap();
        let b = load(dir.path()).unwrap();
        assert_eq!(b.suites["rust"].tests, 1);
        assert!(!render(&b).unwrap().contains("mutants_at"));
        let cached = r#"{"tree":"t","with_mutants":true,"suites":[{"suite":"rust","metrics":{"prod_lines":1,"test_lines":1,
            "tests":1,"failures":0,"test_seconds":1.0,"covered_lines":1,"uncovered_lines":0},"tests":[],"uncovered":[],
            "mutants":[{"file":"a.rs","line":1,"description":"d","status":"killed","killed_by":["t"]}],"mutation_tests":["t"],
            "mutated":{"all":true,"files":[],"change":{"killed":0,"survived":0,"unviable":0}},"command_seconds":1.0,"load_slowdown":1.0}]}"#;
        let m: Measurement = serde_json::from_str(cached).unwrap();
        assert_eq!(m.suites[0].mutants.len(), 1);
    }

    /// Given some suites may be absent from a run
    /// When maintainers adopt improved bounds without losing earlier decisions
    /// Then retain decisions on unseen suites and unchanged tests or spans, dropping stale ones
    #[test]
    fn next_carries_the_verdicts_over_and_takes_the_measurements_trends() {
        use crate::model::{Reach, ReachTest, TestSource};
        let test = |name: &str, hash: &str| ReachTest {
            binary: "b".into(),
            name: name.into(),
            source: Some(TestSource { file: "t.rs".into(), line: 1, hash: hash.into(), shape: None }),
        };
        let kept = |suite: &str, name: &str| Kept {
            suite: suite.into(),
            test: format!("b::{name}"),
            hash: Some("h".into()),
            reason: "r".into(),
            ..Kept::default()
        };
        let span = |start, hash: &str| Span {
            file: "src/a.rs".into(),
            start,
            end: start + 1,
            lines: 2,
            function: Some("f".into()),
            hash: Some(hash.into()),
        };
        let kept_span = |suite: &str, start| KeptSpan {
            suite: suite.into(),
            file: "src/a.rs".into(),
            start,
            end: start + 1,
            function: Some("f".into()),
            hash: "h".into(),
            reason: "host only".into(),
        };
        let old = Baseline {
            suites: [("s".to_string(), m(10, 10.0)), ("gone".to_string(), m(1, 1.0))].into(),
            loosened: vec![Loosening {
                suite: "s".into(),
                metric: Bound::SurvivedMutants,
                from: 0.0,
                to: 1.0,
                reason: "equivalent".into(),
            }],
            kept: vec![kept("s", "same"), kept("s", "edited"), kept("s", "deleted"), kept("unseen", "x")],
            kept_files: vec![KeptFile {
                suite: "s".into(),
                file: "src/a.rs".into(),
                prod_lines: 10,
                commits_90d: 1,
                commits_total: 2,
                reason: "deep".into(),
            }],
            kept_spans: vec![kept_span("s", 1), kept_span("s", 5), kept_span("s", 9), kept_span("unseen", 1)],
            kept_mutants: vec![KeptMutant {
                suite: "s".into(),
                mutant: "a: m".into(),
                at: None,
                hash: "h".into(),
                reason: "r".into(),
            }],
            kept_levels: vec![KeptLevel {
                suite: "s".into(),
                metric: "test_seconds".into(),
                level: 2.0,
                reason: "r".into(),
            }],
            mutants_from: Some("abc".into()),
            measured: [("gone".to_string(), Measured::default())].into(),
        };
        let mut cur = measurement(m(8, 4.0), None);
        let tests = vec![test("same", "h"), test("edited", "h2")];
        cur.suites[0].reach =
            Some(Reach { tests, functions: BTreeMap::new(), lines: None, unreadable: Default::default() });
        // The span at 1 as kept, the one at 5 edited, the one at 9 covered since.
        cur.suites[0].untested = vec![span(1, "h"), span(5, "h2")];
        let suites: BTreeMap<String, Metrics> = [("s".to_string(), m(9, 5.0))].into();
        let next = Baseline::next(&old, suites.clone(), &cur);
        let names: Vec<&str> = next.kept.iter().map(|k| k.test.as_str()).collect();
        assert_eq!(names, ["b::same", "b::x"]);
        assert_eq!(next.kept_spans, [kept_span("s", 1), kept_span("unseen", 1)]);
        assert_eq!(
            (&next.loosened, &next.kept_files, &next.kept_mutants, &next.kept_levels, &next.mutants_from),
            (&old.loosened, &old.kept_files, &old.kept_mutants, &old.kept_levels, &old.mutants_from)
        );
        assert_eq!(next.suites, suites);
        assert_eq!(next.measured, Measured::of(&cur));
        // Nothing to carry over from: none of the old verdicts.
        let fresh = Baseline::next(&Baseline::default(), suites.clone(), &cur);
        assert_eq!(fresh, Baseline { suites, measured: Measured::of(&cur), ..Baseline::default() });
    }

    fn base(metrics: Metrics) -> Baseline {
        Baseline { suites: [("s".to_string(), metrics)].into(), ..Baseline::default() }
    }

    fn m(uncovered: u64, secs: f64) -> Metrics {
        Metrics { uncovered_lines: uncovered, test_seconds: secs, ..Default::default() }
    }

    #[test]
    fn a_trend_that_falls_is_an_improvement_and_a_suite_new_to_the_baseline_still_fails() {
        let cfg = CheckConfig::default();
        let v = check(&base(m(10, 10.0)), &measurement(m(8, 9.0), Some(0)), &cfg, None);
        assert!(v.ok, "{v:?}");
        let improved = [Bound::TestSeconds, Bound::UncoveredLines];
        assert_eq!(v.improved.iter().map(|c| c.metric).collect::<Vec<_>>(), improved);
        // A fall within float noise (1e-9) is no improvement.
        let v = check(&base(m(10, 10.0)), &measurement(m(10, 10.0 - 1e-9), Some(0)), &cfg, None);
        assert!(v.improved.is_empty(), "{v:?}");
        // A suite new to the baseline is recorded, but its failures still fail.
        let v = check(&Baseline::default(), &measurement(Metrics { failures: 1, ..m(1, 1.0) }, None), &cfg, None);
        assert_eq!((v.new_suites, v.violations.len()), (vec!["s".to_string()], 1));
        assert_eq!(v.test_seconds, [Trend::of("s", None, 1.0)]);
        assert_eq!(v.uncovered_lines, [Trend::of("s", None, 1.0)]);
    }

    /// `uncovered_lines` over the baseline fails nothing: the
    /// check is green and answers it, naming the uncovered spans that hold
    /// a line the change adds; one it falls within `coverage_slack` is not
    /// named, and the ratchet keeps the lower count, a drop counting only
    /// past the slack; `--loosen uncovered_lines` is refused with what a
    /// fix is.
    #[test]
    fn uncovered_lines_is_a_trend_that_names_the_changes_spans() {
        let cfg = CheckConfig::default();
        let span =
            |file: &str, start, end| Span { file: file.into(), start, end, lines: 2, function: None, hash: None };
        let mut more = measurement(m(14, 10.0), None);
        more.suites[0].uncovered = vec![span("a.rs", 3, 4), span("a.rs", 8, 9), span("b.rs", 1, 2)];
        let added: crate::landing::Lines =
            [("a.rs".to_string(), [(9, "x".to_string()), (20, "y".to_string())].into())].into();
        let held = Held { added, ..Held::default() };
        // Without a landing, no span is named.
        let v = check(&base(m(10, 10.0)), &more, &cfg, None);
        assert!(v.ok && v.uncovered_lines[0].new_spans.is_empty(), "{v:?}");
        let v = check(&base(m(10, 10.0)), &more, &cfg, Some(&held));
        assert!(v.ok && v.violations.is_empty() && v.improved.is_empty(), "{v:?}");
        assert_eq!(
            v.uncovered_lines,
            [Trend { new_spans: vec![span("a.rs", 8, 9)], ..Trend::of("s", Some(10.0), 14.0) }]
        );
        // Not risen: no span named, though the change adds one.
        let same = check(&base(m(14, 10.0)), &more, &cfg, Some(&held));
        assert!(same.uncovered_lines[0].new_spans.is_empty(), "{same:?}");
        let kept = |cur: u64| {
            ratchet(&base(m(10, 10.0)), &Baseline::default(), &measurement(m(cur, 10.0), None), &cfg, &[], None)
        };
        assert_eq!([14, 9, 8].map(|c| kept(c).unwrap().suites["s"].uncovered_lines), [10, 10, 8]);
        // Beside the bound, what was measured: the rise shows there.
        assert_eq!(
            kept(14).unwrap().measured["s"],
            Measured { uncovered_lines: 14, test_seconds: Some(10.0), untimed: None }
        );
        let f = crate::fault::of(
            ratchet(&base(m(10, 10.0)), &Baseline::default(), &more, &cfg, &[Bound::UncoveredLines], Some("x"))
                .unwrap_err(),
        );
        assert!(
            f[0].fault.contains("never loosened") && f[0].fix.contains("a test that only runs them is no fix"),
            "{f:?}"
        );
    }

    /// `test_seconds` far over the baseline fails nothing: the check is
    /// green and answers it; the ratchet keeps the lower time, and refuses
    /// to loosen what bounds nothing.
    #[test]
    fn test_seconds_is_a_trend_not_a_bound() {
        let cfg = CheckConfig::default();
        let slow = measurement(m(10, 100.0), None);
        let v = check(&base(m(10, 10.0)), &slow, &cfg, None);
        assert!(v.ok && v.violations.is_empty() && v.improved.is_empty(), "{v:?}");
        assert_eq!(v.test_seconds, [Trend::of("s", Some(10.0), 100.0)]);
        assert_eq!(
            ratchet(&base(m(10, 10.0)), &Baseline::default(), &slow, &cfg, &[], None).unwrap().suites["s"].test_seconds,
            10.0
        );
        let fast = measurement(m(10, 4.0), None);
        assert_eq!(
            ratchet(&base(m(10, 10.0)), &Baseline::default(), &fast, &cfg, &[], None).unwrap().suites["s"].test_seconds,
            4.0
        );
        let f = crate::fault::of(
            ratchet(&base(m(10, 10.0)), &Baseline::default(), &slow, &cfg, &[Bound::TestSeconds], Some("x"))
                .unwrap_err(),
        );
        assert!(f[0].fault.contains("never loosened") && f[0].fix.contains("--kind slow-test"), "{f:?}");
    }

    #[test]
    fn a_growth_violation_names_only_suites_that_grew_net() {
        let held = Held {
            growth_held: true,
            growth: 5,
            grown: [
                ("growing".into(), [("new.rs".into(), 5)].into()),
                ("even".into(), [("a.rs".into(), -1), ("b.rs".into(), 1)].into()),
            ]
            .into(),
            ..Held::default()
        };
        assert_eq!(growth_violation(&held, 4).unwrap().suite, "growing");
        assert!(growth_violation(&held, 5).is_none());
    }

    /// A landing that adds source lines or removes tests with no record
    /// fails the check as `unrecorded_mutants`, its fix naming the first
    /// line (or test) and what is
    /// missing; once held (no suite unrecorded), or with no landing, it
    /// passes, and it never counts as improved.
    #[test]
    fn a_landing_without_a_record_fails_as_unrecorded_mutants() {
        let cfg = CheckConfig::default();
        let ten = measurement(m(10, 10.0), None);
        let unrecorded = [("s".to_string(), crate::landing::Unrecorded { lines: 3, tests: 0, first: "a.rs:7".into() })];
        let held = |records: Vec<String>| Held {
            target: "origin/HEAD".into(),
            from: "abc".into(),
            lines: 3,
            records,
            unrecorded: unrecorded.clone().into(),
            ..Held::default()
        };
        let v = check(&base(m(10, 10.0)), &ten, &cfg, Some(&held(vec![])));
        assert!(!v.ok, "{v:?}");
        let u = &v.violations[0];
        assert_eq!(
            (v.violations.len(), u.metric, u.baseline, u.limit, u.current),
            (1, Bound::UnrecordedMutants, 0.0, 0.0, 3.0)
        );
        assert!(
            u.fix.starts_with(
                "the change adds 3 source line(s) since abc (origin/HEAD), the first at a.rs:7, and no record of its \
                 mutants: list the change's mutants"
            ),
            "{u:?}"
        );
        let v = check(&base(m(10, 10.0)), &ten, &cfg, Some(&held(vec!["r.json".into()])));
        assert!(
            v.violations[0].fix.contains("and no record of its mutants that names a picker other than its author: ")
        );
        // A removed test counts as a line does; with no line, the first test is named.
        let removed = crate::landing::Unrecorded { lines: 0, tests: 2, first: "t.rs:4: gone".into() };
        let only_tests = Held { unrecorded: [("s".to_string(), removed)].into(), ..held(vec![]) };
        let u = check(&base(m(10, 10.0)), &ten, &cfg, Some(&only_tests)).violations.remove(0);
        assert_eq!(u.current, 2.0);
        assert!(
            u.fix.starts_with("the change removes 2 test(s) since abc (origin/HEAD), the first at t.rs:4: gone,"),
            "{u:?}"
        );
        let recorded = Held { unrecorded: Default::default(), ..held(vec![]) };
        for h in [Some(&recorded), None] {
            let v = check(&base(m(10, 10.0)), &ten, &cfg, h);
            assert!(v.ok && v.violations.is_empty() && v.improved.is_empty(), "{v:?}");
        }
    }

    #[test]
    fn a_baseline_that_does_not_parse_is_restored_from_git() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()).unwrap(), Baseline::default());
        std::fs::create_dir_all(dir.path().join(".slimfit")).unwrap();
        std::fs::write(dir.path().join(FILE), "{").unwrap();
        let f = &crate::fault::of(load(dir.path()).unwrap_err())[0];
        assert!(f.fault.starts_with(".slimfit/baseline.json is not a baseline"), "{f:?}");
        assert!(f.fix.starts_with("restore it: `git checkout -- .slimfit/baseline.json`"), "{f:?}");
    }

    /// A test run inside `--mutants` holds no `test_seconds`: not checked,
    /// not ratcheted, not loosened, and no new suite's bound is set from it.
    #[test]
    fn a_test_run_inside_mutants_neither_checks_nor_moves_test_seconds() {
        let cfg = CheckConfig::default();
        let mut slow = measurement(m(10, 31.1), Some(0));
        slow.suites[0].untimed = true;
        let v = check(&base(m(10, 10.0)), &slow, &cfg, None);
        assert!(v.ok && v.improved.is_empty(), "{v:?}");
        assert_eq!((v.time_unchecked, v.test_seconds), (vec!["s".to_string()], vec![]));
        let mut fast = slow.clone();
        fast.suites[0].metrics.test_seconds = 1.0;
        for cur in [&slow, &fast] {
            assert_eq!(
                ratchet(&base(m(10, 10.0)), &Baseline::default(), cur, &cfg, &[], None).unwrap().suites["s"]
                    .test_seconds,
                10.0
            );
        }
        // What was measured says why it holds no time: not measured, not dropped unsaid.
        let measured =
            &ratchet(&base(m(10, 10.0)), &Baseline::default(), &slow, &cfg, &[], None).unwrap().measured["s"];
        assert_eq!((measured.test_seconds, measured.untimed.as_deref()), (None, Some(UNTIMED)));
        let refused = |b: &Baseline, loosen: &[Bound]| {
            let f = crate::fault::of(ratchet(b, &Baseline::default(), &slow, &cfg, loosen, None).unwrap_err());
            assert!(
                f[0].fault.contains("ran inside `--mutants`") && f[0].fix.contains("plain `slimfit check`"),
                "{f:?}"
            );
        };
        refused(&Baseline::default(), &[]);
        assert!(check(&base(m(10, 10.0)), &measurement(m(10, 31.1), None), &cfg, None).time_unchecked.is_empty());
    }

    /// Failing tests fail the check whatever the baseline records; once
    /// they pass that is a gain, which `ratchet` locks in; never loosened.
    #[test]
    fn failures_are_held_to_none_and_their_fix_is_a_gain() {
        let cfg = CheckConfig::default();
        let failing = base(Metrics { failures: 2, ..m(10, 10.0) });
        let mut one = measurement(Metrics { failures: 1, ..m(10, 10.0) }, None);
        let case = |id: &str, passed| crate::model::TestCase { id: id.into(), passed, ..Default::default() };
        one.suites[0].tests = vec![case("a::passes", true), case("a::fails", false)];
        let v = check(&failing, &one, &cfg, None);
        assert_eq!(v.violations.iter().map(|v| (v.metric, v.limit)).collect::<Vec<_>>(), [(Bound::Failures, 0.0)]);
        // The fix names the failing tests, and only those.
        assert!(v.violations[0].fix.starts_with("make these tests pass: a::fails; "), "{:?}", v.violations[0]);
        let fixed = measurement(m(10, 10.0), None);
        let v = check(&failing, &fixed, &cfg, None);
        assert_eq!(v.improved, [Change { suite: "s".into(), metric: Bound::Failures, baseline: 2.0, current: 0.0 }]);
        assert_eq!(ratchet(&failing, &Baseline::default(), &fixed, &cfg, &[], None).unwrap().suites["s"].failures, 0);
        let f = crate::fault::of(
            ratchet(&failing, &Baseline::default(), &fixed, &cfg, &[Bound::Failures], Some("x")).unwrap_err(),
        );
        assert!(f[0].fault.contains("never loosened") && f[0].fix.starts_with("make the failing tests pass"), "{f:?}");
    }

    /// No baseline keeps a mutant count: a survivor in the change fails the
    /// check, in a new suite too, until it is killed or loosened with a
    /// reason, which is recorded; every refusal is named at once with its
    /// fix; `unrecorded_mutants` is never loosened.
    #[test]
    fn the_changes_own_survivors_fail_until_loosened_with_a_reason() {
        let cfg = CheckConfig::default();
        let (b, two) = (base(m(10, 10.0)), measurement(m(10, 10.0), Some(2)));
        for b in [b.clone(), Baseline::default()] {
            let v = check(&b, &two, &cfg, None);
            assert_eq!(
                v.violations.iter().map(|v| (v.metric, v.limit, v.current)).collect::<Vec<_>>(),
                [(Bound::SurvivedMutants, 0.0, 2.0)]
            );
            assert!(ratchet(&b, &Baseline::default(), &two, &cfg, &[], None).is_err());
        }
        let fixes = |r: Result<Baseline>| -> Vec<String> {
            crate::fault::of(r.unwrap_err()).into_iter().map(|f| f.fix).collect()
        };
        let f = fixes(ratchet(&b, &Baseline::default(), &two, &cfg, &[], None));
        assert!(
            f[0].ends_with("or, if the rise is right, `slimfit ratchet --loosen survived_mutants --reason \"<why>\"`")
        );
        assert!(
            fixes(ratchet(&b, &Baseline::default(), &two, &cfg, &[Bound::SurvivedMutants], None))[0]
                .starts_with("add `--reason")
        );
        // Every refusal at once: each violated bound, and the missing reason.
        let worse = measurement(Metrics { failures: 1, ..m(12, 20.0) }, Some(2));
        let f = fixes(ratchet(&b, &Baseline::default(), &worse, &cfg, &[Bound::UncoveredLines], None));
        assert_eq!(f.len(), 4, "{f:?}");
        assert!(f[0].starts_with("make these tests pass") && !f[0].contains("--loosen failures"), "{f:?}");
        assert!(f[1].contains("--loosen survived_mutants") && f[2].starts_with("uncovered_lines is a trend"), "{f:?}");
        assert!(f[3].starts_with("add `--reason"), "{f:?}");
        let next =
            ratchet(&b, &Baseline::default(), &two, &cfg, &[Bound::SurvivedMutants], Some("equivalent")).unwrap();
        let l = &next.loosened[0];
        assert_eq!((l.metric, l.from, l.to, l.reason.as_str()), (Bound::SurvivedMutants, 0.0, 2.0, "equivalent"));
        let none = measurement(m(10, 10.0), Some(0));
        assert!(ratchet(&b, &Baseline::default(), &none, &cfg, &[], None).unwrap().loosened.is_empty());
        // A loosened bound that did not rise is not recorded as raised.
        let same = ratchet(&b, &Baseline::default(), &none, &cfg, &[Bound::SurvivedMutants], Some("x"));
        assert!(same.unwrap().loosened.is_empty());
        // Taken unloosened once the change loosened them, to at least as many: a loosening the start held does not.
        let plain = |base: &Baseline, start: &Baseline, m: &Measurement| ratchet(base, start, m, &cfg, &[], None);
        assert_eq!(plain(&next, &b, &two).unwrap(), next);
        assert!(plain(&b, &b, &two).is_err());
        assert!(plain(&next, &next, &two).is_err());
        assert!(plain(&next, &b, &measurement(m(10, 10.0), Some(3))).is_err());
        // Loosened again, whatever the reason, it converges: the change's loosening already holds it.
        let again = ratchet(&next, &b, &two, &cfg, &[Bound::SurvivedMutants], Some("equivalent")).unwrap();
        assert_eq!(again, next);
        let never = ratchet(&b, &Baseline::default(), &two, &cfg, &[Bound::UnrecordedMutants], Some("x")).unwrap_err();
        let f = crate::fault::of(never);
        assert!(
            f.iter().any(|f| f.fault.contains("never loosened")
                && f.fix.contains("`ringmaster start`")
                && f.fix.contains("nice -n 19 slimfit check --mutants <name>... --why <why>...")),
            "{f:?}"
        );
    }
}
