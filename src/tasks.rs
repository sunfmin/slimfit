//! Turning a measurement into work: one task at a time, cheapest and
//! safest kinds first, each with its evidence and the command that accepts it.

use crate::config::Config;
use crate::git;
use crate::keep::{KeepKind, Kept, KeptFile, KeptLevel, KeptSpan};
use crate::landing::{SuiteTree, Tree};
use crate::loc::Kind;
use crate::model::{Measurement, MutantStatus, ReachTest, Source, SuiteMeasurement, TestSource};
use crate::preset::Preset;
use crate::ratchet::{Baseline, Measured};
use crate::test_shape::Shape;
use anyhow::Result;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum, agent_help::Help)]
#[serde(rename_all = "kebab-case")]
pub enum TaskKind {
    /// A test fails. Fix it first; nothing else is measured honestly.
    #[value(verbatim_doc_comment)]
    FailingTest,
    /// The change adds source lines or removes tests and no record of its mutants: the gate's `check` fails until it does (see [what the gate holds](help:mutants-scope)). Ask a second agent to pick the listed mutants worth running, as many as the diff calls for, never yourself (see [the picker](help:picker)), run its picks, and ratchet with who picked; or record its why when none is worth one.
    #[value(verbatim_doc_comment)]
    PickMutants,
    /// The change adds more than `growth_allowance` source lines net and no growth record: the gate's `check` fails until it does. Cut what you can, then ask a second agent, never yourself, whether it could be smaller (see [the reviewer](help:reviewer)), do or answer what it names, and ratchet with its verdict.
    #[value(verbatim_doc_comment)]
    JustifyGrowth,
    /// Lines no test runs, in any suite: a line one suite runs is tested for every suite that counts its file, and a span part of which another suite runs is proposed for the rest; lines no suite runs are proposed once, by the first suite (in `slimfit.toml`'s order) that counts them. Each suite's `uncovered_lines` stays its own. No caller: delete them. A user path needs them: test it through its module's interface, with a fast test that asserts what the lines decide; a test that only runs them is no fix. A feature nobody uses: don't delete it, escalate: that is a product decision. Lines that run only against the real host or the real program, where a fast test could only run them: keep them (`slimfit keep <file>:<start>-<end>`). `uncovered_lines` is a trend, not a bound: these tasks, not `check`, are how it falls.
    #[value(verbatim_doc_comment)]
    Uncovered,
    /// Coverage proposes a test whose every source line another test runs too, some past both binaries' shared setup (a test of setup alone, such as one reading a shipped file, gives coverage no evidence), or whose lines mostly overlap another's. Overlap leaves out the lines more than {const:COMMON_LINES} of a test binary's tests run (its shared setup; a package or test file where tests have no binary), so two tests overlap by what they run past it. A task is one test file with every candidate whose test is in it, files with the most CPU seconds to save first: read the file once and decide each candidate as its `class` says: delete it (`asserts-contained`), merge its group into one table-driven test (`same-shape`), or by both tests' assertions delete it, merge the two, or keep it (`slimfit keep`) (`read`). Only where the test run records coverage per test ({const:PER_TEST}); runs no mutant, but a delete or a merge then owes picks over the lines the removed test ran (a `pick-mutants` task).
    #[value(verbatim_doc_comment)]
    RedundantTest,
    /// One test holds a large share of the suite's `test_seconds`, by its CPU time. Make it cheaper without testing less, or merge it into faster ones. A test whose time is what it checks (a real process, a real timeout, a real host program), so that cheaper would test less: keep it (`slimfit keep <test> --kind slow-test`).
    #[value(verbatim_doc_comment)]
    SlowTest,
    /// A trend rose past its noise (first-parent commits that wrote the baseline are its landings): over the suite's last landings (at most {const:TREND_LANDINGS} back, at least {const:TREND_MIN} of them), from the first to the last; or from its reference, the median of the {const:TREND_LANDINGS} landings from {const:TREND_DAYS} days before the last (from the oldest, in a shorter history), to the median of the last ones, so a slow climb no {const:TREND_LANDINGS} landings show is one too. The noise: `uncovered_lines` as measured by more than `coverage_slack`, `test_seconds` by more than {const:TIME_NOISE} (load moves CPU time nearly that far on an unchanged tree). The baseline keeps the lowest, so no `check` sees a run of rises: this task is how it shows, and no bound holds it. `evidence.landings` and `evidence.reference_landings` name them, `evidence.reference` and `evidence.now` the medians; `evidence.spans` the uncovered spans holding a line added since the first landing read, or `evidence.tests` the tests in files changed since, slowest first. Lower it as an `uncovered` or `slow-test` task says, or judge the risen level worth what it bought and accept it (`slimfit keep <suite>:<metric> --kind rising-trend`, `evidence.keep`): the task stays away until the trend rises past that level by its noise.
    #[value(verbatim_doc_comment)]
    RisingTrend,
    /// A mutant no test notices. Assert the behaviour through the interface with a fast test, or simplify the code away. A sampled one that is equivalent (no input tells the mutated code from the original, so no test can kill it): keep it (`slimfit keep --mutant <name>`). Its `evidence.source` says who chose it: `picker`, a second agent's pick of the change, from a `slimfit check --mutants <name>...` of this tree; `sampled`, drawn by `slimfit check --sample` from a promotion's range (see [the sample](help:sample)).
    #[value(verbatim_doc_comment)]
    SurvivingMutant,
    /// A big file that keeps changing: a proposal from size and churn, not a verdict. Load the codebase-design and improve-codebase-architecture skills and decide: design the deeper interface first, then move to it one passing step at a time; or keep it as it is (`slimfit keep <file>`).
    #[value(verbatim_doc_comment)]
    Deepen,
}

