//! `slimfit keep`: a kept verdict recorded in the baseline, on a test, a
//! source file, an uncovered span or a sampled survivor, each held to the
//! text (or size and churn) it was kept against, in place of an earlier
//! verdict on it; and each verdict's type, which says when it holds.

use crate::config::Config;
use crate::landing::{SuiteTree, Tree};
use crate::model::Span;
use crate::session::Session;
use crate::{fault, git, measure, model, tasks};
use anyhow::Result;
use serde::{Deserialize, Serialize};
pub use slimfit_core::KeepKind;
use std::path::Path;

/// Records in `s`'s baseline a verdict on each of `test` (tests, files or
/// spans, one of `reasons` each, in order), or on `mutant`; answers which
/// measurement it read: `cached`, `measured` or `none`. The baseline is
/// changed in `s` only; the command writes it.
pub fn record(
    s: &mut Session,
    test: Vec<String>,
    mutant: Option<String>,
    kind: KeepKind,
    reasons: Vec<String>,
) -> Result<&'static str> {
    if reasons.is_empty() || reasons.iter().any(|r| r.trim().is_empty()) {
        return Err(fault::fault(
            "keep without --reason",
            "add `--reason \"<what the test checks that the other does not, why the module is deep enough, what the span runs against, or why no input tells the mutant from the original>\"`: \
             it is kept in the baseline",
        ));
    }
    let named = if mutant.is_some() { 1 } else { test.len() };
    if reasons.len() != named {
        return Err(fault::fault(
            format!("keep names {named} to keep and gives {} `--reason`", reasons.len()),
            "give one `--reason \"<why>\"` per test, file or span, in the same order: \
             `slimfit keep <a> <b> --reason \"<why a>\" --reason \"<why b>\"`",
        ));
    }
    let mut reasons = reasons.into_iter();
    let mut measured = None;
    match mutant {
        Some(mutant) => keep_mutant(s, mutant, reasons.next().unwrap_or_default())?,
        None => {
            for (at, reason) in test.into_iter().zip(reasons) {
                keep(s, &mut measured, at, kind, reason)?;
            }
        }
    }
    Ok(measured.as_ref().map_or("none", |(_, from)| *from))
}

/// Records in `s`'s baseline that mutant `name` is equivalent, for
/// `reason`, at its place in its function and against the function's text
/// now, in place of an earlier verdict on it: on that place, on any place
/// (one from before verdicts held it), or on another text of the function.
/// Reads its file, and measures nothing.
fn keep_mutant(s: &mut Session, name: String, reason: String) -> Result<()> {
    let unnamed = || {
        fault::fault(
            format!("`{name}` is not a mutant's name: `<file>:<line>:<column>: <change>`"),
            "name it as the surviving-mutant task's survivor `name` does",
        )
    };
    let (file, ..) = model::placed(&name).ok_or_else(unnamed)?;
    let (suite, now) = {
        let st = mutant_suite(s, &name, file)?;
        let text = st.resolver.read(&st.suite.mutated_file(file)).unwrap_or_default();
        (st.suite.name.clone(), measure::in_function(st.suite.preset, &text, &name).ok_or_else(unnamed)?)
    };
    let measure::InFunction { hash, at } = now;
    let replaced = |k: &KeptMutant| k.names(&suite, &name, None) && (k.hash != hash || k.is_at(Some(&at)));
    s.base.kept_mutants.retain(|k| !k.by_function(&s.repo, &s.tree, &s.cfg).iter().any(replaced));
    let mutant = model::unplaced(&name);
    s.base.kept_mutants.push(KeptMutant { suite, mutant, at: Some(at), hash, reason });
    Ok(())
}

