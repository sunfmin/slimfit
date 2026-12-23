//! Moon reports one profile for the entire invocation. Only rerun named,
//! passing scenarios, and keep the sample out of suite metrics (ADR 0027).

use super::{OUT, Run, quoted, test_source};
use crate::formats;
use crate::landing::SuiteTree;
use crate::loc::Kind;
use crate::model::{Measurement, ReachTest, Scenarios, TestCase};
use crate::preset::Preset;
use crate::session::Session;
use crate::tasks::LISTED_PER_KIND;
use crate::tools::{MOON_TEST, TEST_ARGS_ENV};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) fn prepare(run: &Run, st: &SuiteTree, tests: &[TestCase]) -> Scenarios {
    let mut sample = Scenarios::default();
    let suite = run.suite;
    let preset = Preset::Moonbit.suite();
    let args: Vec<_> = suite.test_args.split_whitespace().collect();
    if suite.test_command != preset.test_command
        || suite.tests_report != preset.tests_report
        || suite.coverage_report != preset.coverage_report
        || !matches!(args.as_slice(), [] | ["--target", "native" | "wasm-gc" | "wasm" | "llvm" | "js"])
    {
        sample.skipped.insert("unsupported MoonBit command or test_args".into(), tests.len());
        return sample;
    }
    let report = std::fs::read_to_string(run.out.join(MOON_TEST)).unwrap_or_default();
    let mut cases: Vec<_> = formats::moon_tests(&report).collect();
    cases.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    let mut counts = BTreeMap::new();
    for t in tests {
        *counts.entry(&t.id).or_insert(0) += 1;
    }
    let mut collect_one = |case: TestCase, line| {
        if !case.passed {
            return Err("failed");
        }
        let (binary, name) = case.id.split_once("::").ok_or("missing location")?;
        if counts.get(&case.id) != Some(&1) || name.is_empty() || name.contains(['*', '?']) {
            return Err("ambiguous test selector");
        }
        let file = run.root.join(binary);
        let file = file
            .strip_prefix(&st.resolver.repo)
            .ok()
            .and_then(Path::to_str)
            .filter(|p| st.totals.files.contains_key(*p))
            .ok_or("missing local source")?;
        let text = st.resolver.read(file).ok_or("missing local source")?;
        if line == 0 || !text.lines().nth(line as usize - 1).is_some_and(crate::moonbit_source::is_test) {
            return Err("missing test block");
        }
        if !crate::rethink::has_scenario(&text, line) {
            return Err("no valid Given/When/Then");
        }
        let source = test_source(file, line, &st.resolver, Preset::Moonbit).ok_or("missing test block")?;
        sample.pending.push(ReachTest { binary: binary.into(), name: name.into(), source: Some(source) });
        Ok(())
    };
    for (case, line) in cases {
        if let Err(reason) = collect_one(case, line) {
            *sample.skipped.entry(reason.into()).or_default() += 1;
        }
    }
    sample
}

/// The first listing measures one batch. Only an explicit request advances
/// it. Keep the earlier evidence for deduplication and linked comparisons.
pub fn scenarios(session: &Session, m: &mut Measurement, more: bool) -> anyhow::Result<()> {
    let out = session.repo.join(OUT);
    let mut changed = false;
    for suite in &mut m.suites {
        let Some(sample) = &mut suite.scenarios else { continue };
        if sample.pending.is_empty() || (sample.started && !more) {
            continue;
        }
        let st = session.tree.suite(&session.cfg, &suite.suite)?;
        let run = Run::new(&session.repo, &st.suite, out.join(&suite.suite));
        // A test run read from the cache made no directory.
        std::fs::create_dir_all(&run.out)?;
        sample.started = true;
        changed = true;
        for test in sample.pending.drain(..LISTED_PER_KIND.min(sample.pending.len())) {
            match isolated(&run, st, &test) {
                Some(lines) if !lines.is_empty() => {
                    sample.reach.tests.push(test);
                    sample.reach.lines.get_or_insert_default().push(lines);
                }
                result => {
                    let reason =
                        if result.is_none() { "missing isolated pass or coverage" } else { "no production hits" };
                    *sample.skipped.entry(reason.into()).or_default() += 1;
                }
            }
        }
    }
    if changed {
        super::save(&session.repo, &session.tree, m, false)?;
    }
    Ok(())
}

fn isolated(suite: &Run, st: &SuiteTree, test: &ReachTest) -> Option<BTreeMap<String, Vec<u32>>> {
    let dir = tempfile::tempdir_in(&suite.out).ok()?;
    let run = Run { suite: suite.suite, root: suite.root.clone(), out: dir.path().into() };
    let args =
        format!("{} {} --filter {}", run.suite.test_args, quoted(&format!("./{}", test.binary)), quoted(&test.name));
    // A failed clean would mix the preceding run into this one.
    let command = format!("set -e\n{}", run.suite.test_command);
    let (log, ok) = run.shell(&command, "test", &[(TEST_ARGS_ENV.into(), args.into())]).ok()?;
    let report = std::fs::read_to_string(run.out.join(MOON_TEST)).ok()?;
    let line = test.source.as_ref()?.line;
    if !ok
        || !report.lines().any(|l| l == "Total tests: 1, passed: 1, failed: 0.")
        || !formats::moon_tests(&report).map(|(t, l)| (t.id, t.passed, l)).eq([(test.id(), true, line)])
    {
        return None;
    }
    let coverage = run.read("coverage_report", &run.suite.coverage_report, &log, formats::read_coverage).ok()?;
    let mut lines = BTreeMap::new();
    for (path, hits) in coverage.lines {
        let file = path.strip_prefix(&st.resolver.repo)?;
        let Some((Kind::Source, source)) = st.totals.files.get(file) else { continue };
        let ran: Vec<_> =
            hits.into_iter().filter_map(|(l, h)| (h > 0 && source.is_source_line(l)).then_some(l)).collect();
        if !ran.is_empty() {
            lines.insert(file.into(), ran);
        }
    }
    Some(lines)
}