impl TaskKind {
    /// The command that must pass after a task of this kind is done.
    pub fn accept(self) -> &'static str {
        // Every kind's: the change it makes then picks its own mutants, as
        // any change that adds source lines does (a pick-mutants task).
        "slimfit check"
    }

    /// Every accept command, each once, in the order of the kinds.
    pub fn accepts() -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for k in <TaskKind as clap::ValueEnum>::value_variants() {
            if !out.contains(&k.accept()) {
                out.push(k.accept());
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub kind: TaskKind,
    pub suite: String,
    pub summary: String,
    pub files: Vec<String>,
    pub evidence: Value,
    pub steps: String,
    pub accept: String,
}

#[cfg(test)]
impl Task {
    /// A task of no substance.
    pub fn example() -> Self {
        let kind = TaskKind::FailingTest;
        Task {
            kind,
            suite: String::new(),
            summary: String::new(),
            files: vec![],
            evidence: Value::Null,
            steps: String::new(),
            accept: kind.accept().into(),
        }
    }
}

/// How many tasks of one kind in one suite `next --all` lists; the rest are
/// only counted.
pub const LISTED_PER_KIND: usize = 5;
/// As [`LISTED_PER_KIND`], for deepen tasks.
pub const LISTED_DEEPEN: usize = 3;
/// How far back in git history `deepen` counts a file's changes, in days.
pub const DEEPEN_DAYS: u32 = 90;

fn per_kind(kind: TaskKind) -> usize {
    if kind == TaskKind::Deepen { LISTED_DEEPEN } else { LISTED_PER_KIND }
}

/// The tasks worth listing: the first few of each kind in each suite, in
/// order. Count before capping: what is left is every task, not the list.
fn cap(tasks: Vec<Task>) -> Vec<Task> {
    let mut seen: BTreeMap<(String, TaskKind), usize> = BTreeMap::new();
    tasks
        .into_iter()
        .filter(|t| {
            let n = seen.entry((t.suite.clone(), t.kind)).or_default();
            *n += 1;
            *n <= per_kind(t.kind)
        })
        .collect()
}

/// What `slimfit next` answers (the GLOSSARY's task list).
pub struct TaskList {
    tasks: Vec<Task>,
    counts: BTreeMap<TaskKind, usize>,
    candidates: usize,
    notes: Vec<String>,
    next: &'static str,
}

/// The task list of measurement `m`, of `kind` alone when one is given.
pub fn next(
    repo: &Path,
    tree: &Tree,
    cfg: &Config,
    m: &Measurement,
    base: &Baseline,
    kind: Option<TaskKind>,
) -> Result<TaskList> {
    let mut list = all(repo, tree, cfg, m, base)?;
    let mut notes = Vec::new();
    list.retain(|t| kind.is_none_or(|k| t.kind == k));
    let mut counts = BTreeMap::new();
    for t in &list {
        *counts.entry(t.kind).or_insert(0) += 1;
    }
    if !m.with_mutants {
        notes.push(
            "mutants not measured: surviving-mutant tasks need `slimfit check --mutants <name>...` of this tree \
             first (your picks, at background priority); `slimfit next` then reads its survivors"
                .to_string(),
        );
    }
    for s in m.suites.iter().filter(|s| s.reach.as_ref().is_none_or(|r| r.lines.is_none())) {
        notes.push(format!(
            "{}: its test run records no coverage per test, so no redundant test can be proposed",
            s.suite
        ));
    }
    let next = match (list.is_empty(), m.with_mutants) {
        (false, _) => "do the task, then run its accept command, then `slimfit ratchet` and commit",
        (true, true) => "nothing left to do: the codebase is at its fittest by these measures",
        (true, false) => {
            "nothing left to do but what mutants would show: they run on a change, picked (`slimfit check --mutants`)"
        }
    };
    Ok(TaskList { candidates: candidates(&list), tasks: cap(list), counts, notes, next })
}

impl TaskList {
    /// Notes that `--sample` drew nothing: the sample runs at promotion now.
    pub fn sample_moved(&mut self) {
        self.notes.push(SAMPLE_MOVED.into());
    }

    /// Its JSON: every listed task (`all`), or the first and what remains.
    pub fn answer(self, all: bool) -> Value {
        let TaskList { tasks, counts, candidates, notes, next } = self;
        if all {
            json!({ "tasks": tasks, "counts": counts, "candidates": candidates, "notes": notes, "next": next })
        } else {
            json!({ "task": tasks.first(), "remaining": counts, "candidates": candidates, "notes": notes, "next": next })
        }
    }
}

fn all(repo: &Path, tree: &Tree, cfg: &Config, m: &Measurement, base: &Baseline) -> Result<Vec<Task>> {
    let held = crate::landing::hold(repo, cfg, tree, m.with_mutants)?;
    let mut out = pick_mutants(repo, tree, cfg, held.as_ref())?;
    out.extend(held.as_ref().and_then(|h| justify_growth(h, cfg.check.growth_allowance)));
    let landed = landed(repo);
    for (sc, s) in cfg.suites.iter().zip(&m.suites) {
        out.extend(of_measurement(s, sc.preset, base));
        out.extend(rising(repo, &cfg.check, s, &landed, &base.kept_levels));
        out.extend(deepen(repo, tree.suite(cfg, &sc.name)?, &base.kept_files));
    }
    out.sort_by_key(|t| t.kind);
    Ok(out)
}

/// The tasks a suite's measurement shows (everything but `deepen`, which
/// reads git history), less the untested spans and redundant tests `base`
/// keeps. `preset` is the suite's, which says what its coverage counts.
pub fn of_measurement(s: &SuiteMeasurement, preset: Preset, base: &Baseline) -> Vec<Task> {
    [failing(s), uncovered(s, preset, &base.kept_spans), redundant(s, &base.kept), slow(s, &base.kept), surviving(s)]
        .concat()
}

fn failing(s: &SuiteMeasurement) -> Vec<Task> {
    s.tests
        .iter()
        .filter(|t| !t.passed)
        .map(|t| Task {
            kind: TaskKind::FailingTest,
            suite: s.suite.clone(),
            summary: format!("{} fails", t.id),
            files: vec![],
            evidence: json!({ "test": t.id, "log": format!(".slimfit/out/{}/test.log", s.suite) }),
            steps: "Read the log, find why it fails, fix the code (or the test if the test is wrong). Nothing else is measured honestly until every test passes.".into(),
            accept: TaskKind::FailingTest.accept().into(),
        })
        .collect()
}

/// A task per suite whose change adds source lines or removes tests and no
/// record of its mutants (none due once `picked` ran: `ratchet` records
/// them), with what its tool lists of the change to pick from.
fn pick_mutants(repo: &Path, tree: &Tree, cfg: &Config, held: Option<&crate::landing::Held>) -> Result<Vec<Task>> {
    let unrecorded = held.map(|h| h.unrecorded.clone()).unwrap_or_default();
    if unrecorded.is_empty() {
        return Ok(vec![]);
    }
    let mut candidates = crate::measure::candidates(repo, cfg, tree)?;
    let removed = held.map(|h| h.removed_tests.clone()).unwrap_or_default();
    Ok(unrecorded
        .into_iter()
        .map(|(suite, u)| {
            let lines = u.lines as f64;
            let listed = BTreeMap::from([(suite.clone(), candidates.remove(&suite).unwrap_or_default())]);
            let files: BTreeSet<String> = listed[&suite].iter().map(|c| c.file.clone()).collect();
            let count = listed[&suite].len();
            let mut evidence = crate::listing::of(&listed, &removed, &[]).of_suite(&suite);
            evidence["lines"] = json!(lines);
            let what = match u.tests {
                0 => format!("adds {lines} source line(s)"),
                t => format!("adds {lines} source line(s) and removes {t} test(s)"),
            };
            Task {
                kind: TaskKind::PickMutants,
                summary: format!(
                    "the change {what} and no record of its mutants: have a second agent pick the few worth running, of {count}"
                ),
                suite,
                files: files.into_iter().collect(),
                evidence,
                steps: "Do not pick yourself: you wrote the change, so you would pick what your tests already hold. \
                     Ask a second agent, giving it only the goal (`slimfit help picker`), the change's diff and \
                     the listing (`removed_tests`, `candidates` and, grouped past the budget, `functions`: what \
                     `slimfit check --mutants` lists); in factorium, as `slimfit help factorium` \
                     says. It answers picks sized to the diff, spread over the files and functions of the change, each with a why, or why none is worth one. Run its picks at \
                     background priority: `factorium worker exclusive --background -- slimfit check --mutants \
                     <name>... --why <why>...` (outside factorium, `nice -n 19 slimfit check ...`). A survivor: assert \
                     what it changes with a fast test through the interface, or simplify the code; if it changes \
                     nothing observable, `slimfit ratchet --loosen survived_mutants --reason \"<why>\"`; one on a removed \
                     test's line (`removed`, indexes into `removed_tests`) is a test removed too many: put it back, or assert what it \
                     changes in the test it was merged into. Then \
                     `slimfit record-mutants --picker <its id> --author <yours>` writes the record; when it picked none, \
                     `slimfit record-mutants --no-mutants \"<its why>\" --picker <its id> --author <yours>`. Commit \
                     .slimfit/ with the change."
                    .into(),
                accept: TaskKind::PickMutants.accept().into(),
            }
        })
        .collect())
}

/// A task when the landing `h` adds more than `allowance` source lines net
/// and no growth record that names a reviewer other than its author, with
/// the files that grew most first.
fn justify_growth(h: &crate::landing::Held, allowance: u64) -> Option<Task> {
    if !h.growth_due(allowance) {
        return None;
    }
    let mut files: Vec<(&String, i64)> = h.grown.values().flatten().map(|(f, n)| (f, *n)).collect();
    files.sort_by_key(|(f, n)| (-n, f.to_string()));
    let suites: Vec<&str> = h.grown.keys().map(String::as_str).collect();
    Some(Task {
        kind: TaskKind::JustifyGrowth,
        suite: suites.join(", "),
        summary: format!(
            "the change adds {} source line(s) net, more than growth_allowance ({allowance}), and no growth record: \
             have a second agent judge whether it could be smaller",
            h.growth
        ),
        files: files.iter().filter(|(_, n)| *n > 0).map(|(f, _)| f.to_string()).collect(),
        evidence: json!({
            "lines": h.growth,
            "allowance": allowance,
            "from": h.from,
            "grown": files.iter().map(|(f, n)| json!({ "file": f, "lines": n })).collect::<Vec<_>>(),
        }),
        steps: format!(
            "Do not judge it yourself: you wrote the change, so you would find it all needed. So {}.",
            crate::growth::JUSTIFY_GROWTH
        ),
        accept: TaskKind::JustifyGrowth.accept().into(),
    })
}

/// A task per untested span of two lines or more, less those `kept`,
/// unchanged since. Where `preset`'s coverage counts only the test run's own
/// processes, the task says no more, and first looks for a test that starts
/// the built program (ADR 0024).
fn uncovered(s: &SuiteMeasurement, preset: Preset, kept: &[KeptSpan]) -> Vec<Task> {
    let (claim, first) = if preset.coverage_misses_programs_tests_start() {
        (
            "runs in no test's own process",
            "First look for a test that starts the built program and asserts what these lines decide (its \
             coverage counts only what runs in the test run's own processes, so a program a test starts runs \
             unseen). There is one: KEEP the span, naming it: `slimfit keep <file>:<start>-<end> --reason \
             \"run through the built program by <that test>\"`, then commit `.slimfit/baseline.json`. None: ",
        )
    } else {
        ("runs under no test", "")
    };
    s.untested
        .iter()
        .filter(|sp| sp.lines >= 2 && !kept.iter().any(|k| k.holds(&s.suite, sp)))
        .map(|sp| Task {
            kind: TaskKind::Uncovered,
            suite: s.suite.clone(),
            summary: format!(
                "{}:{}-{} ({} lines{}) {claim}",
                sp.file,
                sp.start,
                sp.end,
                sp.lines,
                sp.function.as_ref().map(|f| format!(", in {f}")).unwrap_or_default()
            ),
            files: vec![sp.file.clone()],
            evidence: json!(sp),
            steps: first.to_string()
                + "Find who calls this code. No caller on any user path: delete it, and whatever only it used. \
                    A user path needs it: add a test through the module's interface that asserts what these lines decide: \
                    the result or effect that would differ were they wrong (never test past the interface). \
                    A test that only runs the lines, asserting nothing they decide, is no fix: coverage would count it, \
                    and no bound holds you to coverage, so nothing is gained by it. \
                    The new test must be fast (milliseconds, no sleeps, network or process spawns): if only a slow test can reach the line, delete the code or escalate, never add the slow test. \
                    It is a product feature nobody seems to use: do not delete it; removing features is a product decision, so escalate with this evidence. \
                    KEEP it when a fast test could only run it, not assert what it decides (`slimfit keep --help` says when): \
                    `slimfit keep <file>:<start>-<end> --reason \"<why>\"` (this task's span), then commit `.slimfit/baseline.json`.",
            accept: TaskKind::Uncovered.accept().into(),
        })
        .collect()
}

/// Two tests overlap enough to be merge candidates when the lines both run
/// are at least this share of the lines either runs (ADR 0006).
pub const MERGE_OVERLAP: f64 = 0.8;

/// A line more than this share of a test binary's tests run is its shared
/// setup (a scenario's world, a daemon's tick): overlap is computed without
/// it (ADR 0006).
pub const COMMON_LINES: f64 = 0.5;

/// Redundant-test candidates from per-test coverage (ADR 0006): a test whose
/// lines are all run by another test too (when both run the same lines, the
/// slower of the two is proposed), or that shares at least [`MERGE_OVERLAP`]
/// of the lines either runs with another (the slower of the two is
/// proposed). Overlap is computed without the lines more than
/// [`COMMON_LINES`] of the test's binary's tests run, which shared setup makes, not what a
/// test checks; a subset is of all lines, but only of a test whose own lines (those past its binary's shared setup) the other test runs as its own too: a test of shared setup alone, such as reading a shipped file, is a subset of every test that reads it, and its lines say nothing of what it checks. Each is named once, with the other test it most overlaps,
/// never one of its own function ([`TestSource::place`]).
/// A task is one test file with every candidate in it, slowest first; the
/// files most seconds to save first. Coverage only proposes:
/// the steps decide by reading the assertions. A test kept, unchanged since,
/// is not proposed.
fn redundant(s: &SuiteMeasurement, kept: &[Kept]) -> Vec<Task> {
    let Some((reach, per_test)) = s.reach.as_ref().and_then(|r| Some((r, r.lines.as_ref()?))) else { return vec![] };
    let seconds = |id: &str| s.tests.iter().find(|t| t.id == id).map_or(0.0, |t| t.cpu);
    let ids: Vec<String> = reach.tests.iter().map(ReachTest::id).collect();
    // Each test, its binary, the (file, line)s it runs, and its CPU seconds.
    let lines: Vec<_> = ids
        .iter()
        .zip(&reach.tests)
        .zip(per_test)
        .map(|((t, rt), files)| {
            let ls: BTreeSet<(&str, u32)> =
                files.iter().flat_map(|(f, ls)| ls.iter().map(move |l| (f.as_str(), *l))).collect();
            (t, rt.binary.as_str(), ls, seconds(t))
        })
        .filter(|(_, _, ls, _)| !ls.is_empty())
        .map(|(t, bin, ls, secs)| ((t, ls, secs), bin))
        .collect();
    // Each test's own lines: those COMMON_LINES of its binary's tests or fewer run.
    let mut runs: HashMap<(&str, (&str, u32)), usize> = HashMap::new();
    let mut tests_of: HashMap<&str, usize> = HashMap::new();
    for ((_, ls, _), bin) in &lines {
        *tests_of.entry(*bin).or_default() += 1;
        for l in ls {
            *runs.entry((*bin, *l)).or_default() += 1;
        }
    }
    let own: Vec<BTreeSet<_>> = lines
        .iter()
        .map(|((_, ls, _), bin)| {
            let shared = COMMON_LINES * tests_of[bin] as f64;
            ls.iter().filter(|l| runs[&(*bin, **l)] as f64 <= shared).copied().collect()
        })
        .collect();
    let lines: Vec<_> = lines.into_iter().map(|(l, _)| l).collect();
    let at = |id: &str| reach.tests.iter().find(|t| t.id() == id);
    let places: HashMap<&String, _> =
        ids.iter().zip(&reach.tests).filter_map(|(id, t)| Some((id, t.source.as_ref()?.place()))).collect();
    // Per test file: the seconds its candidates would save, the other tests' files, and the candidates.
    type File = (f64, BTreeSet<String>, Vec<(f64, Value)>);
    let mut by_file: BTreeMap<String, File> = BTreeMap::new();
    for ((t, mine, secs), mine_own) in lines.iter().zip(&own) {
        if at(t).is_some_and(|rt| {
            kept.iter()
                .any(|k| k.keeps(KeepKind::RedundantTest, &s.suite, &rt.id(), rt.hash(), *secs, s.metrics.test_seconds))
        }) {
            continue;
        }
        let place = places.get(t);
        // The other test, of another function, with the most overlap; its share and whether it runs all of mine.
        let best = lines
            .iter()
            .zip(&own)
            .filter(|((o, _, _), _)| o != t && (place.is_none() || places.get(o) != place))
            .map(|((o, theirs, o_secs), theirs_own)| {
                let slower = (secs, t) > (o_secs, o);
                // A subset runs own lines of its own in common: one of only shared setup gives no evidence (slimfit#91).
                let both = mine_own.intersection(theirs_own).count();
                let within = both > 0 && mine.is_subset(theirs) && (mine.len() < theirs.len() || slower);
                // Own lines that only overlap: the pair is named once, by its slower test.
                let overlap = both < mine_own.len() && both < theirs_own.len() && slower;
                let union = mine_own.union(theirs_own).count();
                (o, if union == 0 { 0.0 } else { both as f64 / union as f64 }, within, overlap)
            })
            .filter(|(_, share, within, overlap)| *within || (*overlap && *share >= MERGE_OVERLAP))
            .map(|(o, share, within, _)| (o, share, within))
            .max_by(|a, b| (a.2, a.1).partial_cmp(&(b.2, b.1)).unwrap_or(std::cmp::Ordering::Equal).then(b.0.cmp(a.0)));
        let Some((other, share, within)) = best else { continue };
        let file = at(t).map(|rt| rt.source.as_ref().map_or(rt.binary.clone(), |src| src.file.clone()));
        let other_file = at(other).and_then(|rt| Some(rt.source.as_ref()?.file.clone()));
        let candidate = json!({
            "test": t,
            "other_test": other,
            "kind": if within { "subset" } else { "overlap" },
            "share": (share * 100.0).round() / 100.0,
            "seconds": secs,
            "lines": mine.len(),
        });
        let (total, others, candidates) = by_file.entry(file.unwrap_or_default()).or_default();
        *total += *secs;
        others.extend(other_file);
        candidates.push((*secs, candidate));
    }
    let mut files: Vec<_> = by_file.into_iter().collect();
    files.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(&b.0)));
    files
        .into_iter()
        .map(|(file, (total, others, mut candidates))| {
            candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut candidates: Vec<Value> = candidates.into_iter().map(|(_, c)| c).collect();
            let groups = classify(&file, &mut candidates, |id| at(id)?.source.as_ref());
            let files = std::iter::once(file.clone()).chain(others.into_iter().filter(|f| *f != file)).collect();
            Task {
                kind: TaskKind::RedundantTest,
                suite: s.suite.clone(),
                summary: format!(
                    "{file}: {} test(s) another test runs over, {total:.2}s of CPU to save",
                    candidates.len()
                ),
                files,
                evidence: json!({
                    "file": file,
                    "seconds": (total * 1000.0).round() / 1000.0,
                    "candidates": candidates,
                    "groups": groups,
                }),
                steps: "Coverage only proposes; each candidate's `class` says how it is decided. Read the file once and decide every candidate in it. \
                        `asserts-contained`: DELETE `test`: every statement it makes, its assertions and their setup, is in its `other_test` as it is written, which runs every line it runs. \
                        `same-shape`: MERGE its group (`evidence.groups[group]`) into one table-driven test: the tests differ only in the literals each row names, \
                        so the table's rows are those literals and its body the tests' body with each row's literal in their place; each row fails with its own name; rows of the same literals are one case, kept once, still run on everything (each store, each backend) its tests ran it on. \
                        `read`: the assertions decide. For \
                        each: for every assertion of its `test`, find the assertion in its `other_test` (or another test you name) that \
                        checks the same outcome on the same setup. Then do one: \
                        DELETE `test` when every assertion maps (put the mapping in the commit message). \
                        MERGE when some assertion does not map but the two build compatible setups: fold the unmapped assertions, and the setup they need, \
                        into one test, or turn both into one test over a table of cases, so the setup is paid once; the merged test keeps every \
                        assertion of both, each failing with its own message, and the commit message lists where each assertion went. \
                        KEEP both when the setups conflict (folding one changes what the other checks) or a merge would hide which behaviour failed, \
                        so `test` is not proposed again until its text changes. \
                        Decide every candidate first, then record every KEEP of the file in one call, before changing a test: \
                        `slimfit keep <test>... --reason \"<why>\"...` (one `--reason` per test, in order). The tree is the one this task was measured on, \
                        so it reads the cached measurement and runs no test: run it directly, not through `factorium worker exclusive` (only a tree changed \
                        since the measurement makes it measure, and its answer's `measurement` says which it did). \
                        Then, in this order, measuring the whole suite only where it says: change the tests; run the changed file's \
                        tests with the project's own test command (plain and fast, not slimfit); a delete or a merge removes a test, \
                        so the change owes picks over the lines it ran, run against the tests left (a `pick-mutants` task): a survivor \
                        is a test removed too many: put it back, or assert what it changes in the merged test; `slimfit ratchet`; \
                        commit; the gate. The gate's `slimfit check` verdict is the accept: no test fails, no `new_spans` (a line the \
                        change left uncovered), and after a merge `test_seconds` falls. Do not run a separate `slimfit check` before \
                        the gate: the gate repeats it. The ratchet comes before the gate, so the gate's tree is the one that lands. \
                        Where no gate runs `slimfit check`, run it once yourself, after the commit."
                    .into(),
                accept: TaskKind::RedundantTest.accept().into(),
            }
        })
        .collect()
}