/// The suite of mutant `name`, whose tool calls its file `file`: the one
/// that counts it as a source file, or, of several, the one the last sample
/// drew it in.
fn mutant_suite<'a>(s: &'a Session, name: &str, file: &str) -> Result<&'a SuiteTree> {
    let mut counting = Vec::new();
    for sc in &s.cfg.suites {
        let st = s.tree.suite(&s.cfg, &sc.name)?;
        if st.suite.mutates() && st.source_lines(&st.suite.mutated_file(file)).is_some() {
            counting.push(st);
        }
    }
    let several = counting.iter().map(|st| st.suite.name.as_str()).collect::<Vec<_>>().join(", ");
    if counting.len() > 1 {
        counting.retain(|st| measure::sample::drew(&s.repo, &st.suite.name, name));
    }
    match counting[..] {
        [st] => Ok(st),
        _ if several.is_empty() => Err(fault::fault(
            format!("no suite counts {file}, the file of `{name}`, as a source file"),
            "name it as the surviving-mutant task's survivor `name` does, on the tree it was sampled from",
        )),
        _ => Err(fault::fault(
            format!("suites {several} each count {file}, the file of `{name}`, from their own root"),
            "run it in the worktree whose last `slimfit check --sample` drew the mutant in one of them: \
             `.slimfit/out/` holds that sample, which says whose it is",
        )),
    }
}

/// The tree's measurement for `keep`, taken once for every test and span
/// it names: read from the cache (`cached`), or else measured (`measured`).
fn keep_measurement<'a>(
    s: &Session,
    m: &'a mut Option<(model::Measurement, &'static str)>,
) -> Result<&'a model::Measurement> {
    if m.is_none() {
        *m = Some(match measure::cached(&s.repo, &s.tree, &s.cfg) {
            Some(cached) => (cached, "cached"),
            None => (s.measure(Default::default())?, "measured"),
        });
    }
    Ok(&m.as_ref().expect("set above").0)
}