/// Sets the `class` of each of `file`'s `candidates` (slimfit#88), from the
/// tests' sources (`source`): `asserts-contained`, a subset that asserts and
/// whose every statement (its assertions, and the setup they check) its
/// `other_test` makes too, as written; else `same-shape`, its body that of
/// another test of the file but for literals (another candidate, or one's
/// `other_test`), with `group`, its group's index in the answer: each group,
/// of two functions or more, the rows of one table-driven test, a test and the literals that differ
/// between its rows; else `read`.
fn classify<'a>(file: &str, candidates: &mut [Value], source: impl Fn(&str) -> Option<&'a TestSource>) -> Vec<Value> {
    let shape = |id: &Value| source(id.as_str().unwrap_or_default())?.shape.as_ref();
    let contained = |c: &Value| {
        let (Some(mine), Some(theirs)) = (shape(&c["test"]), shape(&c["other_test"])) else { return false };
        // An assertion alone may hold on another setup: guild's doctor asserts no `behind_hub` of a hub, and of a machine.
        let within = mine.statements.iter().all(|s| theirs.statements.contains(s));
        c["kind"] == "subset" && !mine.asserts.is_empty() && within
    };
    for c in candidates.iter_mut() {
        c["class"] = json!(if contained(c) { "asserts-contained" } else { "read" });
    }
    // The file's tests by body, but those deleted: each candidate's, then its other test's.
    let deleted: Vec<&Value> = candidates.iter().filter(|c| c["class"] != "read").map(|c| &c["test"]).collect();
    let mut groups: Vec<(&str, Vec<(&Value, &Shape)>)> = Vec::new();
    let place = |id: &Value| source(id.as_str().unwrap_or_default()).map(TestSource::place);
    for c in candidates.iter().filter(|c| c["class"] == "read") {
        for id in [&c["test"], &c["other_test"]] {
            let here = source(id.as_str().unwrap_or_default()).filter(|s| s.file == file);
            let Some(s) = here.and_then(|s| s.shape.as_ref()).filter(|_| !deleted.contains(&id)) else { continue };
            match groups.iter_mut().find(|(body, _)| *body == s.body) {
                Some((_, rows)) if rows.iter().any(|(t, _)| *t == id) => {}
                Some((_, rows)) => rows.push((id, s)),
                None => groups.push((&s.body, vec![(id, s)])),
            }
        }
    }
    groups.retain(|(_, rows)| rows.iter().any(|(t, _)| place(t) != place(rows[0].0)));
    let tables: Vec<(Vec<Value>, Value)> = groups
        .into_iter()
        .map(|(_, rows)| {
            let first = &rows[0].1.literals;
            let differ: Vec<usize> =
                (0..first.len()).filter(|&k| rows.iter().any(|(_, s)| s.literals[k] != first[k])).collect();
            let ids = rows.iter().map(|(t, _)| (*t).clone()).collect();
            let rows = rows.iter().map(
                |(t, s)| json!({ "test": t, "literals": differ.iter().map(|k| &s.literals[*k]).collect::<Vec<_>>() }),
            );
            (ids, Value::Array(rows.collect()))
        })
        .collect();
    for c in candidates.iter_mut() {
        if let Some(g) = tables.iter().position(|(ids, _)| ids.contains(&c["test"])) {
            c["class"] = json!("same-shape");
            c["group"] = json!(g);
        }
    }
    tables.into_iter().map(|(_, rows)| rows).collect()
}

/// How many redundant-test candidates `tasks` hold, over all their files.
fn candidates(tasks: &[Task]) -> usize {
    let of = |t: &Task| t.evidence["candidates"].as_array().map_or(0, Vec::len);
    tasks.iter().filter(|t| t.kind == TaskKind::RedundantTest).map(of).sum()
}

/// A task per test that takes a large share of the suite's CPU time, less
/// those `kept` as slow, unchanged and their share of it not much larger.
fn slow(s: &SuiteMeasurement, kept: &[Kept]) -> Vec<Task> {
    let total = s.metrics.test_seconds;
    let reach = s.reach.as_ref().map_or(&[][..], |r| &r.tests);
    let held = |id: &str, cpu| {
        let hash = reach.iter().find(|rt| rt.id() == id).and_then(ReachTest::hash);
        kept.iter().any(|k| k.keeps(KeepKind::SlowTest, &s.suite, id, hash, cpu, total))
    };
    let mut tests: Vec<_> =
        s.tests.iter().filter(|t| t.cpu >= 0.5 && t.cpu >= total * 0.05 && !held(&t.id, t.cpu)).collect();
    tests.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    tests
        .into_iter()
        .map(|t| Task {
            kind: TaskKind::SlowTest,
            suite: s.suite.clone(),
            summary: format!("{} takes {:.2}s of CPU of {:.2}s", t.id, t.cpu, total),
            files: vec![],
            evidence: json!({ "test": t.id, "seconds": t.cpu, "suite_seconds": total }),
            steps: "Find where the time goes (sleeps, real network or disk, process spawns, large fixtures, repeated setup). \
                    Make it cheaper without testing less: shrink the input, share setup, replace a slow dependency with an in-memory adapter at an existing seam. \
                    If it overlaps faster tests, merge or delete it. \
                    KEEP it when its time is what it checks (a real process, a real timeout, a real host program), so making it cheaper would test less (`slimfit keep --help` says when): \
                    `slimfit keep <test> --kind slow-test --reason \"<what its time checks>\"` (this task's `test`), then commit `.slimfit/baseline.json`."
                .into(),
            accept: TaskKind::SlowTest.accept().into(),
        })
        .collect()
}

/// How many landings back a rising trend is looked for.
pub const TREND_LANDINGS: usize = 5;
/// The fewest landings a rising trend is read from: a rise over fewer is
/// the change's own, which its `check` answers.
pub const TREND_MIN: usize = 3;
/// How far `test_seconds` may rise over the landings, as a share of the
/// first, before it is a task: past what load moved the CPU time of an
/// unchanged tree (to 51% over its baseline, the most seen).
pub const TIME_NOISE: f64 = 0.6;
/// How many days back a trend's reference is read (ADR 0019): the
/// median of the [`TREND_LANDINGS`] landings from then, against the median
/// of the last ones, so a slow climb no five landings show is a task.
pub const TREND_DAYS: i64 = 14;
/// The trends a rising-trend task reads, and a keep can accept a level of.
pub const TREND_METRICS: [&str; 2] = ["uncovered_lines", "test_seconds"];

/// A landing: a first-parent commit that wrote the baseline, and what the
/// measurement it was written from measured of each suite.
struct Landed {
    commit: String,
    date: String,
    subject: String,
    measured: BTreeMap<String, Measured>,
}

impl Landed {
    /// What it measured of `metric` (one of [`TREND_METRICS`]) in `suite`.
    fn value(&self, suite: &str, metric: &str) -> Option<f64> {
        let m = self.measured.get(suite)?;
        if metric == "test_seconds" { m.test_seconds } else { Some(m.uncovered_lines as f64) }
    }

    fn json(&self, v: f64) -> Value {
        json!({ "commit": self.commit, "date": self.date, "subject": self.subject, "value": v })
    }
}

/// The landings a trend is read from, each oldest first: the last
/// [`TREND_LANDINGS`] of HEAD, and the reference's, the first
/// [`TREND_LANDINGS`] that measured from the last one [`TREND_DAYS`] before
/// the newest (from the oldest, when none is that old).
#[derive(Default)]
struct Landings {
    recent: Vec<Landed>,
    reference: Vec<Landed>,
}

/// HEAD's [`Landings`], each landing's baseline read from git only when it
/// is one of them.
fn landed(repo: &Path) -> Landings {
    let args = ["log", "--first-parent", "--format=%H%x09%ct%x09%cs%x09%s", "--", crate::ratchet::FILE];
    let log = git::run(repo, &args).unwrap_or_default();
    let log: Vec<(&str, i64, &str, &str)> = log
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\t');
            Some((f.next()?, f.next()?.parse().ok()?, f.next()?, f.next().unwrap_or_default()))
        })
        .collect();
    let read = |&(commit, _, date, subject): &(&str, i64, &str, &str)| {
        let text = git::run(repo, &["show", &format!("{commit}:{}", crate::ratchet::FILE)]).ok()?;
        let b: Value = serde_json::from_str(&text).ok()?;
        let measured = serde_json::from_value(b.get("measured")?.clone()).ok()?;
        Some(Landed { commit: commit[..12].into(), date: date.into(), subject: subject.into(), measured })
    };
    let Some(&(_, newest, ..)) = log.first() else { return Landings::default() };
    let mut recent: Vec<Landed> = log.iter().take(TREND_LANDINGS).filter_map(read).collect();
    recent.reverse();
    let back = log.iter().position(|l| l.1 <= newest - TREND_DAYS * 86_400).unwrap_or(log.len() - 1);
    let reference = log[..=back].iter().rev().filter_map(read).take(TREND_LANDINGS).collect();
    Landings { recent, reference }
}

/// The median of `values`, `None` when there are none.
fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    (n > 0).then(|| (values[(n - 1) / 2] + values[n / 2]) / 2.0)
}

/// A trend of one suite as read over its landings: its last landings', its
/// reference's, and the level it is held to past its noise.
struct Read<'a> {
    metric: &'static str,
    recent: Vec<(&'a Landed, f64)>,
    reference: Vec<(&'a Landed, f64)>,
    /// The median of `recent`: the level the trend stands at.
    now: f64,
    /// The median of `reference`, when any landing of it measured the metric.
    then: Option<f64>,
    /// The level a keep accepted, if any.
    accepted: Option<f64>,
}

impl<'a> Read<'a> {
    fn of(landings: &'a Landings, suite: &str, metric: &'static str, kept: &[KeptLevel]) -> Read<'a> {
        let of = |ls: &'a [Landed]| -> Vec<(&'a Landed, f64)> {
            ls.iter().filter_map(|l| Some((l, l.value(suite, metric)?))).collect()
        };
        let (recent, reference) = (of(&landings.recent), of(&landings.reference));
        let now = median(recent.iter().map(|r| r.1).collect()).unwrap_or_default();
        let then = median(reference.iter().map(|r| r.1).collect());
        Read { metric, recent, reference, now, then, accepted: KeptLevel::of(kept, suite, metric) }
    }

    /// What a value read against `from` must pass to be a rise: past the
    /// noise of the higher of `from` and an accepted level.
    fn past(&self, check: &crate::config::CheckConfig, from: f64) -> f64 {
        let from = self.accepted.map_or(from, |l| from.max(l));
        if self.metric == "test_seconds" { from * (1.0 + TIME_NOISE) } else { from + check.coverage_slack as f64 }
    }
}

/// The level of `metric` in `suite` a rising-trend task reads now: the
/// higher of its last landings' median and the last landing's value;
/// `None` when no landing measured it.
pub fn level(repo: &Path, suite: &str, metric: &'static str) -> Option<f64> {
    let landings = landed(repo);
    let read = Read::of(&landings, suite, metric, &[]);
    Some(read.now.max(read.recent.last()?.1))
}

/// Each trend of each suite as `report` shows it beside `measured`: the
/// reference it is read against and the level it stands at.
pub fn trends(repo: &Path, cfg: &Config, kept: &[KeptLevel]) -> BTreeMap<String, BTreeMap<&'static str, Value>> {
    let landings = landed(repo);
    let mut out = BTreeMap::new();
    for sc in &cfg.suites {
        let suite = &sc.name;
        let mut of = BTreeMap::new();
        for metric in TREND_METRICS {
            let read = Read::of(&landings, suite, metric, kept);
            let (Some(then), false) = (read.then, read.recent.is_empty()) else { continue };
            let (past, accepted) = (read.past(&cfg.check, then), read.accepted);
            let commits: Vec<&str> = read.reference.iter().map(|(l, _)| l.commit.as_str()).collect();
            let since = read.reference.first().map(|(l, _)| l.date.as_str());
            of.insert(
                metric,
                json!({ "reference": then, "since": since, "reference_landings": commits, "now": read.now, "past": past, "accepted": accepted }),
            );
        }
        out.insert(suite.clone(), of);
    }
    out
}

/// The suite's trends that rose past their noise over its last landings
/// (the first to the last), or from its reference to its last landings
/// (median to median): a task each, less those `kept` at a level not risen past.
fn rising(
    repo: &Path,
    check: &crate::config::CheckConfig,
    s: &SuiteMeasurement,
    landings: &Landings,
    kept: &[KeptLevel],
) -> Vec<Task> {
    let mut out = Vec::new();
    for metric in TREND_METRICS {
        let time = metric == "test_seconds";
        let read = Read::of(landings, &s.suite, metric, kept);
        let values = &read.recent;
        let (Some(&(first, from)), Some(&(last, to))) = (values.first(), values.last()) else { continue };
        if values.len() < TREND_MIN {
            continue;
        }
        let short = to > read.past(check, from) + 1e-9;
        let long = read.then.filter(|&then| read.now > read.past(check, then) + 1e-9);
        if !short && long.is_none() {
            continue;
        }
        // What grew: what the landings after the first read added.
        let since = match (short, read.reference.first()) {
            (false, Some((r, _))) => *r,
            _ => first,
        };
        let patch = git::diff(repo, &since.commit, "HEAD", ".", &[]).unwrap_or_default();
        let added = crate::landing::added_lines(&patch, "");
        let (grew, files) = if time { grown_tests(s, &added) } else { grown_spans(s, &added) };
        let landings: Vec<Value> = values.iter().map(|(l, v)| l.json(*v)).collect();
        let reference: Vec<Value> = read.reference.iter().map(|(l, v)| l.json(*v)).collect();
        let (key, kind) = if time { ("tests", "slow-test") } else { ("spans", "uncovered") };
        let summary = match long {
            Some(then) if !short => format!(
                "{metric} rose from {then} (median of {} landings from {}) to {} (median of the last {}), past its noise over more than {TREND_LANDINGS} landings",
                read.reference.len(),
                since.date,
                read.now,
                values.len()
            ),
            _ => format!(
                "{metric} rose from {from} to {to} over the last {} landings, {} to {}",
                values.len(),
                first.commit,
                last.commit
            ),
        };
        let keep = format!("{}:{metric}", s.suite);
        out.push(Task {
            kind: TaskKind::RisingTrend,
            suite: s.suite.clone(),
            summary,
            files,
            evidence: json!({
                "metric": metric, "from": from, "to": to, "landings": landings,
                "reference": read.then, "reference_landings": reference, "now": read.now,
                "keep": keep, key: grew,
            }),
            steps: format!(
                "No bound holds {metric}, so this is how a run of rises shows. Read the landings in \
                 `evidence.landings` and `evidence.reference_landings` (`git show <commit>`; `git log` between them): \
                 which brought the rise, and what it bought. Then lower it where `evidence.{key}` points, as a \
                 `{kind}` task's steps say ({}). Or judge the risen level worth what it bought and accept it: \
                 `slimfit keep {keep} --kind rising-trend --reason \"<what the rise bought>\"`, then commit \
                 `.slimfit/baseline.json`; the task stays away until the trend rises past that level by its noise.",
                if time {
                    "make each test cheaper without testing less, or merge it into faster ones"
                } else {
                    "a fast test through the module's interface that asserts what the lines decide, or delete the \
                     lines nothing needs; a test that only runs them is no fix"
                }
            ),
            accept: TaskKind::RisingTrend.accept().into(),
        });
    }
    out
}

/// The uncovered spans holding a line of `added`, and their files.
fn grown_spans(s: &SuiteMeasurement, added: &crate::landing::Lines) -> (Value, Vec<String>) {
    let spans: Vec<_> = s.uncovered.iter().filter(|sp| sp.holds_any(added)).collect();
    let files: BTreeSet<String> = spans.iter().map(|sp| sp.file.clone()).collect();
    (json!(spans), files.into_iter().collect())
}

/// The tests in the files `added` changes, slowest first (every test when
/// the test run records no test's file), the first [`LISTED_PER_KIND`].
fn grown_tests(s: &SuiteMeasurement, added: &crate::landing::Lines) -> (Value, Vec<String>) {
    let file = |id: &str| {
        let t = s.reach.as_ref()?.tests.iter().find(|t| t.id() == id)?;
        Some(t.source.as_ref()?.file.clone())
    };
    let known = s.reach.is_some();
    let mut tests: Vec<_> =
        s.tests.iter().filter(|t| !known || file(&t.id).is_some_and(|f| added.contains_key(&f))).collect();
    tests.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    tests.truncate(LISTED_PER_KIND);
    let files: BTreeSet<String> = tests.iter().filter_map(|t| file(&t.id)).collect();
    let tests: Vec<Value> = tests.iter().map(|t| json!({ "test": t.id, "seconds": t.cpu })).collect();
    (json!(tests), files.into_iter().collect())
}

fn surviving(s: &SuiteMeasurement) -> Vec<Task> {
    let mut by_file: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for m in s.mutants.iter().filter(|m| m.status == MutantStatus::Survived) {
        by_file.entry(&m.file).or_default().push(json!({ "line": m.line, "mutant": m.description }));
    }
    survivors(&s.suite, by_file, Source::Picker)
}

/// How a sampled survivor's steps can end: in KEEP.
const KEEP_EQUIVALENT: &str = " KEEP it when it is equivalent: no input tells the mutated code from the original (`<` to `<=` on a bound that can never be equal), so no test can kill it and no code is left to delete (`slimfit keep --help` says when): \
     `slimfit keep --mutant '<name>' --reason \"<why no input tells them apart>\"` (the survivor's `name`), then commit `.slimfit/baseline.json`.";