/// Records in `s`'s baseline that `at` (a span, a source file or a test)
/// is kept, for `reason`, in place of an earlier verdict on it (a test's
/// of the same `kind`); a test or a span from `measured`, taken once.
fn keep(
    s: &mut Session,
    measured: &mut Option<(model::Measurement, &'static str)>,
    at: String,
    kind: KeepKind,
    reason: String,
) -> Result<()> {
    let test_only = || {
        let fix = "drop `--kind slow-test`: it keeps a test, by a slow-test task's `test`";
        Err(fault::fault(format!("--kind slow-test keeps a test, and {at} is a span or a source file"), fix))
    };
    if kind == KeepKind::RisingTrend {
        return keep_level(s, at, reason);
    }
    let slow = kind == KeepKind::SlowTest;
    if let Some((file, start, end)) = span_at(&at) {
        if slow {
            return test_only();
        }
        let m = keep_measurement(s, measured)?;
        let found = m.suites.iter().find_map(|m| {
            let sp = m.untested.iter().find(|sp| (sp.file.as_str(), sp.start, sp.end) == (file, start, end))?;
            Some((m.suite.clone(), sp.clone(), sp.hash.clone()?))
        });
        let Some((suite, sp, hash)) = found else {
            return Err(fault::fault(
                format!("no suite's coverage has an uncovered span {at}"),
                "name it as the uncovered task's summary does, `<file>:<start>-<end>`: \
                 `slimfit next --all --kind uncovered` lists them (after `slimfit check --fresh`, when the \
                 measurement is from before spans were hashed)",
            ));
        };
        s.base.kept_spans.retain(|k| !(k.suite == suite && (k.file.as_str(), k.start, k.end) == (file, start, end)));
        let function = sp.function;
        s.base.kept_spans.push(KeptSpan { suite, file: sp.file, start, end, function, hash, reason });
        return Ok(());
    }
    if let Some((suite, prod_lines)) = tasks::source_suite(&s.tree, &s.cfg, &at)? {
        if slow {
            return test_only();
        }
        let (commits_90d, commits_total) = tasks::churn(&s.repo, &at);
        s.base.kept_files.retain(|k| k.file != at);
        s.base.kept_files.push(KeptFile { suite, file: at, prod_lines, commits_90d, commits_total, reason });
        return Ok(());
    }
    let m = keep_measurement(s, measured)?;
    let found = m.suites.iter().find_map(|s| {
        let case = s.tests.iter().find(|c| c.id == at);
        let reached = s.reach.as_ref().and_then(|r| r.tests.iter().find(|t| t.id() == at));
        (case.is_some() || reached.is_some()).then_some((s, case.map_or(0.0, |c| c.cpu), reached))
    });
    let Some((sm, cpu, reached)) = found else {
        return Err(fault::fault(
            format!("no suite's test run recorded a test {at}, and no suite counts it as a source file"),
            "name it exactly as the task's `test` (a redundant-test or slow-test task) or `file` (a deepen task) does: \
             `slimfit next --all --kind slow-test` (or `--kind redundant-test`, `--kind deepen`) lists them; \
             a test renamed or deleted since the task was proposed has nothing left to keep",
        ));
    };
    let suite = sm.suite.clone();
    // A slow-test verdict is held to the test's time, so its text is kept only where the run records it.
    let hash = match reached.and_then(|t| t.source.as_ref()) {
        Some(source) => Some(source.hash.clone()),
        None if slow => None,
        None if sm.reach.is_none() => {
            return Err(fault::fault(
                format!(
                    "suite {suite}'s test run records no coverage per test, so a redundant-test verdict on {at} has no text to hold to"
                ),
                format!(
                    "only a suite whose run records which tests run each line proposes redundant-test tasks (`slimfit keep --help`, what it may refuse; `slimfit next` names such a suite in its `notes`): \
                     for a slow-test task's `test`, give `--kind slow-test`; keep no redundant-test verdict on suite {suite}'s tests"
                ),
            ));
        }
        None => {
            return Err(fault::fault(
                format!("{at}'s own function was not found, so there is no text to hold the verdict to"),
                "delete or merge it instead, as the task's steps say (`--kind slow-test` needs no text: it is held to the test's time)",
            ));
        }
    };
    s.base.kept.retain(|k| !(k.suite == suite && k.test == at && k.kind == kind));
    let (seconds, suite_seconds) = (slow.then_some(cpu), slow.then_some(sm.metrics.test_seconds));
    s.base.kept.push(Kept { suite, test: at, kind, hash, seconds, suite_seconds, reason });
    Ok(())
}

/// Records in `s`'s baseline that the level a trend `at` (`<suite>:<metric>`,
/// or `<metric>` where one suite is configured) has risen to is accepted,
/// for `reason`, in place of an earlier verdict on it: the level its
/// rising-trend task reads now ([`tasks::level`]), from the landings.
fn keep_level(s: &mut Session, at: String, reason: String) -> Result<()> {
    let (suite, metric) = at.split_once(':').map_or((None, at.as_str()), |(s, m)| (Some(s), m));
    let suites: Vec<&str> =
        s.cfg.suites.iter().map(|c| c.name.as_str()).filter(|n| suite.is_none_or(|s| s == *n)).collect();
    let known = tasks::TREND_METRICS.into_iter().find(|m| *m == metric);
    let (&[suite], Some(metric)) = (&suites[..], known) else {
        return Err(fault::fault(
            format!("--kind rising-trend keeps a trend, and {at} names none of one suite"),
            "name it as the rising-trend task's `evidence.keep` does: `<suite>:test_seconds` or `<suite>:uncovered_lines`",
        ));
    };
    let Some(level) = tasks::level(&s.repo, suite, metric) else {
        return Err(fault::fault(
            format!("no landing's baseline measured {metric} of suite {suite}, so there is no level to accept"),
            "keep it after a rising-trend task names it: its landings are what the level is read from",
        ));
    };
    let (suite, metric) = (suite.to_string(), metric.to_string());
    s.base.kept_levels.retain(|k| !(k.suite == suite && k.metric == metric));
    s.base.kept_levels.push(KeptLevel { suite, metric, level, reason });
    Ok(())
}

/// The span `keep` names as `<file>:<start>-<end>`, as an uncovered task's
/// summary does; `None` for a test or a file.
fn span_at(at: &str) -> Option<(&str, u32, u32)> {
    let (file, lines) = at.rsplit_once(':')?;
    let (start, end) = lines.split_once('-')?;
    Some((file, start.parse().ok()?, end.parse().ok()?))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Kept {
    pub suite: String,
    pub test: String,
    /// The kind of task it answers; a baseline from before kinds holds
    /// only redundant-test verdicts.
    #[serde(default, skip_serializing_if = "KeepKind::is_redundant")]
    pub kind: KeepKind,
    /// The hash of the test's text when it was kept (`TestSource::hash`);
    /// absent on a slow-test verdict on a test of a suite whose run records
    /// no coverage per test, since a slow-test verdict is held to its time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// Its CPU seconds when kept: a slow-test verdict's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// Its suite's CPU seconds (`test_seconds`) when kept: a slow-test
    /// verdict's, absent before verdicts kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suite_seconds: Option<f64>,
    pub reason: String,
}

/// How much a slow test kept may grow, as a share of its suite's CPU
/// seconds, before it is proposed again: half as much again. Load moves
/// every test's seconds together, so the share holds where seconds swing.
pub const KEPT_SLOWDOWN: f64 = 0.5;

impl Kept {
    /// Whether this verdict's test is test `id` of `suite`, whose text now
    /// hashes to `hash` (`None` where the run records no text), as kept: a
    /// redundant-test verdict's with its text unchanged (what it checks); a
    /// slow-test verdict's whatever its text, since it is kept against its
    /// time, which [`Kept::keeps`] holds.
    pub fn holds(&self, suite: &str, id: &str, hash: Option<&str>) -> bool {
        let text = hash.is_some() && hash == self.hash.as_deref();
        self.suite == suite && self.test == id && (self.kind == KeepKind::SlowTest || text)
    }

    /// Whether it keeps test `id` of `suite` (its text hashing to `hash`, as
    /// [`Kept::holds`] reads it), now taking `cpu` of the suite's `total` CPU
    /// seconds, from `kind`'s tasks: by its share of the suite, or by its
    /// seconds alone when kept without the suite's.
    pub fn keeps(&self, kind: KeepKind, suite: &str, id: &str, hash: Option<&str>, cpu: f64, total: f64) -> bool {
        let within = |now: f64, kept: f64| now <= kept * (1.0 + KEPT_SLOWDOWN);
        let time = match (self.seconds, self.suite_seconds) {
            (Some(kept), Some(of)) if of > 0.0 && total > 0.0 => within(cpu / total, kept / of),
            (Some(kept), _) => within(cpu, kept),
            (None, _) => true,
        };
        self.kind == kind && self.holds(suite, id, hash) && time
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeptFile {
    /// The first suite that counted it when it was kept, where `report`
    /// counts the verdict; it holds in every suite.
    pub suite: String,
    pub file: String,
    /// Its prod lines when it was kept.
    pub prod_lines: u64,
    /// The commits that changed it in the `DEEPEN_DAYS` before it was kept.
    pub commits_90d: u64,
    /// The commits that ever changed it, when it was kept.
    pub commits_total: u64,
    pub reason: String,
}

/// How much a kept file's prod lines may grow before it is proposed again:
/// half as many again.
pub const KEPT_GROWTH: f64 = 0.5;
/// How many commits may change a kept file before it is proposed again, as
/// a share of the commits that made it a candidate: as many again.
pub const KEPT_CHURN: f64 = 1.0;

impl KeptFile {
    /// Whether this verdict still holds for `file`, now `prod_lines` long and
    /// changed by `commits_total` commits in all, whichever suite counts it:
    /// size and churn are the file's.
    pub fn holds(&self, file: &str, prod_lines: u64, commits_total: u64) -> bool {
        let since = commits_total.saturating_sub(self.commits_total) as f64;
        self.file == file
            && (prod_lines as f64) < self.prod_lines as f64 * (1.0 + KEPT_GROWTH)
            && since < self.commits_90d as f64 * KEPT_CHURN
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeptSpan {
    pub suite: String,
    pub file: String,
    pub start: u32,
    pub end: u32,
    /// The function it starts in, when the coverage report names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    /// The hash of its lines' text when it was kept (`Span::hash`).
    pub hash: String,
    pub reason: String,
}

impl KeptSpan {
    /// Whether this verdict still holds for uncovered span `sp` of `suite`:
    /// the same lines of the same function, their text unchanged. A verdict
    /// recorded before slimfit left out LLVM's `<path>:` prefix still matches
    /// by its symbol.
    pub fn holds(&self, suite: &str, sp: &Span) -> bool {
        let function = self.function.as_deref().map(crate::formats::strip_path);
        self.suite == suite
            && (self.file.as_str(), self.start, self.end, function)
                == (sp.file.as_str(), sp.start, sp.end, sp.function.as_deref())
            && sp.hash.as_ref() == Some(&self.hash)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeptMutant {
    pub suite: String,
    /// Its name without its line and column (`model::unplaced`): an edit
    /// above it moves it, and the verdict stands. One that still ends in
    /// turtles' id was kept before slimfit read MoonBit's functions: its
    /// `at` and `hash` are of the whole file ([`KeptMutant::by_function`]).
    pub mutant: String,
    /// Its place in its function ([`measure::InFunction::at`]), which tells
    /// it from the same change elsewhere there; absent from a verdict from
    /// before they held it, which is on the change at every place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The hash of its function's text when it was kept
    /// ([`measure::InFunction::hash`]).
    pub hash: String,
    pub reason: String,
}

impl KeptMutant {
    /// Whether it names mutant `name` of `suite`, `at` its place in its
    /// function (`None`: not known, so any; nor is a verdict's own, of the whole file).
    pub fn names(&self, suite: &str, name: &str, at: Option<&str>) -> bool {
        let mutant = model::untagged(&self.mutant);
        self.suite == suite && mutant == model::unplaced(name) && (mutant != self.mutant || self.is_at(at))
    }

    /// This verdict as one is kept now. One of a whole file is placed in
    /// its function, or without `at` in each, as the file was when kept: a
    /// text of it, in the tree or HEAD's history, that has its hash.
    /// Itself when none has.
    pub fn by_function(&self, repo: &Path, tree: &Tree, cfg: &Config) -> Vec<KeptMutant> {
        self.placed_by_function(repo, tree, cfg).unwrap_or_else(|| vec![self.clone()])
    }

    fn placed_by_function(&self, repo: &Path, tree: &Tree, cfg: &Config) -> Option<Vec<KeptMutant>> {
        let mutant = Some(model::untagged(&self.mutant)).filter(|m| *m != self.mutant)?;
        let st = tree.suite(cfg, &self.suite).ok()?;
        let path = st.suite.mutated_file(mutant.split_once(": ")?.0);
        let kept = |text: &String| crate::test_shape::fnv(text) == self.hash;
        let now = st.resolver.read(&path).filter(kept);
        let text = now.or_else(|| git::history(repo, &path).ok()?.into_iter().find(kept))?;
        let ats = self
            .at
            .clone()
            .map_or_else(|| (1..=text.lines().count()).map(|l| format!("{l}:1")).collect(), |at| vec![at]);
        let placed = ats.iter().filter_map(|at| measure::in_function(st.suite.preset, &text, &format!("f:{at}: m")));
        let mut out: Vec<_> = placed
            .map(|now| {
                let at = self.at.as_ref().map(|_| now.at);
                KeptMutant { mutant: mutant.into(), at, hash: now.hash, ..self.clone() }
            })
            .collect();
        out.dedup();
        Some(out)
    }

    fn is_at(&self, at: Option<&str>) -> bool {
        self.at.is_none() || at.is_none() || self.at.as_deref() == at
    }

    /// Whether it still keeps mutant `name` of `suite`, which is `now` in its function.
    pub fn holds(&self, suite: &str, name: &str, now: &measure::InFunction) -> bool {
        self.names(suite, name, Some(&now.at)) && self.hash == now.hash
    }
}

/// A risen level of a trend a person accepted (`slimfit keep <suite>:<metric>
/// --kind rising-trend`): its rising-trend task stays away until the trend
/// rises past it by the trend's noise.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct KeptLevel {
    pub suite: String,
    /// `test_seconds` or `uncovered_lines`.
    pub metric: String,
    /// The level accepted: what the task read as the trend's level then.
    pub level: f64,
    pub reason: String,
}

impl KeptLevel {
    /// The level `levels` accept of `metric` in `suite`, if any.
    pub fn of(levels: &[KeptLevel], suite: &str, metric: &str) -> Option<f64> {
        levels.iter().find(|k| k.suite == suite && k.metric == metric).map(|k| k.level)
    }
}

/// What a [`KeptLevel`] prints, as the command pages name it.
pub const KEPT_LEVEL_HELP: &str = "each with `suite`, `metric` (`test_seconds` or `uncovered_lines`), `level` (the trend's level when kept) and `reason`";

/// What a [`KeptMutant`] prints, as the command pages name it.
pub const KEPT_MUTANT_HELP: &str = "each with `suite`, `mutant` (its name without its line and column, nor the `[m-<hex>]` a MoonBit one ends in, which changes with its line), `at` (its `<line>:<column>`, the line counted from its function's first, 1; absent from a verdict kept before slimfit recorded it), `hash` (of its function's text when kept) (a MoonBit verdict whose `mutant` still ends in `[m-<hex>]` is from before slimfit read MoonBit's functions: its `at` and `hash` are the whole file's, and it holds by its function as the file with that hash, in the tree or HEAD's history, has it; keeping it again rewrites it) and `reason`";

/// What a [`KeptSpan`] prints, as the command pages name it.
pub const KEPT_SPAN_HELP: &str = "each with `suite`, `file`, `start`, `end`, `function` (when known, without any `<path>:` prefix LLVM puts on a file-private symbol), `hash` (of its lines' text when kept) and `reason`";

/// What a [`KeptFile`] prints, as the command pages name it.
pub const KEPT_FILE_HELP: &str = "each with `suite` (the first in `slimfit.toml` that counted it when kept; the verdict holds in every suite), `file`, its `prod_lines`, `commits_90d` and `commits_total` (every commit that changed it) when kept, and `reason`";

/// What a [`Kept`] prints, as the command pages name it.
pub const KEPT_HELP: &str = "each with `suite`, `test`, `kind` (`slow-test`; absent for `redundant-test`), `hash` (of the test's text when kept; absent on a slow-test verdict in a suite whose run records no coverage per test), `seconds` and `suite_seconds` (its and its suite's CPU seconds when kept, for `slow-test`) and `reason`";

#[cfg(test)]
mod t {
    use super::*;
    use crate::model::Span;

    /// A kept file holds up to its thresholds and not at them: 100 prod
    /// lines hold at 149, not 150; 4 commits since its 4 in 90 days
    /// hold at 3, not 4.
    #[test]
    fn a_kept_file_holds_below_its_thresholds_only() {
        let k = KeptFile {
            suite: "s".into(),
            file: "f.rs".into(),
            prod_lines: 100,
            commits_90d: 4,
            commits_total: 10,
            reason: "r".into(),
        };
        let holds = |lines, total| k.holds("f.rs", lines, total);
        assert_eq!((holds(149, 13), holds(150, 13), holds(149, 14)), (true, false, false));
    }

    /// Given test times can all rise together on a busy machine
    /// When a maintainer wants to keep a slow or apparently redundant test
    /// Then reconsider slowness on a large rise in time share and redundancy on an edit
    #[test]
    fn a_slow_test_verdict_holds_to_its_share_and_a_redundant_one_to_its_text() {
        let test = |name: &'static str, hash: &'static str| (name, Some(hash));
        let slow = Kept {
            suite: "s".into(),
            test: "b::cut".into(),
            kind: KeepKind::SlowTest,
            hash: Some("h".into()),
            seconds: Some(0.694),
            suite_seconds: Some(4.91),
            reason: "r".into(),
        };
        let (kept, edited, other) = (test("b::cut", "h"), test("b::cut", "h2"), test("b::other", "h"));
        // A test whose run records no text, kept without its hash.
        let untexted = ("b::cut", None);
        let keeps =
            |(id, hash): (&str, Option<&str>), cpu, total| slow.keeps(KeepKind::SlowTest, "s", id, hash, cpu, total);
        // 2.27 s of 13.73 s, kept at 0.694 of 4.91: within 1.5 x its share, its text edited since.
        assert_eq!([kept, edited, untexted].map(|t| keeps(t, 2.27, 13.73)), [true; 3]);
        assert_eq!((keeps(edited, 3.5, 13.73), keeps(other, 2.27, 13.73)), (false, false));
        let holds = |k: &Kept, suite, (id, hash): (&str, Option<&str>)| k.holds(suite, id, hash);
        assert!(holds(&slow, "s", edited) && !holds(&slow, "s", other) && !holds(&slow, "t", edited));
        let unhashed = Kept { hash: None, ..slow.clone() };
        assert!(holds(&unhashed, "s", kept) && holds(&unhashed, "s", untexted));
        let redundant = Kept { kind: KeepKind::RedundantTest, seconds: None, suite_seconds: None, ..slow.clone() };
        assert_eq!([kept, edited, untexted].map(|t| holds(&redundant, "s", t)), [true, false, false]);
    }

    /// A kept span holds for the same lines of the same function, their text
    /// unchanged, in its own suite: grown past its lines, it does not.
    #[test]
    fn a_kept_span_holds_for_its_lines_as_kept_only() {
        let k = KeptSpan {
            suite: "s".into(),
            file: "a.rs".into(),
            start: 3,
            end: 6,
            function: Some("f".into()),
            hash: "h".into(),
            reason: "r".into(),
        };
        let sp = Span {
            file: "a.rs".into(),
            start: 3,
            end: 6,
            lines: 4,
            function: Some("f".into()),
            hash: Some("h".into()),
        };
        assert!(k.holds("s", &sp) && !k.holds("t", &sp));
        let grown = Span { end: 7, lines: 5, ..sp.clone() };
        let renamed = Span { function: Some("g".into()), ..sp.clone() };
        let unhashed = Span { hash: None, ..sp.clone() };
        assert_eq!([&grown, &renamed, &unhashed].map(|s| k.holds("s", s)), [false; 3]);
    }

    /// A kept span recorded with LLVM's `<path>:` prefix still matches the
    /// same symbol once the path is left out, while `::` paths stay whole.
    #[test]
    fn a_kept_span_recorded_with_a_path_prefix_still_matches() {
        let sym = "$s17BoltC20prepare33_ABCySb_tF";
        let sp = Span {
            file: "Conn.swift".into(),
            start: 81,
            end: 197,
            lines: 117,
            function: Some(sym.into()),
            hash: Some("h".into()),
        };
        let k = KeptSpan {
            suite: "sender".into(),
            file: "Conn.swift".into(),
            start: 81,
            end: 197,
            function: Some(format!("/wt-a/.slimfit/out/sender/stage/Conn.swift:{sym}")),
            hash: "h".into(),
            reason: "r".into(),
        };
        assert!(k.holds("sender", &sp));
        assert!(!k.holds("sender", &Span { function: Some("$sOther".into()), ..sp.clone() }));
        let rust_k = KeptSpan { function: Some("A::call".into()), ..k };
        assert!(!rust_k.holds("sender", &Span { function: Some("B::call".into()), ..sp }));
    }

    /// Given a MoonBit survivor kept as equivalent, whose name ends in turtles' id
    /// When lines are added above its function, which changes that id
    /// Then it stays kept, its twin does not, and it returns once its function changes;
    /// so does a verdict kept when slimfit hashed the whole file, its id in `mutant`,
    /// once that file is in git's history, and keeping its twin leaves it be.
    #[test]
    fn a_moved_moonbit_mutant_stays_kept_until_its_function_changes() {
        use crate::measure::t::git;
        use crate::model::Candidate;
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        let write = |file: &str, text: &str| std::fs::write(repo.join(file), text).unwrap();
        let text = "///|\nfn g() -> Int {\n  1\n}\n\n///|\nfn f(x : Int) -> Bool {\n  x < 255 || x < 9\n}\n";
        write("slimfit.toml", "[[suite]]\nname = \"m\"\npreset = \"moonbit\"\n");
        write("moon.mod.json", "{}");
        write("a.mbt", text);
        git(repo, &["init", "-q"]);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "kept here"]);
        let name = |line: u32, column: u32| format!("a.mbt:{line}:{column}: replace < with <= in f [m-{line}{column}]");
        let open = || Session::open(&crate::git::open(repo).unwrap()).unwrap();
        // The columns of `f`'s two mutants on `line` that `kept` keeps, the file being `text`.
        let held = |kept: &[KeptMutant], text: &str, line: u32| {
            write("a.mbt", text);
            let s = open();
            let c = |column| Candidate { name: name(line, column), file: "a.mbt".into(), line, ..Default::default() };
            let candidates = [5, 16].map(|column| ("m".to_string(), c(column)));
            let held = measure::sample::kept(&s.repo, &s.tree, &s.cfg, &candidates, kept);
            [5, 16].map(|column| held.contains(&("m".to_string(), name(line, column))))
        };
        let moved = format!("// moved\n{text}");
        let edited = moved.replace("x < 9", "x < 8");
        let mut s = open();
        keep_mutant(&mut s, name(8, 5), "r".into()).unwrap();
        let now = s.base.kept_mutants.clone();
        assert_eq!(now[0].mutant, "a.mbt: replace < with <= in f");
        let old = |at: Option<&str>| KeptMutant {
            mutant: "a.mbt: replace < with <= in f [m-85]".into(),
            at: at.map(String::from),
            hash: crate::test_shape::fnv(text),
            ..now[0].clone()
        };
        for (kept, twin) in [(now.clone(), false), (vec![old(Some("8:5"))], false), (vec![old(None)], true)] {
            assert_eq!(held(&kept, text, 8), [true, twin], "{kept:?}");
            assert_eq!(held(&kept, &moved, 9), [true, twin], "{kept:?}");
            assert_eq!(held(&kept, &edited, 9), [false; 2], "{kept:?}");
        }
        write("a.mbt", &moved);
        let mut s = open();
        s.base.kept_mutants = vec![old(Some("8:5"))];
        keep_mutant(&mut s, name(9, 16), "twin".into()).unwrap();
        assert_eq!(held(&s.base.kept_mutants, &moved, 9), [true; 2], "{:?}", s.base.kept_mutants);
        keep_mutant(&mut s, name(9, 5), "again".into()).unwrap();
        let reasons: Vec<&str> = s.base.kept_mutants.iter().map(|k| k.reason.as_str()).collect();
        assert_eq!(reasons, ["twin", "again"]);
    }
}