/// The surviving-mutant tasks of `by_file`'s survivors (each with its
/// `line` and `mutant`) chosen by `source`: one per file, most first.
fn survivors(suite: &str, by_file: BTreeMap<&str, Vec<Value>>, source: Source) -> Vec<Task> {
    let mut files: Vec<_> = by_file.into_iter().collect();
    files.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)));
    files
        .into_iter()
        .map(|(file, ms)| Task {
            kind: TaskKind::SurvivingMutant,
            suite: suite.to_string(),
            summary: format!("{} mutants survive in {file} ({})", ms.len(), json!(source).as_str().unwrap_or_default()),
            files: vec![file.to_string()],
            evidence: json!({ "source": source, "survivors": ms }),
            steps: format!(
                "For each survivor: the change it makes is behaviour no test checks. If the behaviour matters, add an assertion through the module's interface that the mutant breaks. \
                 If it does not matter, the code is more than it needs to be: simplify it until the mutant cannot exist. \
                 The new assertion must be fast: add it to a fast test, never a slow one; if only a slow test could catch the mutant, simplify the code instead.{}",
                if source == Source::Sampled { KEEP_EQUIVALENT } else { "" }
            ),
            accept: TaskKind::SurvivingMutant.accept().into(),
        })
        .collect()
}

/// A sample's survivors, less those kept as equivalent, as `sampled`
/// surviving-mutant tasks. No bound holds them.
pub fn sampled(s: &crate::measure::sample::Sampled) -> Vec<Task> {
    let mut out = Vec::new();
    for (suite, drawn) in &s.sample.drawn {
        let mut by_file: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for d in drawn.iter().filter(|d| d.outcome == Some(MutantStatus::Survived) && !s.is_equivalent(suite, d)) {
            let Some((_, c)) = s.candidates.iter().find(|(x, c)| x == suite && c.name == d.name) else { continue };
            let mutant = c.name.splitn(4, ':').nth(3).map_or(c.name.as_str(), str::trim);
            by_file.entry(&c.file).or_default().push(json!({ "line": c.line, "mutant": mutant, "name": c.name }));
        }
        out.extend(survivors(suite, by_file, Source::Sampled));
    }
    out
}

/// What `next --sample` notes: it draws nothing, the sample runs at promotion.
pub const SAMPLE_MOVED: &str = "`--sample` draws nothing here: the sample runs at promotion, over its range \
     (`slimfit check --sample <N> --target <mutants_target>`), and a repo without `[check] mutants_target` has none \
     (see `slimfit help sample`)";

/// The suite that counts `path` (relative to the repo) as an existing
/// source file, the first of several, with its prod lines.
pub fn source_suite(tree: &Tree, cfg: &Config, path: &str) -> Result<Option<(String, u64)>> {
    for sc in &cfg.suites {
        if let Some(l) = tree.suite(cfg, &sc.name)?.source_lines(path) {
            return Ok(Some((sc.name.clone(), l.prod)));
        }
    }
    Ok(None)
}

/// How many commits changed `file`: in the last [`DEEPEN_DAYS`], and ever.
pub fn churn(repo: &Path, file: &str) -> (u64, u64) {
    let count = |args: &[&str]| {
        let out = git::run(repo, &[&["log", "--no-merges", "--format=%H"], args, &["--", file]].concat());
        out.unwrap_or_default().lines().count() as u64
    };
    (count(&[&format!("--since={DEEPEN_DAYS}.days")]), count(&[]))
}

/// Source files that keep changing and are big: where a deeper module pays
/// off soonest. A file kept as it is (`kept`) is not proposed until it has
/// grown or churned past the verdict's thresholds.
fn deepen(repo: &Path, st: &SuiteTree, kept: &[KeptFile]) -> Vec<Task> {
    let suite = &st.suite.name;
    let log =
        git::run(repo, &["log", &format!("--since={DEEPEN_DAYS}.days"), "--no-merges", "--format=", "--name-only"])
            .unwrap_or_default();
    let mut changes: BTreeMap<&str, u64> = BTreeMap::new();
    for f in log.lines().filter(|l| !l.is_empty()) {
        if st.kind(f) == Some(Kind::Source) {
            *changes.entry(f).or_default() += 1;
        }
    }
    let mut hot = Vec::new();
    for (f, n) in changes.into_iter().filter(|(_, n)| *n >= 5) {
        let Some(lines) = st.source_lines(f).map(|l| l.prod) else { continue };
        // Only a file with a verdict pays for counting its whole history.
        let held = || kept.iter().filter(|k| k.file == f).any(|k| k.holds(f, lines, churn(repo, f).1));
        if lines >= 100 && !held() {
            hot.push((f.to_string(), n, lines));
        }
    }
    hot.sort_by_key(|(f, n, l)| (std::cmp::Reverse(n * l), f.clone()));
    hot
        .into_iter()
        .map(|(f, n, l)| Task {
            kind: TaskKind::Deepen,
            suite: suite.to_string(),
            summary: format!("{f}: {l} lines, changed in {n} commits in {DEEPEN_DAYS} days"),
            files: vec![f.clone()],
            evidence: json!({ "file": f, "prod_lines": l, "commits_90d": n }),
            steps: "Size and churn only propose; the module decides. Load the codebase-design and improve-codebase-architecture skills. Look at the module this file belongs to: \
                    shallow interfaces, pass-through functions, one concept spread over many small modules, tests that reach past the interface. Then do one: \
                    CHANGE it: write the deeper interface down first (GLOSSARY names, ADR if it settles a trade-off), then move to it one step per commit, each step passing the accept command. \
                    KEEP it when it is already deep enough and nothing is worth changing: record why with `slimfit keep <file> --reason \"<why>\"` and commit \
                    `.slimfit/baseline.json`; `slimfit keep --help` says when it is proposed again."
                .into(),
            accept: TaskKind::Deepen.accept().into(),
        })
        .collect()
}

#[cfg(test)]
mod t {
    use super::*;
    use crate::model::{Metrics, TestCase};

    #[test]
    fn cap_keeps_the_first_few_of_each_kind_in_each_suite() {
        let task = |suite: &str, kind| Task { kind, suite: suite.into(), ..Task::example() };
        let mut all = Vec::new();
        for suite in ["a", "b"] {
            all.extend((0..7).map(|_| task(suite, TaskKind::Uncovered)));
            all.extend((0..4).map(|_| task(suite, TaskKind::Deepen)));
        }
        let kept = cap(all);
        let n = |suite: &str, kind| kept.iter().filter(|t| t.suite == suite && t.kind == kind).count();
        assert_eq!((n("a", TaskKind::Uncovered), n("a", TaskKind::Deepen)), (5, 3));
        assert_eq!((n("b", TaskKind::Uncovered), n("b", TaskKind::Deepen)), (5, 3));
    }

    fn suite(tests: impl IntoIterator<Item = (&'static str, f64, Vec<u32>)>) -> SuiteMeasurement {
        let mut reach = crate::model::Reach { lines: Some(vec![]), ..Default::default() };
        let mut cases = Vec::new();
        for (line, (id, secs, lines)) in (1..).zip(tests) {
            // `binary::name`, or a name alone, in binary `t`; each its own function.
            let (binary, name) = id.split_once("::").unwrap_or(("t", id));
            let source =
                crate::model::TestSource { file: format!("tests/{name}.rs"), line, hash: "h".into(), shape: None };
            reach.tests.push(ReachTest { binary: binary.into(), name: name.into(), source: Some(source) });
            reach.lines.as_mut().unwrap().push([("a.rs".to_string(), lines.into_iter().collect())].into());
            cases.push(TestCase { id: format!("{binary}::{name}"), seconds: 0.0, passed: true, cpu: secs });
        }
        SuiteMeasurement {
            suite: "s".into(),
            metrics: Metrics::default(),
            tests: cases,
            uncovered: vec![],
            lines: Default::default(),
            untested: vec![],
            mutants: vec![],
            reach: Some(reach),
            mutated: None,
            command_seconds: 0.0,
            startup_seconds: 0.0,
            untimed: false,
        }
    }

    /// A big file that keeps changing is proposed, but not when it is test
    /// code (a file some other file declares `#[cfg(test)] mod x;`); kept,
    /// it is not, until its prod lines grow by KEPT_GROWTH or as many commits
    /// change it again as made it a candidate. One `keep` answers every suite
    /// that counts the file, whichever suite its verdict names, and replaces
    /// every earlier verdict on it.
    #[test]
    fn a_kept_file_returns_once_it_grows_or_churns_past_the_verdict() {
        use crate::measure::t::git;
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q"]);
        let mut cfg = Config::one("s", crate::preset::Preset::Rust);
        cfg.suites.extend(Config::one("twin", crate::preset::Preset::Rust).suites);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src/main.rs"), "#[cfg(test)]\nmod fixtures;\nfn main() {}\n").unwrap();
        let commit = |lines: usize, note: &str| {
            let body: String = (0..lines).map(|i| format!("pub const C{i}: u8 = {};\n", note.len())).collect();
            for f in ["src/fixtures.rs", "src/big.rs"] {
                std::fs::write(repo.join(f), format!("// {note}\n{body}")).unwrap();
            }
            git(repo, &["add", "."]);
            git(repo, &["commit", "-qm", &format!("c {note}")]);
        };
        for i in 0..5 {
            commit(120, &"x".repeat(i));
        }
        // The tree as it is after the last commit.
        let deepened = |kept: &[KeptFile]| deepen(repo, crate::measure::t::tree(repo).suite(&cfg, "s").unwrap(), kept);
        let files: Vec<_> = deepened(&[]).into_iter().map(|t| t.files).collect();
        assert_eq!(files, [["src/big.rs"]], "the test module src/fixtures.rs is no candidate");
        let proposed = |kept: &[KeptFile]| deepened(kept).len();
        let (commits_90d, commits_total) = churn(repo, "src/big.rs");
        assert_eq!((commits_90d, commits_total), (5, 5));
        let prod_lines = source_suite(&crate::measure::t::tree(repo), &cfg, "src/big.rs").unwrap().unwrap().1;
        let verdict = |suite: &str| KeptFile {
            suite: suite.into(),
            file: "src/big.rs".into(),
            prod_lines,
            commits_90d,
            commits_total,
            reason: "deep enough".into(),
        };
        let twin =
            |kept: &[KeptFile]| deepen(repo, crate::measure::t::tree(repo).suite(&cfg, "twin").unwrap(), kept).len();
        assert_eq!((proposed(&[]), twin(&[])), (1, 1));
        for suite in ["s", "twin"] {
            assert_eq!((proposed(&[verdict(suite)]), twin(&[verdict(suite)])), (0, 0), "kept in {suite}");
        }
        let other = KeptFile { file: "src/main.rs".into(), ..verdict("s") };
        assert_eq!(proposed(std::slice::from_ref(&other)), 1);
        let kept_files = vec![verdict("s"), other.clone(), verdict("twin")];
        let mut session = crate::session::Session {
            repo: repo.into(),
            cfg: cfg.clone(),
            base: Baseline { kept_files, ..Default::default() },
            tree: crate::measure::t::tree(repo),
        };
        let again = (vec!["src/big.rs".into()], vec!["again".into()]);
        crate::keep::record(&mut session, again.0, None, Default::default(), again.1).unwrap();
        assert_eq!(session.base.kept_files, [other, KeptFile { reason: "again".into(), ..verdict("s") }]);
        // Growth just short of the threshold, in one commit: still kept.
        let short = (prod_lines as f64 * (1.0 + crate::keep::KEPT_GROWTH)) as usize - 2;
        commit(short, "grown");
        assert_eq!(proposed(&[verdict("s")]), 0);
        // Past it: proposed again.
        commit(short + 2, "grown more");
        assert_eq!(proposed(&[verdict("s")]), 1);
        // Back to its size: the 5 commits since reach the 5 that made it a candidate.
        let back = (0..3).map(|i| "y".repeat(10 + i));
        for note in back {
            commit(120, &note);
        }
        let mut fewer = verdict("s");
        fewer.commits_total += 1;
        assert_eq!(proposed(&[fewer]), 0);
        assert_eq!(proposed(&[verdict("s")]), 1);
    }

    /// A trend is a task only past its noise over at least TREND_MIN
    /// landings: `test_seconds` past TIME_NOISE of the first, with the
    /// tests, slowest first (all of them when the run records no test's
    /// file); `uncovered_lines` past `coverage_slack`.
    #[test]
    fn a_trend_is_a_task_only_past_its_noise_over_enough_landings() {
        let landed = |values: &[(u64, f64)]| -> Vec<Landed> {
            let at = |(i, (u, t)): (usize, &(u64, f64))| Landed {
                commit: format!("c{i}"),
                date: String::new(),
                subject: String::new(),
                measured: [("s".to_string(), Measured { uncovered_lines: *u, test_seconds: Some(*t), untimed: None })]
                    .into(),
            };
            values.iter().enumerate().map(at).collect()
        };
        let s = suite([("fast", 0.1, vec![1]), ("slow", 0.9, vec![2])]);
        let s = SuiteMeasurement { reach: None, ..s };
        let check = crate::config::CheckConfig::default();
        let nowhere = Path::new("/nonexistent");
        let metrics = |values: &[(u64, f64)]| -> Vec<String> {
            let recent = Landings { recent: landed(values), reference: vec![] };
            let tasks = rising(nowhere, &check, &s, &recent, &[]);
            tasks.iter().map(|t| t.evidence["metric"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(metrics(&[(10, 1.0), (11, 1.2), (11, 1.6)]), Vec::<String>::new());
        assert_eq!(metrics(&[(10, 1.0), (11, 1.2), (12, 1.7)]), ["uncovered_lines", "test_seconds"]);
        assert_eq!(metrics(&[(10, 1.0), (12, 1.7)]), Vec::<String>::new());
        let recent = Landings { recent: landed(&[(1, 1.0), (1, 1.0), (1, 2.0)]), reference: vec![] };
        let time = &rising(nowhere, &check, &s, &recent, &[])[0];
        assert_eq!(time.evidence["tests"][0]["test"], "t::slow");
        assert_eq!(time.evidence["landings"][2]["commit"], "c2");
        // Where the run records each test's file, only the tests in the files the landings changed.
        let known = suite([("fast", 0.1, vec![1]), ("slow", 0.9, vec![2])]);
        let added: crate::landing::Lines = [("tests/fast.rs".to_string(), [(1, "x".to_string())].into())].into();
        let (tests, files) = grown_tests(&known, &added);
        assert_eq!((tests, files), (json!([{ "test": "t::fast", "seconds": 0.1 }]), vec!["tests/fast.rs".to_string()]));
    }

    /// The reference read is held to its noise exactly as the last landings
    /// are: a median at the noise is no task, one past it is; where both
    /// reads rise, the summary names the last landings. A median of an even
    /// count is the mean of its middle two.
    #[test]
    fn a_reference_is_read_median_to_median_past_its_noise() {
        assert_eq!((median(vec![4.0, 1.0, 3.0, 2.0]), median(vec![])), (Some(2.5), None));
        let at = |i: usize, u: u64| Landed {
            commit: format!("c{i}"),
            date: String::new(),
            subject: String::new(),
            measured: [("s".to_string(), Measured { uncovered_lines: u, test_seconds: None, untimed: None })].into(),
        };
        let landings = |reference: &[u64], recent: &[u64]| Landings {
            reference: reference.iter().enumerate().map(|(i, u)| at(i, *u)).collect(),
            recent: recent.iter().enumerate().map(|(i, u)| at(i + 10, *u)).collect(),
        };
        let s = SuiteMeasurement { reach: None, ..suite([]) };
        let check = crate::config::CheckConfig { coverage_slack: 1, ..Default::default() };
        let summaries = |reference: &[u64], recent: &[u64]| -> Vec<String> {
            let tasks = rising(Path::new("/nonexistent"), &check, &s, &landings(reference, recent), &[]);
            tasks.into_iter().map(|t| t.summary).collect()
        };
        assert_eq!(summaries(&[10; 5], &[11; 5]), Vec::<String>::new());
        assert!(summaries(&[10; 5], &[12; 5])[0].contains("median of the last 5"));
        assert_eq!(
            summaries(&[10; 5], &[10, 12, 12, 12, 12]),
            ["uncovered_lines rose from 10 to 12 over the last 5 landings, c10 to c14"]
        );
    }

    /// A slow climb no TREND_LANDINGS landings show (6% a landing, a day
    /// apart) is a task, read from the median of the landings TREND_DAYS
    /// back to the median of the last ones; a swing within the
    /// noise is not. A level accepted holds the task away until the trend
    /// rises past it by the noise.
    #[test]
    fn a_slow_climb_is_a_task_until_its_level_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        crate::measure::t::git(repo, &["init", "-q", "-b", "main"]);
        let day = std::cell::Cell::new(0);
        // Landings a day apart, each `secs` measured, all in one `git fast-import`; `with` adds a file.
        let land = |secs: &[f64], with: Option<(usize, &str)>| {
            use std::io::Write;
            let mut stream = String::new();
            for (i, secs) in secs.iter().enumerate() {
                let measured = json!({ "s": { "uncovered_lines": 10, "test_seconds": secs } });
                let b = json!({ "suites": {}, "measured": measured, "landing": day.get() }).to_string();
                let at = 1_700_000_000 + day.get() * 86_400;
                stream += &format!("commit refs/heads/main\ncommitter t <t@slimfit> {at} +0000\ndata 7\nlanding\n");
                if i == 0 && day.get() > 0 {
                    stream += "from refs/heads/main^0\n";
                }
                day.set(day.get() + 1);
                stream += &format!("M 644 inline {}\ndata {}\n{b}\n", crate::ratchet::FILE, b.len());
                if let Some((_, text)) = with.filter(|w| w.0 == i) {
                    stream += &format!("M 644 inline tests/slow.rs\ndata {}\n{text}\n", text.len());
                }
            }
            let mut git = std::process::Command::new("git")
                .args(["fast-import", "--quiet"])
                .current_dir(repo)
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            git.stdin.take().unwrap().write_all(stream.as_bytes()).unwrap();
            assert!(git.wait().unwrap().success());
        };
        let s = suite([("slow", 0.9, vec![2])]);
        let check = crate::config::CheckConfig::default();
        let tasks = |landings: &Landings, kept: &[KeptLevel]| rising(repo, &check, &s, landings, kept);
        // Swings of 50% on a flat level, over 20 days: noise, read either way.
        land(&(0..20).map(|i| if i % 2 == 0 { 1.0 } else { 1.5 }).collect::<Vec<_>>(), None);
        assert!(tasks(&landed(repo), &[]).is_empty());
        // 20 days more, 6% a landing: 26% over any 5, 79% from the median 14 days back.
        // With a change to the slow test's file within the reference's landings, long before the last five.
        land(&(0..20).map(|i| 1.06f64.powi(i)).collect::<Vec<_>>(), Some((6, "fn slow() {}")));
        let landings = landed(repo);
        let ts = tasks(&landings, &[]);
        assert_eq!(ts.len(), 1, "{ts:#?}");
        assert!(ts[0].summary.contains("median of the last 5"), "{}", ts[0].summary);
        let e = &ts[0].evidence;
        assert_eq!(e["tests"], json!([{ "test": "t::slow", "seconds": 0.9 }]), "{e:#}");
        let round = |v: &Value| (v.as_f64().unwrap() * 100.0).round() / 100.0;
        assert_eq!((round(&e["reference"]), round(&e["now"])), (1.5, 2.69), "{e:#}");
        assert_eq!((e["metric"].clone(), e["keep"].clone()), (json!("test_seconds"), json!("s:test_seconds")));
        let level = level(repo, "s", "test_seconds").unwrap();
        assert_eq!((level * 100.0).round() / 100.0, 3.03);
        let kept = |level| KeptLevel { suite: "s".into(), metric: "test_seconds".into(), level, reason: "r".into() };
        assert!(tasks(&landings, &[kept(level)]).is_empty());
        let other = |suite: &str, metric: &str| KeptLevel { suite: suite.into(), metric: metric.into(), ..kept(100.0) };
        assert_eq!(tasks(&landings, &[other("s", "uncovered_lines"), other("t", "test_seconds")]).len(), 1);
        // Within the noise over the level accepted: still away. Past it: back.
        land(&[level * 1.5; 3], None);
        assert!(tasks(&landed(repo), &[kept(level)]).is_empty());
        land(&[level * 1.7; 3], None);
        assert_eq!(tasks(&landed(repo), &[kept(level)]).len(), 1);
    }

    /// A slow test kept as slow is not proposed as slow while its share of
    /// the suite's CPU time is within 1.5x of what was kept, whatever edits
    /// its text and however the seconds swing with host load, and is still a
    /// redundant-test candidate; a test kept as redundant is still slow. A
    /// verdict kept without the suite's seconds holds to its seconds.
    #[test]
    fn a_test_kept_as_slow_returns_once_its_share_grows() {
        let s = |cpu, total| SuiteMeasurement {
            metrics: Metrics { test_seconds: total, ..Metrics::default() },
            ..suite([
                ("slow", cpu, (1..=5).collect()),
                ("wide", 0.1, (1..=10).collect()),
                ("apart", 0.1, (40..=45).collect()),
                ("far", 0.1, (50..=55).collect()),
            ])
        };
        let kept = |kind, hash: &str, suite_seconds| Kept {
            suite: "s".into(),
            test: "t::slow".into(),
            kind,
            hash: Some(hash.into()),
            seconds: (kind == KeepKind::SlowTest).then_some(2.0),
            suite_seconds,
            reason: "r".into(),
        };
        let kinds = |cpu, total, k: Kept| {
            let base = Baseline { kept: vec![k], ..Baseline::default() };
            of_measurement(&s(cpu, total), Preset::Rust, &base).iter().map(|t| t.kind).collect::<Vec<_>>()
        };
        let (redundant, slow) = (TaskKind::RedundantTest, TaskKind::SlowTest);
        let (by_share, by_seconds) = (kept(KeepKind::SlowTest, "h", Some(4.0)), kept(KeepKind::SlowTest, "h", None));
        // Kept at 2s of 4s, half the suite: every test 3x slower is the same half.
        assert_eq!(kinds(2.0, 4.0, by_share.clone()), [redundant]);
        assert_eq!(kinds(6.0, 12.0, by_share.clone()), [redundant]);
        assert_eq!(kinds(3.0, 4.0, by_share.clone()), [redundant]);
        assert_eq!(kinds(3.01, 4.0, by_share.clone()), [redundant, slow]);
        assert_eq!(kinds(2.0, 4.0, kept(KeepKind::SlowTest, "edited", Some(4.0))), [redundant]);
        assert_eq!(kinds(3.0, 6.0, by_seconds.clone()), [redundant]);
        assert_eq!(kinds(3.01, 6.0, by_seconds), [redundant, slow]);
        assert_eq!(kinds(2.0, 4.0, kept(KeepKind::RedundantTest, "h", None)), [slow]);
        // A suite whose run records no coverage per test: kept without a hash, by its id and share.
        let unreached = |cpu, k: Kept| {
            let s = SuiteMeasurement { reach: None, ..s(cpu, 4.0) };
            let base = Baseline { kept: vec![k], ..Baseline::default() };
            of_measurement(&s, Preset::Rust, &base).iter().map(|t| t.kind).collect::<Vec<_>>()
        };
        let unhashed = Kept { hash: None, ..by_share.clone() };
        assert_eq!((unreached(2.0, unhashed.clone()), unreached(3.01, unhashed)), (vec![], vec![slow]));
    }

    /// A sampled survivor kept as equivalent is no task and no survivor of
    /// the sample (counted apart) while its function's text is unchanged,
    /// though a line added above moves it; once the function changes, it
    /// is a survivor and a task again. Another survivor is not kept by it.
    #[test]
    fn a_mutant_kept_as_equivalent_returns_once_its_function_changes() {
        use crate::measure::sample::{Drawn, Sample, Sampled};
        use crate::model::Candidate;
        let text = "fn f(x: u8) -> bool {\n    x < 255\n}\n\nfn g() {}\n";
        let name = |line: u32| format!("src/a.rs:{line}:7: replace < with <= in f");
        let hash = |text: &str, line| crate::measure::function_hash(crate::preset::Preset::Rust, text, line);
        let kept = [crate::keep::KeptMutant {
            suite: "rust".into(),
            mutant: crate::model::unplaced(&name(2)),
            hash: hash(text, 2),
            reason: "x is never 255".into(),
        }];
        let sampled = |text: &str, line: u32| {
            let other = "src/a.rs:5:1: replace g with ()".to_string();
            let c = |name: String, line| Candidate { name, file: "src/a.rs".into(), line, ..Default::default() };
            let drawn =
                [name(line), other.clone()].map(|name| Drawn { name, outcome: Some(MutantStatus::Survived) }).to_vec();
            let sample = Sample { tip: "t".into(), drawn: [("rust".to_string(), drawn)].into(), ..Default::default() };
            let candidates = vec![("rust".into(), c(name(line), line)), ("rust".into(), c(other, 5))];
            let equivalent = crate::measure::sample::equivalent(&candidates, &kept, |_, c| hash(text, c.line));
            let s = Sampled { sample, candidates, equivalent };
            let tasks = sampled(&s);
            let survivors: Vec<Value> = tasks
                .iter()
                .filter(|t| t.kind == TaskKind::SurvivingMutant)
                .flat_map(|t| t.evidence["survivors"].as_array().unwrap().iter().map(|s| s["name"].clone()))
                .collect();
            (survivors, s.counts())
        };
        let other = json!("src/a.rs:5:1: replace g with ()");
        let (survivors, counts) = sampled(text, 2);
        assert_eq!((survivors, counts.survived, counts.equivalent), (vec![other.clone()], 1, 1));
        let (survivors, counts) = sampled(&format!("// moved\n{text}"), 3);
        assert_eq!((survivors, counts.equivalent), (vec![other.clone()], 1), "a line above moves it, kept still");
        let (survivors, counts) = sampled(&text.replace("bool {", "bool {\n    let _y = 1;"), 3);
        assert_eq!((survivors, counts.survived, counts.equivalent), (vec![json!(name(3)), other], 2, 0));
    }

    /// A failing test is a task, with the log to read; a passing one is not.
    #[test]
    fn a_failing_test_is_a_task_with_its_log() {
        let mut s = suite([("ok", 0.1, vec![1]), ("broken", 0.1, vec![2])]);
        s.tests[1].passed = false;
        let tasks = failing(&s);
        assert_eq!(tasks.len(), 1);
        assert_eq!((tasks[0].kind, tasks[0].summary.as_str()), (TaskKind::FailingTest, "t::broken fails"));
        assert_eq!(tasks[0].evidence["log"], ".slimfit/out/s/test.log");
    }

    /// Each proposed test with the other test it names, task by task.
    fn pairs(s: &SuiteMeasurement, kept: &[Kept]) -> Vec<(String, String)> {
        let tasks = redundant(s, kept);
        let candidates = tasks.iter().flat_map(|t| t.evidence["candidates"].as_array().unwrap().clone());
        let name = |c: &Value, k: &str| c[k].as_str().unwrap().to_string();
        candidates.map(|c| (name(&c, "test"), name(&c, "other_test"))).collect()
    }

    /// A task is a test file with every candidate in it, slowest first, and
    /// the files whose candidates would save most come first: three in one
    /// file and one in another make two tasks, the first holding three.
    /// The steps and `slimfit help factorium` give one order (slimfit#97):
    /// the tests, the file's own run, `slimfit ratchet`, the commit, then the
    /// gate, whose `slimfit check` verdict is the accept, with no
    /// separate `slimfit check` before it.
    #[test]
    fn a_redundant_test_task_ratchets_then_takes_the_gate_as_its_accept() {
        let s = suite(
            [("one", 0.1, 1..=10), ("one_again", 0.3, 1..=10), ("two", 0.1, 20..=29), ("three", 0.1, 40..=49)]
                .map(|(n, secs, ls)| (n, secs, ls.collect())),
        );
        let steps = redundant(&s, &[])[0].steps.clone();
        let help = include_str!("help/factorium.md");
        let help = &help[help.find("`redundant-test` task").unwrap()..];
        for text in [steps.as_str(), help] {
            let at = |p: &str| text.find(p).unwrap_or_else(|| panic!("no {p:?} in {text}"));
            let order = ["change the tests", "changed file's tests", "`slimfit ratchet`", "commit", "gate"];
            // Each after the one before it.
            order.iter().fold(0, |from, p| {
                from + text[from..].find(p).unwrap_or_else(|| panic!("no {p:?} after {:?} in {text}", &text[..from]))
            });
            for accept in ["`slimfit check` verdict is the", "no `new_spans`", "`test_seconds` falls", "no test fails"]
            {
                at(accept);
            }
            assert!(text.contains("separate `slimfit check` before"), "{text}");
        }
    }

    #[test]
    fn a_redundant_test_task_is_a_file_of_candidates() {
        let tests = [
            ("one", 0.1, 1..=10),
            ("one_again", 0.3, 1..=10),
            ("two", 0.1, 20..=29),
            ("two_again", 0.4, 21..=30),
            ("three", 0.2, 40..=41),
            ("wide", 0.1, 40..=49),
            ("lone", 0.8, 60..=69),
            ("lone_again", 0.1, 60..=69),
        ];
        let mut s = suite(tests.map(|(n, secs, ls)| (n, secs, ls.collect())));
        for t in &mut s.reach.as_mut().unwrap().tests {
            let file = if t.name.starts_with("lone") || t.name == "wide" { "tests/b.rs" } else { "tests/a.rs" };
            t.source.as_mut().unwrap().file = file.into();
        }
        let tasks = redundant(&s, &[]);
        let files: Vec<_> = tasks.iter().map(|t| (t.evidence["file"].clone(), t.evidence["seconds"].clone())).collect();
        assert_eq!(files, [(json!("tests/a.rs"), json!(0.9)), (json!("tests/b.rs"), json!(0.8))]);
        let first = &tasks[0].evidence["candidates"];
        let got: Vec<_> = first.as_array().unwrap().iter().map(|c| (c["test"].clone(), c["kind"].clone())).collect();
        let want = [("two_again", "overlap"), ("one_again", "subset"), ("three", "subset")];
        assert_eq!(got, want.map(|(t, k)| (json!(format!("t::{t}")), json!(k))));
        assert_eq!((first[0]["share"].clone(), first[0]["other_test"].clone()), (json!(0.82), json!("t::two")));
        assert_eq!(tasks[0].files, ["tests/a.rs", "tests/b.rs"]);
        assert_eq!(candidates(&tasks), 4);
        // A kept test leaves its file's task; a file with none left has none.
        let keep =
            |test: &str| Kept { suite: "s".into(), test: test.into(), hash: Some("h".into()), ..Kept::default() };
        let left = redundant(&s, &[keep("t::lone")]);
        assert_eq!((left.len(), candidates(&left)), (1, 3));
        assert_eq!(candidates(&redundant(&s, &[keep("t::two_again")])), 3);
    }

    /// In each language with redundant-test tasks: three tests of one shape,
    /// differing in literals, make one group, the fastest (no candidate, the
    /// others' other test) a row too; a subset whose assertion its other test
    /// makes, on the same setup, is deleted; one whose assertion differs, or
    /// whose assertion is the other's on another setup, or that asserts nothing, is read;
    /// a comment is no statement.
    #[test]
    fn candidates_are_classed_by_their_tests_shapes() {
        let rust = [
            "fn start_gmail() {\n    let d = start(\"gmail\", 7);\n    assert_eq!(d.sources(), 1);\n}",
            "fn start_gh() {\n    let d = start(\"gh\", 7);\n    assert_eq!(d.sources(), 1);\n}",
            "fn start_none() {\n    let d = start(\"\", 7);\n    assert_eq!(d.sources(), 0);\n}",
            "fn copy() {\n    // the sum\n    let x = add(2, 3);\n    assert_eq!(x, 5);\n}",
            "fn orig() {\n    let x = add(2, 3);\n    assert!(x > 0);\n    assert_eq!(x, 5);\n}",
            "fn differ() {\n    let _y = 0;\n    assert_eq!(add(1, 1), 3);\n}",
            "fn base() {\n    assert_eq!(add(1, 1), 2);\n}",
            "fn on_itself() {\n    let h = hub(\"itself\");\n    assert!(!h.behind());\n}",
            "fn on_unheard() {\n    let h = hub(\"unheard\");\n    assert!(!h.behind());\n    assert!(h.silent());\n}",
            "fn quiet() {\n    let x = add(2, 3);\n}",
            "fn loud() {\n    let x = add(2, 3);\n    assert_eq!(x, 5);\n}",
        ];
        let go = [
            "func TestStartGmail(t *testing.T) {\n\tif Start(\"gmail\", 7).Sources() != 1 {\n\t\tt.Fatal(\"gmail\")\n\t}\n}",
            "func TestStartGh(t *testing.T) {\n\tif Start(\"gh\", 7).Sources() != 1 {\n\t\tt.Fatal(\"gh\")\n\t}\n}",
            "func TestStartNone(t *testing.T) {\n\tif Start(\"\", 7).Sources() != 0 {\n\t\tt.Fatal(\"none\")\n\t}\n}",
            "func TestCopy(t *testing.T) {\n\t// the sum\n\tx := Add(2, 3)\n\tif x != 5 {\n\t\tt.Fatal(\"2+3\")\n\t}\n}",
            "func TestOrig(t *testing.T) {\n\tx := Add(2, 3)\n\tif x <= 0 {\n\t\tt.Fatal(\"positive\")\n\t}\n\tif x != 5 {\n\t\tt.Fatal(\"2+3\")\n\t}\n}",
            "func TestDiffer(t *testing.T) {\n\t_ = 0\n\tif Add(1, 1) != 3 {\n\t\tt.Fatal(\"1+1\")\n\t}\n}",
            "func TestBase(t *testing.T) {\n\tif Add(1, 1) != 2 {\n\t\tt.Fatal(\"1+1\")\n\t}\n}",
            "func TestOnItself(t *testing.T) {\n\th := Hub(\"itself\")\n\tif h.Behind() {\n\t\tt.Fatal(\"behind\")\n\t}\n}",
            "func TestOnUnheard(t *testing.T) {\n\th := Hub(\"unheard\")\n\tif h.Behind() {\n\t\tt.Fatal(\"behind\")\n\t}\n\tif !h.Silent() {\n\t\tt.Fatal(\"silent\")\n\t}\n}",
            "func TestQuiet(t *testing.T) {\n\t_ = Add(2, 3)\n}",
            "func TestLoud(t *testing.T) {\n\t_ = Add(2, 3)\n\tif Add(2, 3) != 5 {\n\t\tt.Fatal(\"2+3\")\n\t}\n}",
        ];
        let tests = [
            ("gmail", 0.3, 1..=10),
            ("gh", 0.2, 1..=10),
            ("none", 0.1, 1..=10),
            ("copy", 0.2, 20..=25),
            ("orig", 0.1, 20..=29),
            ("differ", 0.2, 40..=42),
            ("base", 0.1, 40..=49),
            ("on_itself", 0.2, 60..=62),
            ("on_unheard", 0.1, 60..=69),
            ("quiet", 0.2, 80..=82),
            ("loud", 0.1, 80..=89),
        ];
        for (preset, texts) in [(crate::preset::Preset::Rust, rust), (crate::preset::Preset::Go, go)] {
            let mut s = suite(tests.clone().map(|(n, secs, ls)| (n, secs, ls.collect())));
            for (t, text) in s.reach.as_mut().unwrap().tests.iter_mut().zip(texts) {
                let source = t.source.as_mut().unwrap();
                (source.file, source.shape) = ("tests/a.rs".into(), crate::test_shape::shape(preset, text));
            }
            let task = &redundant(&s, &[])[0];
            let got: Vec<_> = task.evidence["candidates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| (c["test"].as_str().unwrap().to_string(), c["class"].clone(), c["group"].clone()))
                .collect();
            let want = [
                ("gmail", json!("same-shape"), json!(0)),
                ("gh", json!("same-shape"), json!(0)),
                ("copy", json!("asserts-contained"), Value::Null),
                ("differ", json!("read"), Value::Null),
                ("on_itself", json!("read"), Value::Null),
                ("quiet", json!("read"), Value::Null),
            ];
            assert_eq!(got, want.map(|(t, c, g)| (format!("t::{t}"), c, g)), "{preset:?}");
            let rows = &task.evidence["groups"][0];
            let row = |i: usize| (rows[i]["test"].clone(), rows[i]["literals"].clone());
            let tables = (rows.as_array().unwrap().len(), row(0), row(2));
            let none = if preset == crate::preset::Preset::Go {
                json!(["\"\"", "0", "\"none\""])
            } else {
                json!(["\"\"", "0"])
            };
            let gmail = if preset == crate::preset::Preset::Go {
                json!(["\"gmail\"", "1", "\"gmail\""])
            } else {
                json!(["\"gmail\"", "1"])
            };
            assert_eq!(tables, (3, (json!("t::gmail"), gmail), (json!("t::none"), none)), "{preset:?}");
        }
    }

    /// One function run as several tests (a scenario on each store) is never
    /// proposed against itself, whether its tests overlap or one's lines are
    /// a subset of another's, nor made a group of its own when each pairs
    /// with another function's test. Another function of the same body, in
    /// the same file, is still paired, and of one shape.
    #[test]
    fn a_function_run_as_several_tests_is_not_redundant_to_itself() {
        type Run = (&'static str, f64, std::ops::RangeInclusive<u32>, u32, &'static str);
        let (put, put_two) = ("fn put() {\n    assert!(ok(1));\n}", "fn put_two() {\n    assert!(ok(2));\n}");
        // Tests apart from the rest, so that no binary's shared setup is all its tests run.
        let apart: [Run; 3] = [
            ("memory::a", 0.1, 40..=49, 20, "fn a() {}"),
            ("memory::b", 0.1, 60..=69, 30, "fn b() {}"),
            ("sqlite::c", 0.1, 80..=89, 40, "fn c() {}"),
        ];
        let of = |runs: &[Run]| {
            let runs = [runs, &apart].concat();
            let mut s = suite(runs.iter().map(|(id, secs, ls, ..)| (*id, *secs, ls.clone().collect())));
            for (t, (.., line, text)) in s.reach.as_mut().unwrap().tests.iter_mut().zip(&runs) {
                let source = t.source.as_mut().unwrap();
                (source.file, source.line) = ("scenarios.rs".into(), *line);
                source.shape = crate::test_shape::shape(crate::preset::Preset::Rust, text);
            }
            s
        };
        let mut overlap = of(&[("memory::put", 0.1, 1..=10, 1, put), ("sqlite::put", 0.2, 2..=11, 1, put)]);
        let subset = of(&[("memory::put", 0.1, 1..=5, 1, put), ("sqlite::put", 0.2, 1..=10, 1, put)]);
        assert_eq!([pairs(&overlap, &[]), pairs(&subset, &[])], [vec![], vec![]]);
        // Tests whose functions were not found are not known to be one.
        overlap.reach.as_mut().unwrap().tests.iter_mut().for_each(|t| t.source = None);
        assert_eq!(pairs(&overlap, &[]).len(), 1);

        let unlike = "fn other() {\n    let x = 1;\n    assert!(ok(x));\n}";
        for (other, class, groups) in [(put_two, "same-shape", 1), (unlike, "read", 0)] {
            let s = of(&[
                ("memory::put", 0.2, 1..=10, 1, put),
                ("sqlite::put", 0.3, 1..=10, 1, put),
                ("memory::other", 0.1, 1..=10, 5, other),
            ]);
            let want = ["sqlite::put", "memory::put"].map(|t| (t.to_string(), "memory::other".to_string()));
            assert_eq!(pairs(&s, &[]), want);
            let evidence = &redundant(&s, &[])[0].evidence;
            let got = [0, 1].map(|i| evidence["candidates"][i]["class"].clone());
            assert_eq!((got, evidence["groups"].as_array().unwrap().len()), ([json!(class), json!(class)], groups));
        }
    }

    /// A test whose lines another runs too is proposed (of two that run the
    /// same lines, the slower); a test overlapping another by at least
    /// MERGE_OVERLAP is proposed for a merge; one apart from the rest, or
    /// overlapping less, is not; without per-test coverage, none is.
    #[test]
    fn redundant_tests_are_proposed_from_per_test_lines() {
        let tests = [("wide", 0.1, 1..=10), ("inside", 0.3, 2..=4), ("twin", 0.2, 1..=10), ("near", 0.1, 20..=29)];
        let tests =
            tests.into_iter().chain([("near2", 0.5, 21..=30), ("apart", 0.1, 40..=45), ("loose", 0.1, 41..=50)]);
        let s = suite(tests.map(|(n, secs, ls)| (n, secs, ls.collect())));
        let got = |kept: &[Kept]| pairs(&s, kept);
        let want = [("near2", "near"), ("inside", "twin"), ("twin", "wide")];
        assert_eq!(got(&[]), want.map(|(a, b)| (format!("t::{a}"), format!("t::{b}"))));
        assert_eq!(redundant(&s, &[])[0].files, ["tests/near2.rs", "tests/near.rs"]);
        // Kept, it is not proposed again until its text changes.
        let keep = |suite: &str, hash: &str| Kept {
            suite: suite.into(),
            test: "t::near2".into(),
            hash: Some(hash.into()),
            ..Kept::default()
        };
        assert_eq!(got(&[keep("s", "h")]).len(), 2);
        assert_eq!(got(&[keep("s", "changed")]).len(), 3);
        assert_eq!(got(&[keep("other suite", "h")]).len(), 3);
        let functions_only = crate::model::Reach { lines: None, ..s.reach.clone().unwrap() };
        assert!(redundant(&SuiteMeasurement { reach: Some(functions_only), ..s }, &[]).is_empty());
    }

    /// The lines more than COMMON_LINES of the tests run (their shared
    /// setup) make no overlap: tests that share only them are not proposed;
    /// two that run the same lines past the setup are.
    #[test]
    fn lines_most_tests_run_are_left_out_of_overlap() {
        let with_setup = |own: std::ops::RangeInclusive<u32>| (100..=190).chain(own).collect::<Vec<_>>();
        let tests = [
            ("a", 0.1, with_setup(1..=5)),
            ("b", 0.1, with_setup(11..=15)),
            ("c", 0.1, with_setup(21..=25)),
            ("same", 0.2, with_setup(31..=35)),
            ("same2", 0.1, with_setup(31..=35)),
        ];
        let s = suite(tests);
        assert_eq!(pairs(&s, &[]), [("t::same".to_string(), "t::same2".to_string())]);
        assert_eq!(redundant(&s, &[])[0].evidence["candidates"][0]["lines"], 96);
    }

    /// Shared setup is each binary's: lines more than COMMON_LINES of its
    /// own tests run, though under half of the suite's do. A pair inside a
    /// binary that overlaps only in its setup is not proposed; one that
    /// overlaps past it is.
    #[test]
    fn each_binarys_own_setup_is_left_out_of_overlap() {
        let with =
            |setup: std::ops::RangeInclusive<u32>, own: std::ops::RangeInclusive<u32>| setup.chain(own).collect();
        let tests = [
            ("x::a", 0.2, with(100..=190, 1..=5)),
            ("x::b", 0.1, with(100..=190, 11..=15)),
            ("x::c", 0.1, with(100..=190, 21..=25)),
            ("y::near", 0.2, with(200..=290, 31..=40)),
            ("y::near2", 0.1, with(200..=290, 32..=41)),
            ("y::d", 0.1, with(200..=290, 51..=55)),
            ("y::g", 0.1, with(200..=290, 81..=85)),
            ("z::e", 0.1, with(0..=0, 61..=65)),
            ("z::f", 0.1, with(0..=0, 71..=75)),
        ];
        assert_eq!(pairs(&suite(tests), &[]), [("y::near".to_string(), "y::near2".to_string())]);
    }

    /// A test whose lines are all its binary's shared setup (a library both
    /// binaries read, such as a shipped file) is a subset of a test in
    /// another binary that reads it too, but coverage says nothing of what it
    /// checks: it is not proposed. One with own lines the other runs is.
    #[test]
    fn a_subset_of_shared_setup_alone_is_not_proposed() {
        let with = |setup: std::ops::RangeInclusive<u32>, own: std::ops::RangeInclusive<u32>| {
            setup.chain(own).collect::<Vec<u32>>()
        };
        let tests = [
            ("x::shipped", 0.2, (100..=110).collect()),
            ("x::shipped2", 0.1, (100..=110).collect()),
            ("x::own", 0.1, with(100..=110, 1..=5)),
            ("y::reads", 0.1, (200..=210).chain(with(100..=110, 1..=5)).collect()),
            ("y::b", 0.1, with(200..=210, 31..=35)),
            ("y::c", 0.1, with(200..=210, 41..=45)),
        ];
        assert_eq!(pairs(&suite(tests), &[]), [("x::own".to_string(), "y::reads".to_string())]);
    }

    /// With no task left, the list calls the codebase at its fittest only
    /// when mutants were measured; without them, it says they are what is
    /// left to show.
    #[test]
    fn an_empty_list_is_the_fittest_only_with_mutants_measured() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path();
        crate::measure::t::git(repo, &["init", "-q"]);
        crate::measure::t::git(repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let tree = Tree::read(&git::open(repo).unwrap()).unwrap();
        let cfg = Config { suites: vec![], check: Default::default() };
        let next = |with_mutants| {
            let m = Measurement { tree: String::new(), with_mutants, suites: vec![] };
            let a = super::next(repo, &tree, &cfg, &m, &Baseline::default(), None).unwrap().answer(false);
            assert!(a["task"].is_null(), "{a:#}");
            a["next"].as_str().unwrap().to_string()
        };
        assert!(next(true).contains("at its fittest"));
        assert!(!next(false).contains("fittest") && next(false).contains("what mutants would show"));
    }
}
