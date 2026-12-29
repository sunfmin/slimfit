//! What slimfit does: `handle` answers a command, reading and changing the
//! repository and running git and the suites' tools. The binary crate parses
//! the command line into the `Request` and prints the `Answer`.

mod config;
mod doctor;
mod failures;
mod fault;
#[cfg(test)]
mod fixtures;
mod formats;
mod git;
mod go_source;
mod growth;
mod keep;
mod landing;
mod listing;
mod loc;
mod measure;
mod model;
mod moonbit_source;
mod preset;
mod python_source;
mod ratchet;
#[cfg_attr(windows, path = "records_windows.rs")]
mod records;
mod report;
mod rethink;
mod rust_source;
mod select;
mod session;
mod tasks;
mod test_shape;
mod tools;
#[cfg(windows)]
mod windows;
mod workspace;

use anyhow::Result;
use preset::Preset;
use serde_json::{Value, json};
use session::Session;
use slimfit_core::{Answer, Command, EXIT_ERROR, EXIT_OK, EXIT_VIOLATION, Request};

/// Run as `cargo-nextest`, `moon` or `go` (first on PATH during a mutants
/// run), the shim that judges a mutant's tests (ADR 0007, 0018, 0023), which
/// never returns; under any other name, nothing.
pub fn shim(args: &[std::ffi::OsString]) {
    let name = args.first().and_then(|a| std::path::Path::new(a).file_name()?.to_str());
    #[cfg(windows)]
    let name = name.map(|n| n.strip_suffix(".exe").unwrap_or(n));
    match name {
        Some(select::SHIM) => select::shim(args.to_vec()),
        Some(select::moon::SHIM) => select::moon::shim(args.to_vec()),
        Some(select::go::SHIM) => select::go::shim(args.to_vec()),
        _ => {}
    }
}

/// `help` with the tables and constants the manual's pages name.
pub fn manual(help: agent_help::Help) -> agent_help::Help {
    let check = config::CheckConfig::default();
    help.table::<ratchet::Bound>("bound")
        .constant("EXIT_OK", EXIT_OK)
        .constant("EXIT_ERROR", EXIT_ERROR)
        .constant("EXIT_VIOLATION", EXIT_VIOLATION)
        .constant("ACCEPT_COMMANDS", prose_list(tasks::TaskKind::accepts().iter().map(|c| format!("`{c}`")), "or"))
        .constant("LANGUAGES", languages("and"))
        .constant("TEST_ARGS_READERS", languages_where(config::Suite::reads_test_args))
        .constant("DIFF_LIMITED", languages_where(|s| !s.mutants_diff_flag.is_empty()))
        .constant("REACHED", languages_where(|s| s.mutants_tests == config::MutantTests::Reached))
        .constant("PER_TEST", languages_where(|s| !s.reach_report.path.is_empty()))
        .constant(
            "SHAPED",
            prose_list(
                Preset::all().iter().filter(|p| test_shape::reads(**p)).map(|p| p.language().to_string()),
                "and",
            ),
        )
        .constant("TIMEOUT_FLOOR", select::TIMEOUT_FLOOR)
        .constant("TIMEOUT_FACTOR", select::TIMEOUT_FACTOR)
        .constant("MUTANTS_MEMORY", select::memory::DEFAULT_MIB)
        .constant("MEMORY_EXIT", select::memory::OVER)
        .table::<doctor::Kind>("finding")
        .constant("BUSY_LOAD", doctor::BUSY)
        .constant("MOON_PLACES", tools::MOON_PLACES)
        .constant("COVERAGE_SLACK", check.coverage_slack)
        .constant("GROWTH_ALLOWANCE", check.growth_allowance)
        .constant("GROWTH_RECORDS", growth::RECORDS_HELP)
        .constant("LISTED_PER_KIND", tasks::LISTED_PER_KIND)
        .constant("LISTED_DEEPEN", tasks::LISTED_DEEPEN)
        .constant("DEEPEN_DAYS", tasks::DEEPEN_DAYS)
        .constant("TREND_LANDINGS", tasks::TREND_LANDINGS)
        .constant("TREND_MIN", tasks::TREND_MIN)
        .constant("TREND_DAYS", tasks::TREND_DAYS)
        .constant("TIME_NOISE", format!("{:.0}%", tasks::TIME_NOISE * 100.0))
        .constant("MERGE_OVERLAP", format!("{:.0}%", tasks::MERGE_OVERLAP * 100.0))
        .constant("COMMON_LINES", format!("{:.0}%", tasks::COMMON_LINES * 100.0))
        .constant("METRICS", model::METRICS_HELP)
        .constant("VIOLATION", ratchet::VIOLATION_HELP)
        .constant("TREND", ratchet::TREND_HELP)
        .constant("NEW_SPANS", ratchet::NEW_SPANS_HELP)
        .constant("LANDING", landing::HELD_HELP)
        .constant("RECORDS", landing::RECORDS_HELP)
        .constant("PICKED", landing::PICKED_HELP)
        .constant("HISTORY_SUITE", report::LINES_HELP)
        .constant("RATE", report::RATE_HELP)
        .constant("SAMPLE", measure::sample::SAMPLE_HELP)
        .constant("SAMPLE_FILE", measure::sample::FILE)
        .constant("SAMPLE_DRAWN", measure::sample::DRAWN)
        .constant("SAMPLE_COST", measure::sample::COST)
        .constant("CANDIDATE", listing::ENTRY_HELP)
        .constant("FUNCTION", listing::FUNCTION_HELP)
        .constant("LISTING_LEFT_OUT", listing::LEFT_OUT_HELP)
        .constant("BUDGET", listing::BUDGET)
        .constant("EXAMPLES", listing::EXAMPLES)
        .constant("EXPAND", listing::EXPAND)
        .constant("PICK", model::PICK_HELP)
        .constant("LEFT_OUT", landing::LEFT_OUT_HELP)
        .constant("LOOSENING", ratchet::LOOSENING_HELP)
        .constant("KEPT", keep::KEPT_HELP)
        .constant("KEPT_SLOWDOWN_TIMES", 1.0 + keep::KEPT_SLOWDOWN)
        .constant("KEPT_FILE", keep::KEPT_FILE_HELP)
        .constant("KEPT_SPAN", keep::KEPT_SPAN_HELP)
        .constant("KEPT_MUTANT", keep::KEPT_MUTANT_HELP)
        .constant("KEPT_LEVEL", keep::KEPT_LEVEL_HELP)
        .constant("KEPT_GROWTH", format!("{:.0}%", keep::KEPT_GROWTH * 100.0))
        .constant("KEPT_CHURN", keep::KEPT_CHURN)
        .constant("MEASURE_REFUSALS", measure::refusals_help())
        .constant("SAID_PER_TEST", failures::PER_TEST)
        .constant("SAID_IN_ALL", failures::IN_ALL)
        .constant("CACHE_PITFALL", measure::CACHE_HELP)
        .constant("PRESETS", preset::table())
        .constant("TYPESCRIPT_TEST", Preset::Typescript.suite().test_command)
        .constant("SUITE_FIELDS", preset::fields())
}

/// `items` as prose: `a`, `a and b`, `a, b and c`, with `conjunction` for "and".
fn prose_list(items: impl IntoIterator<Item = String>, conjunction: &str) -> String {
    let mut items: Vec<String> = items.into_iter().collect();
    let last = items.pop().unwrap_or_default();
    if items.is_empty() { last } else { format!("{} {conjunction} {last}", items.join(", ")) }
}

/// The languages slimfit has a preset for.
fn languages(conjunction: &str) -> String {
    prose_list(Preset::all().iter().map(|p| p.language().to_string()), conjunction)
}

/// The languages whose preset has `property`.
fn languages_where(property: impl Fn(&config::Suite) -> bool) -> String {
    let presets = Preset::all().iter().filter(|p| property(&p.suite()));
    prose_list(presets.map(|p| p.language().to_string()), "and")
}

/// Answers `request`.
pub fn handle(request: Request) -> Answer {
    let answer = run(request).and_then(|json| Ok(serde_json::from_value(json)?));
    answer.unwrap_or_else(|e| Answer::Refused { error: fault::of(e) })
}

fn run(Request { repo, command }: Request) -> Result<Value> {
    let start = repo.map_or_else(std::env::current_dir, Ok)?;
    let head = git::open(&start)?;
    let repo = head.top.clone();
    // Measurements may write the cache before the record is ready.
    if matches!(command, Command::RecordMutants { .. } | Command::Ratchet { .. }) {
        records::directory(&repo, measure::OUT, false).map_err(|e| records::conflict(measure::OUT, e))?;
    }
    match command {
        Command::Init { dry_run } => {
            let mut writes = Writes { repo: &repo, dry_run, would: Default::default() };
            let created = !repo.join(config::FILE).exists();
            let cfg = if created {
                let suites = config::detect(&git::worktree(&head)?.files);
                if suites.is_empty() {
                    return Err(fault::fault(
                        format!("no {} project found in {}", languages("or"), repo.display()),
                        format!(
                            "write {} by hand: a `[[suite]]` with name, preset (the language nearest yours) and \
                             root, overriding test_command, tests_report and coverage_report; then `slimfit init`",
                            config::FILE
                        ),
                    ));
                }
                let text = toml::to_string_pretty(&config::Config { suites, ..Default::default() })?;
                writes.put(config::FILE, &text)?;
                config::parse(&repo, &text)
            } else {
                config::load(&repo)
            };
            writes
                .put(".gitignore", &gitignore(&std::fs::read_to_string(repo.join(".gitignore")).unwrap_or_default()))?;
            // Opened after the writes above: the tree is measured as it is now.
            let s = Session::of(&head, cfg)?;
            let m = s.measure(measure::Options { fresh: true, dry_run, ..Default::default() })?;
            let suites = m.suites.iter().map(|s| (s.suite.clone(), s.metrics.clone())).collect();
            let base = ratchet::Baseline::next(&s.base, suites, &m);
            writes.put(ratchet::FILE, &ratchet::render(&base)?)?;
            Ok(writes.answer(json!({
                "config": if created { "written" } else { "kept" },
                "suites": s.cfg.suites.iter().map(|s| s.resolve()).collect::<Vec<_>>(),
                "baseline": base.suites,
                "next": "commit slimfit.toml, .slimfit/baseline.json and .gitignore; then `slimfit next`",
            })))
        }
        Command::Next { all, plan, kind, fresh, sample, more_scenarios } => {
            let s = Session::open(&head)?;
            let mut m = s.measure(measure::Options { fresh, ..Default::default() })?;
            if s.cfg.auto_rethink && kind.is_none_or(|k| k == tasks::TaskKind::Rethink) {
                measure::scenarios(&s, &mut m, more_scenarios)?;
            }
            let mut list = tasks::next(&repo, &s.tree, &s.cfg, &m, &s.base, kind)?;
            if sample.is_some() {
                list.sample_moved();
            }
            Ok(list.answer(all, plan))
        }
        Command::Check { target, growth: true, .. } => {
            let s = Session::open(&head)?.against(target);
            let allowance = s.cfg.check.growth_allowance;
            let landing = landing::hold(&repo, &s.cfg, &s.tree, false)?;
            let fix = landing.as_ref().and_then(|h| ratchet::growth_violation(h, allowance)).map(|v| v.fix);
            let next = if fix.is_some() { "do as `fix` says, then `slimfit check`" } else { "no growth record is due" };
            Ok(json!({
                "growth": landing.as_ref().map(|h| h.growth),
                "allowance": allowance,
                "owed": fix.is_some(),
                "fix": fix,
                "landing": landing,
                "next": next,
            }))
        }
        Command::Check { mutants: Some(names), why, function, target, sample, .. } if names.is_empty() => {
            let s = Session::open(&head)?.against(target);
            if sample.is_some() {
                return Err(fault::fault(
                    "--sample with a listing (`--mutants` and no name)",
                    "list first; then give `--sample <N>` to the run of the picks, `--mutants <name>... --why <why>...`",
                ));
            }
            if !why.is_empty() {
                return Err(fault::fault(
                    "--why without a mutant's name",
                    "give each pick's name to `--mutants`, in the order of `--why`",
                ));
            }
            let candidates = measure::candidates(&repo, &s.cfg, &s.tree);
            let mut landing = landing::hold(&repo, &s.cfg, &s.tree, false)?;
            if let Some(h) = &mut landing {
                h.weigh(&candidates);
            }
            let measure::Candidates { by_suite, not_alone, left_out } = candidates?;
            let notes = [not_alone, left_out].concat();
            let mut answer = json!({ "landing": landing, "notes": notes });
            let listing = listing::of(&by_suite, &Default::default(), &function, listing::size(&answer));
            answer["next"] = listing.next(landing.is_some_and(|h| !h.unrecorded.is_empty())).into();
            answer.as_object_mut().unwrap().extend(serde_json::to_value(&listing)?.as_object().unwrap().clone());
            Ok(answer)
        }
        Command::Check { mutants, why, fresh, function, target, sample, .. } => {
            if !function.is_empty() {
                return Err(fault::fault(
                    "--function with a mutant's name",
                    format!(
                        "list a function's candidates with `{}`, no name; then pick by `--mutants <name>`",
                        listing::EXPAND
                    ),
                ));
            }
            let s = Session::open(&head)?;
            if sample.is_some() {
                measure::sample::check_target(&repo, &s.cfg.check, target.as_deref())?;
            }
            let s = s.against(target);
            let scope = measure::Mutants::of(mutants.unwrap_or_default(), why)?;
            let with_mutants = scope != measure::Mutants::None;
            let m =
                s.measure(measure::Options { mutants: scope, fresh, timed: !with_mutants, ..Default::default() })?;
            eprint!("{}", failures::said(&m.suites));
            if m.with_mutants {
                landing::remember_firsts(&repo, s.tree.wt.head.commit.as_deref(), &m)?;
            }
            let mut landing = landing::hold(&repo, &s.cfg, &s.tree, m.with_mutants)?;
            if let Some(h) = landing.as_mut().filter(|h| h.listing_decides()) {
                h.weigh(&measure::candidates(&repo, &s.cfg, &s.tree));
            }
            let mut v = ratchet::check(&s.base, &m, &s.cfg.check, landing.as_ref());
            tasks::read_landings(&repo, &mut v);
            let sampled = match sample {
                Some(n) => Some(sampled_of(&s, &m, n)?),
                None => None,
            };
            let next = if !v.ok {
                "fix each violation as its `fix` says, then `slimfit check` again"
            } else if !v.improved.is_empty() || !v.new_suites.is_empty() || with_mutants || sampled.is_some() {
                "slimfit ratchet, then commit"
            } else {
                "slimfit next"
            };
            Ok(
                json!({ "verdict": v, "landing": landing, "metrics": metrics_of(&m), "mutated": mutated_of(&m), "sampled": sampled, "next": next }),
            )
        }
        Command::Ratchet { loosen, reason, fresh, dry_run, target } => {
            let s = Session::open(&head)?.against(target);
            let old = &s.base;
            // Timed as a gate times it: a test run inside `--mutants` takes the
            // time of one of the same files, or runs again.
            let m = s.measure(measure::Options { fresh, dry_run, timed: true, ..Default::default() })?;
            let start = landing::start_baseline(&s)?;
            let new = ratchet::ratchet(old, &start, &m, &s.cfg.check, &loosen, reason.as_deref())?;
            let mut writes = Writes { repo: &repo, dry_run, would: Default::default() };
            // Check the sample before moving the baseline (ADR 0011).
            let sample = measure::sample::cached(&repo, &s.tree, &s.cfg)?.map(|s| s.file()).transpose()?;
            let mut changed = sample.as_ref().map_or(Ok(false), |(path, text)| writes.record(path, text))?;
            if new != *old {
                writes.put(ratchet::FILE, &ratchet::render(&new)?)?;
                changed = true;
            }
            let next = if changed {
                "commit .slimfit/ with the change it records; then `slimfit next`"
            } else {
                "nothing to ratchet: the baseline already holds this measurement; `slimfit next`"
            };
            Ok(writes.answer(json!({
                "changed": changed,
                "baseline": new.suites,
                "loosened": new.loosened,
                "sample": sample.map(|(path, _)| path),
                "next": next,
            })))
        }
        Command::RecordMutants { no_mutants, picker, author, fresh, dry_run, target } => {
            let s = Session::open(&head)?.against(target);
            // Untimed: the picks' own run is recorded as it is, its tests not run again.
            let m = s.measure(measure::Options { fresh, dry_run, ..Default::default() })?;
            let (path, text, left_out) = landing::record_mutants(&s, &m, no_mutants, &picker, &author)?;
            let mut answer =
                record(&repo, dry_run, &path, &text, "commit .slimfit/mutants/ with the change; then `slimfit next`")?;
            answer["left_out"] = json!(left_out);
            if !dry_run && answer["changed"] == true {
                landing::forget_firsts(&repo)?;
            }
            Ok(answer)
        }
        Command::RecordGrowth { growth, dry_run } => {
            let s = Session::open(&head)?;
            let lines = landing::hold(&repo, &s.cfg, &s.tree, false)?.map_or(0, |h| h.growth);
            let (path, text) = landing::file_in(growth::DIR, &growth::Record::of(growth, &s.tree.wt.key, lines)?)?;
            Ok(record(&repo, dry_run, &path, &text, "commit .slimfit/growth/ with the change; then `slimfit next`")?)
        }
        Command::RecordRethink { review, dry_run } => rethink::record(&Session::open(&head)?, review, dry_run),
        Command::Keep { test, mutant, kind, reason } => {
            let mut s = Session::open(&head)?;
            let measurement = keep::record(&mut s, test, mutant, kind, reason)?;
            std::fs::write(repo.join(crate::ratchet::FILE), ratchet::render(&s.base)?)?;
            Ok(json!({
                "kept": s.base.kept,
                "kept_files": s.base.kept_files,
                "kept_spans": s.base.kept_spans,
                "kept_mutants": s.base.kept_mutants,
                "kept_levels": s.base.kept_levels,
                "measurement": measurement,
                "next": "commit .slimfit/baseline.json; then `slimfit next`",
            }))
        }
        Command::Doctor => {
            let host = doctor::Host::current();
            let findings = doctor::diagnose(&repo, &host);
            let next = findings.first().map_or("slimfit next".to_string(), |f| f.fix.clone());
            Ok(json!({ "findings": findings, "host": host, "next": next }))
        }
        Command::Report { commits, points, fresh, by, lines_only } => {
            let s = Session::open(&head)?;
            let globs = report::By::new(&by)?;
            let (lines, by_dir) = report::lines(&repo, &s.cfg, &globs)?;
            let current = match lines_only {
                true => json!(lines),
                false => metrics_of(&s.measure(measure::Options { fresh, ..Default::default() })?),
            };
            let history = report::history(&repo, &s.cfg, commits, points, &globs)?;
            let records = landing::records(&repo)?;
            let growth_records = growth::Records::read(&repo)?;
            let mut answer = json!({
                "current": current,
                "baseline": s.base.suites,
                "loosened": s.base.loosened,
                "history": history,
                "trends": tasks::trends(&repo, &s.cfg, &s.base.kept_levels),
                "mutants_records": records,
                "growth_records": growth_records,
                "next": "slimfit next",
            });
            if !by.is_empty() {
                answer["by"] = json!(by_dir);
            }
            Ok(answer)
        }
    }
}

/// The sample of `n` drawn and run over the session's range (`check
/// --sample`): its record, where `ratchet` writes it, and its survivors as
/// tasks; with the notes on the mutants left out.
fn sampled_of(s: &Session, m: &model::Measurement, n: usize) -> Result<serde_json::Value> {
    let sampled = measure::sample::sample(&s.repo, &s.tree, &s.cfg, m, n, &s.base.kept_mutants)?;
    Ok(json!({
        "record": sampled.sample,
        "path": sampled.sample.file()?.0,
        "counts": sampled.counts(),
        "tasks": tasks::sampled(&sampled),
        "notes": sampled.notes,
    }))
}

fn metrics_of(m: &model::Measurement) -> serde_json::Value {
    m.suites.iter().map(|s| (s.suite.clone(), json!(s.metrics))).collect::<serde_json::Map<_, _>>().into()
}

/// Per suite, what the mutation run covered and found in the change.
fn mutated_of(m: &model::Measurement) -> serde_json::Value {
    if !m.with_mutants {
        return serde_json::Value::Null;
    }
    m.suites.iter().map(|s| (s.suite.clone(), json!(s.mutated))).collect::<serde_json::Map<_, _>>().into()
}

/// The answer of a command that writes one record, `text` at `path`:
/// written unless the same record is there.
fn record(repo: &std::path::Path, dry_run: bool, path: &str, text: &str, next: &str) -> Result<serde_json::Value> {
    let mut writes = Writes { repo, dry_run, would: Default::default() };
    let changed = writes.record(path, text)?;
    Ok(writes.answer(json!({ "record": path, "changed": changed, "next": next })))
}

/// The files a command writes, by path in the repo: written at once, or in
/// a dry run only collected, those that would change, for its answer.
struct Writes<'a> {
    repo: &'a std::path::Path,
    dry_run: bool,
    would: serde_json::Map<String, serde_json::Value>,
}

impl Writes<'_> {
    fn record(&mut self, path: &str, text: &str) -> Result<bool> {
        let changed = records::save(self.repo, path, text, self.dry_run)?;
        if changed && self.dry_run {
            self.would.insert(path.into(), text.into());
        }
        Ok(changed)
    }

    fn put(&mut self, path: &str, text: &str) -> Result<()> {
        let file = self.repo.join(path);
        if std::fs::read_to_string(&file).is_ok_and(|old| old == text) {
            return Ok(());
        }
        if self.dry_run {
            self.would.insert(path.into(), text.into());
        } else {
            std::fs::create_dir_all(file.parent().expect("a path in the repo"))?;
            std::fs::write(file, text)?;
        }
        Ok(())
    }

    /// The command's answer; in a dry run with `would_write`, and `next`
    /// says to run it for real.
    fn answer(self, mut v: serde_json::Value) -> serde_json::Value {
        if self.dry_run {
            v["would_write"] = self.would.into();
            v["next"] = "if `would_write` is what you want, run the same command without --dry-run".into();
        }
        v
    }
}

/// `.gitignore`'s text with the output directory ignored: added once, on a
/// line of its own; an existing `/.../` entry counts.
fn gitignore(text: &str) -> String {
    if text.lines().any(|l| l.trim() == measure::OUT || l.trim() == format!("/{}/", measure::OUT)) {
        return text.into();
    }
    let sep = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
    format!("{text}{sep}{}\n", measure::OUT)
}

#[cfg(test)]
mod gitignore_tests {
    use super::{gitignore, measure::OUT};

    /// The output directory is ignored once: added after any text (on its own
    /// line), never twice, and an existing `/.../` entry counts.
    #[test]
    fn gitignore_adds_the_output_dir_once() {
        assert_eq!(gitignore(""), format!("{OUT}\n"));
        assert_eq!(gitignore("target"), format!("target\n{OUT}\n"));
        assert_eq!(gitignore("target\n"), format!("target\n{OUT}\n"));
        for kept in [format!("a\n {OUT} \nb"), format!("/{OUT}/\nb\n"), format!("b\n/{OUT}/")] {
            assert_eq!(gitignore(&kept), kept);
        }
    }
}

#[cfg(test)]
mod answer_tests {
    use super::{fault::Fault, handle};
    use crate::growth;
    use crate::measure::t::{git, sample_repo};
    use crate::model::MutantStatus;
    use serde_json::{Value, json};
    use slimfit_core::Answer;
    use std::path::Path;

    fn slimfit(repo: &Path, args: &str) -> Result<(Value, u8), Vec<Fault>> {
        slimfit_args(repo, &args.split_whitespace().collect::<Vec<_>>())
    }

    fn faults(repo: &Path, args: &str) -> Vec<Fault> {
        slimfit(repo, args).unwrap_err()
    }

    /// Plain `check{args}`'s `unrecorded_growth`, held to what `check --growth{args}` answers of the same tree
    /// (`growth`, `owed`, `fix`); with both answers, `--growth`'s first.
    fn unrecorded_growth(repo: &Path, args: &str) -> (Value, Option<Value>, Value) {
        let (owes, _) = slimfit(repo, &format!("check --growth{args}")).unwrap();
        let (out, _) = slimfit(repo, &format!("check{args}")).unwrap();
        let violation = out["verdict"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["metric"] == "unrecorded_growth")
            .cloned();
        let fix = violation.as_ref().map_or(Value::Null, |v| v["fix"].clone());
        assert_eq!(
            (&owes["growth"], owes["owed"].as_bool(), &owes["fix"]),
            (&out["landing"]["growth"], Some(violation.is_some()), &fix),
            "check --growth{args}: {owes:#}"
        );
        (owes, violation, out)
    }

    /// Each fault of a command line, a place and a repo carries its fix;
    /// slimfit.toml's and the baseline's are named together.
    #[test]
    fn a_failure_names_every_fault_with_its_fix() {
        let gone = faults(Path::new("/nonexistent"), "next");
        assert_eq!(gone[0].fault, "/nonexistent is not a directory");
        assert!(gone[0].fix.starts_with("run slimfit inside the repository, or pass `--repo <its path>`"));
        let dir = tempfile::tempdir().unwrap();
        let f = faults(dir.path(), "next");
        assert!(f[0].fault.contains("is not inside a git repository") && f[0].fix == gone[0].fix, "{f:?}");
        // `init` records no mutants: it takes no `--no-mutants`.
        let f = faults(dir.path(), "init --no-mutants why");
        assert!(f[0].fault.contains("unexpected argument '--no-mutants'"), "{f:?}");
        let f = faults(dir.path(), "nxt");
        assert_eq!(f[0].fault, "unrecognized subcommand 'nxt'");
        assert!(f[0].fix.starts_with("correct the command line (tip: some similar subcommands exist: 'init', 'next')"));

        git(dir.path(), &["init", "-q"]);
        // `--function` narrows only the no-name listing: with a pick it is refused, the listing named.
        let f = faults(dir.path(), "check --mutants n --function f");
        assert_eq!(f[0].fault, "--function with a mutant's name", "{f:?}");
        assert!(f[0].fix.contains(crate::listing::EXPAND), "{f:?}");
        let f = faults(dir.path(), "init");
        assert!(
            f[0].fault.starts_with("no Rust, Go, Swift, Xcode, Kotlin, TypeScript, Python or MoonBit project found"),
            "{f:?}"
        );
        assert!(f[0].fix.starts_with("write slimfit.toml by hand: a `[[suite]]` with name, preset"), "{f:?}");
        std::fs::create_dir(dir.path().join(".slimfit")).unwrap();
        std::fs::write(dir.path().join(".slimfit/baseline.json"), "[]").unwrap();
        let f: Vec<String> = faults(dir.path(), "check").into_iter().map(|f| f.fix).collect();
        assert_eq!(f.len(), 2, "{f:?}");
        assert!(f[0].starts_with("`slimfit init` writes it") && f[1].starts_with("restore it: `git checkout"));
    }

    /// The Rust sample, its coverage's paths in the repository, with `edit`
    /// made to its `slimfit.toml`.
    fn covered_sample(edit: impl FnOnce(&mut crate::config::Config)) -> tempfile::TempDir {
        let (dir, mut cfg) = sample_repo();
        let tests = cfg.suites[0].overrides.test_command.as_mut().unwrap();
        tests.push_str(" && sed 's#/REPO/##' \"$SLIMFIT_OUT/lcov.info\" > \"$SLIMFIT_OUT/l\" && mv \"$SLIMFIT_OUT/l\" \"$SLIMFIT_OUT/lcov.info\"");
        edit(&mut cfg);
        std::fs::write(dir.path().join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(dir.path().join(".gitignore"), ".slimfit/out\n").unwrap();
        dir
    }

    /// `slimfit` with `args` as given, spaces in them kept.
    fn slimfit_args(repo: &Path, args: &[&str]) -> Result<(Value, u8), Vec<Fault>> {
        let mut all: Vec<std::ffi::OsString> = vec!["slimfit".into()];
        all.extend(args.iter().map(Into::into));
        all.extend(["--repo".into(), repo.into()]);
        match slimfit::read(all).map_or_else(|refused| refused, handle) {
            Answer::Refused { error } => Err(error),
            answer => Ok((serde_json::to_value(&answer).unwrap(), answer.exit())),
        }
    }

    #[test]
    fn rethink_discovers_only_exercised_contracts_and_defers_to_declared_scopes() {
        use std::fs;
        let dir = covered_sample(|cfg| {
            cfg.auto_rethink = true;
            let reports = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports");
            cfg.suites[0].overrides.test_command.as_mut().unwrap().push_str(&format!(
                r#" && sed 's#/REPO/##' {}/reach.txt > "$SLIMFIT_OUT/reach.txt""#,
                reports.display()
            ));
        });
        let repo = dir.path();
        let file = repo.join("src/lib.rs");
        let original = fs::read_to_string(&file).unwrap();
        let scenario = "// Given two signed amounts\n// When a buyer checks the total\n// Then both signs count\n";
        let code = original.replace("    fn adds", &format!("{scenario}    fn adds"));
        fs::write(&file, &code).unwrap();
        slimfit(repo, "ratchet").unwrap();
        let list = || slimfit(repo, "next --all --kind rethink").unwrap().0;
        let first = list();
        assert_eq!(first["counts"]["rethink"], 1);
        assert!(first["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("Given/When/Then")));
        let e = &first["tasks"][0]["evidence"];
        assert_eq!(e["scope"], "module");
        assert_eq!(e["interface"], "src/lib.rs:1 add");
        assert_eq!(e["discovery"]["test"], "calc::tests::adds");
        assert_eq!(
            e["brief"],
            json!({"problem":"a buyer checks the total","constraints":"two signed amounts","preserve":"both signs count"})
        );
        let facts = e["facts"].as_str().unwrap();
        let design = || {
            slimfit_args(
                repo,
                &["record-rethink", "--facts", facts, "--initiator", "a", "--reviewer", "b", "--design", "sum"],
            )
        };
        let saved = design().unwrap().0;
        assert_eq!(saved["changed"], true);
        assert_eq!(design().unwrap().0["changed"], false);
        assert_eq!(list(), first);
        fs::write(&file, code.replace("both signs count", "run add(a,b)")).unwrap();
        assert_eq!(list()["tasks"], json!([]));
        assert!(design().is_err());
        fs::write(&file, code).unwrap();
        let cfg = repo.join("slimfit.toml");
        let text = fs::read_to_string(&cfg).unwrap();
        fs::write(
            &cfg,
            format!(
                r#"{text}
[[rethink]]
scope = "module"
name = "invoice"
interface = "calc"
files = ["src/lib.rs"]
problem = "Total two amounts"
constraints = "Offline"
preserve = "Signed amounts"
"#
            ),
        )
        .unwrap();
        assert_eq!(list()["counts"]["rethink"], 1);
        assert_eq!(list()["tasks"][0]["evidence"]["name"], "invoice");
        // An unrelated declaration precedes the automatic task without hiding it.
        let other = fs::read_to_string(&cfg).unwrap().replace(r#"files = ["src/lib.rs"]"#, r#"files = ["Cargo.toml"]"#);
        fs::write(&cfg, other).unwrap();
        assert_eq!(list()["tasks"][1]["evidence"], *e);
    }

    /// A green repo owes no review at the gate. Idle sees each scope until
    /// the same independent reviewer compares its saved design to those facts.
    #[test]
    fn rethink_follows_the_problem_across_landings() {
        use std::fs;
        let dir = covered_sample(|_| {});
        let repo = dir.path();
        let config = repo.join("slimfit.toml");
        let mut text = fs::read_to_string(&config).unwrap();
        for (scope, files) in
            [("module", r#"["src/lib.rs"]"#), ("feature", r#"["usage.md", "src/lib.rs"]"#), ("repository", "[]")]
        {
            text.push_str(&format!(
                r#"
[[rethink]]
scope = "{scope}"
name = "sum {scope}"
interface = "calc::add"
files = {files}
problem = "Total two amounts"
constraints = "Offline"
preserve = "Signed amounts"
"#
            ));
        }
        fs::write(&config, &text).unwrap();
        fs::write(repo.join("usage.md"), "add(2, 3)").unwrap();
        slimfit(repo, "ratchet").unwrap();
        let commit = || {
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", "snapshot"]);
        };
        commit();
        assert_eq!(slimfit(repo, "check").unwrap().1, 0);
        let list = || slimfit(repo, "next --all --kind rethink").unwrap().0;
        let all = slimfit(repo, "next --all").unwrap().0;
        let first = list();
        assert!(first["next"].as_str().unwrap().contains("commit only the two records"));
        let tasks = first["tasks"].clone();
        assert_eq!(all["counts"]["rethink"], 3);
        assert!(all["tasks"].as_array().unwrap().ends_with(tasks.as_array().unwrap()));
        assert_eq!(slimfit(repo, "next --kind rethink").unwrap().0["task"], tasks[0]);
        assert_eq!(tasks[0]["files"], json!(["src/lib.rs"]));
        assert_eq!(tasks[1]["files"], json!(["src/lib.rs", "usage.md"]));
        assert_eq!(tasks[2]["files"], json!(["src/lib.rs"]));
        let facts = |i: usize| tasks[i]["evidence"]["facts"].as_str().unwrap();
        let submit = |i, reviewer: &str, flags: &[&str]| {
            let mut args = vec!["record-rethink", "--initiator", "worker", "--reviewer", reviewer, "--facts", facts(i)];
            args.extend_from_slice(flags);
            slimfit_args(repo, &args)
        };
        let design = ["--design", "Accept a list and return its total"];
        assert!(submit(0, " worker ", &design).is_err());
        assert!(submit(0, "peer", &["--design", " "]).is_err());
        let save = |i| submit(i, "peer", &design).unwrap().0["record"].as_str().unwrap().to_owned();
        let path = save(0);
        let retry = |name: &str, submit: &dyn Fn() -> Result<(Value, u8), Vec<Fault>>| {
            let file = repo.join(name);
            let original = fs::read(&file).unwrap();
            assert_eq!(submit().unwrap().0["changed"], false);
            fs::write(&file, b"{").unwrap();
            assert!(submit().unwrap_err()[0].fault.contains(name));
            assert_eq!(fs::read(&file).unwrap(), b"{");
            fs::write(&file, original).unwrap();
        };
        retry(&path, &|| submit(0, "peer", &design));
        let compare =
            |i, who: &str, after: &str, findings: &str| submit(i, who, &["--after", after, "--findings", findings]);
        let finding = |verdict, alternative, impact| {
            json!([{
                "verdict":verdict, "reference":"calc::add(2, 3)", "cost":"manual chaining",
                "value":"simple pairs", "alternative":alternative, "impact":impact,
                "counterexample":"a list can be empty", "verify":"compare negative and empty inputs"
            }])
            .to_string()
        };
        let keep = finding("keep", "A list adds a new empty case", "Pairs need no migration");
        for (i, who, after, body) in [
            (0, "peer", "missing", keep.as_str()),
            (1, "peer", &path, &keep),
            (0, "other", &path, &keep),
            (0, "peer", &path, "[]"),
            (0, "peer", &path, "[{}]"),
        ] {
            assert!(compare(i, who, after, body).is_err());
        }
        assert_eq!(list()["tasks"], tasks);
        let again = || compare(0, "peer", &path, &keep);
        let first = again().unwrap().0;
        assert_eq!(first["changed"], true);
        retry(first["record"].as_str().unwrap(), &again);
        assert!(submit(0, "peer", &["--design", "another"]).is_err());
        let grow = finding("ask-user", "One sum interface replaces manual chaining", "More lines, fewer concepts");
        let cut = finding("ask-user", "Delete add in favour of +", "Breaking removal awaits user decision");
        compare(1, "peer", &save(1), &grow).unwrap();
        let comparison = compare(2, "peer", &save(2), &cut).unwrap().0;
        let saved: Value =
            serde_json::from_slice(&fs::read(repo.join(comparison["record"].as_str().unwrap())).unwrap()).unwrap();
        assert_eq!(saved["findings"].to_string(), cut);
        assert!(comparison["next"].as_str().unwrap().contains("user to decide"));
        commit();
        fs::write(repo.join("other.md"), "unrelated").unwrap();
        commit();
        assert_eq!(list()["tasks"], json!([]));
        fs::write(repo.join("usage.md"), "add(-2, 3)").unwrap();
        assert_eq!(list()["counts"]["rethink"], 1);
        assert_ne!(list()["tasks"][0]["evidence"]["facts"], facts(1));
        assert!(submit(1, "peer", &design).is_err());
        fs::remove_file(repo.join(path)).unwrap();
        assert_eq!(list()["counts"]["rethink"], 2);
        fs::write(repo.join("src/new.rs"), "pub fn new() {}").unwrap();
        assert_eq!(list()["counts"]["rethink"], 3);
        #[cfg(windows)]
        std::os::windows::fs::symlink_file("usage.md", repo.join("alias")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("usage.md", repo.join("alias")).unwrap();
        for invalid in ["../outside", ".slimfit/baseline.json", "alias"] {
            fs::write(&config, text.replace("usage.md", invalid)).unwrap();
            assert!(slimfit(repo, "next --kind rethink").is_err(), "{invalid}");
        }
        assert_eq!(slimfit(repo, "check").unwrap().1, 0);
    }

    /// A loosening the baseline where the change starts already holds is an
    /// earlier change's, not this one's: a survivor of this change is refused
    /// by a plain `ratchet` and by `record-mutants` until it loosens it itself.
    #[test]
    fn a_loosening_from_before_the_change_is_not_the_changes() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        // An earlier change's loosening, as its ratchet wrote it.
        let file = repo.join(crate::ratchet::FILE);
        let mut base: crate::ratchet::Baseline =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        base.loosened.push(crate::ratchet::Loosening {
            suite: "rust".into(),
            metric: crate::ratchet::Bound::SurvivedMutants,
            from: 0.0,
            to: 1.0,
            reason: "earlier".into(),
        });
        std::fs::write(&file, crate::ratchet::render(&base).unwrap()).unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        git(repo, &["checkout", "-qb", "a"]);
        let lib = repo.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(&lib, text + "\npub fn a_one() -> u8 {\n    1\n}\n").unwrap();
        let survivor = "src/lib.rs:12:5: replace is_adult -> bool with true";
        let (out, _) = slimfit_args(repo, &["check", "--mutants", survivor, "--why", "w"]).unwrap();
        assert_eq!(out["mutated"]["rust"]["picks"][0]["outcome"], "survived", "{out:#}");
        assert!(faults(repo, "ratchet")[0].fault.contains("survived_mutants is 1, over its bound 0"));
        assert!(faults(repo, "record-mutants --picker p --author a")[0].fault.contains("survived_mutants"));
        // Loosened by the change itself: its own loosening is added beside the earlier one, and taken.
        let (out, _) = slimfit(repo, "ratchet --loosen survived_mutants --reason mine").unwrap();
        assert_eq!(out["loosened"].as_array().unwrap().len(), 2, "{out:#}");
        slimfit(repo, "record-mutants --picker p --author a").unwrap();
    }

    /// The gate's plain `check` holds a landing that adds source lines to a
    /// record of its mutants (ADR 0008): it fails while the change adds
    /// none, and passes once it adds one, of picks or of a reason none is
    /// worth one, whatever lines it covers. `next` asks for the picks first.
    /// Two branches that each recorded their own change merge without a
    /// conflict, and `report` counts their records.
    #[test]
    fn a_landing_passes_only_with_a_record_of_its_mutants() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let held = |want: u8| {
            let (out, code) = slimfit(repo, "check").unwrap();
            assert_eq!(code, want, "{out:#}");
            out
        };
        let add = |file: &str, text: &str| {
            let p = repo.join(file);
            let old = std::fs::read_to_string(&p).unwrap_or_default();
            std::fs::write(p, old + text).unwrap();
        };
        let commit = |branch: &str| {
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", branch]);
        };
        let killed = "src/lib.rs:12:9: replace >= with < in is_adult";

        git(repo, &["checkout", "-qb", "a"]);
        // Nothing added: nothing to pick, and no record due.
        let (listed, _) = slimfit(repo, "check --mutants").unwrap();
        assert_eq!(listed["candidates"]["rust"], serde_json::json!([]), "{listed:#}");
        assert!(listed["next"].as_str().unwrap().starts_with("no mutant of the change to pick"), "{listed:#}");
        add("src/lib.rs", "\npub fn a_one() -> u8 {\n    1\n}\n");
        let out = held(slimfit_core::EXIT_VIOLATION);
        let v = &out["verdict"]["violations"][0];
        assert_eq!((v["metric"].as_str(), v["current"].as_f64()), (Some("unrecorded_mutants"), Some(3.0)), "{out:#}");
        assert!(v["fix"].as_str().unwrap().contains("slimfit check --mutants <name>... --why <why>..."), "{v:#}");
        assert_eq!((out["landing"]["lines"].as_u64(), &out["landing"]["records"]), (Some(3), &serde_json::json!([])));
        // `next` asks for the picks first, with the candidates to pick from.
        let (next, _) = slimfit(repo, "next").unwrap();
        assert_eq!(next["task"]["kind"], "pick-mutants", "{next:#}");
        let candidates = next["task"]["evidence"]["candidates"].as_array().unwrap();
        assert_eq!((candidates.len(), candidates[16]["name"].as_str()), (26, Some(killed)), "{next:#}");
        // A pick without its reason: refused.
        assert!(faults(repo, "check --mutants n m --why w")[0].fault.contains("2 mutant(s) picked, with 1 `--why`"));
        assert_eq!(faults(repo, "check --mutants --why w")[0].fault, "--why without a mutant's name");
        // A pick that survives fails as `survived_mutants`, whoever picked.
        let survivor = "src/lib.rs:12:5: replace is_adult -> bool with true";
        let (out, code) =
            slimfit_args(repo, &["check", "--mutants", killed, survivor, "--why", "the age bound", "w"]).unwrap();
        let outcomes: Vec<&str> =
            out["mutated"]["rust"]["picks"].as_array().unwrap().iter().filter_map(|p| p["outcome"].as_str()).collect();
        let metrics: Vec<&str> =
            out["verdict"]["violations"].as_array().unwrap().iter().filter_map(|v| v["metric"].as_str()).collect();
        assert_eq!((code, outcomes, metrics), (1, vec!["killed", "survived"], vec!["survived_mutants"]), "{out:#}");
        // The author does not pick: a record without a picker is refused (`Record::of` holds the rest).
        assert!(faults(repo, "record-mutants --author a")[0].fix.contains("--picker <ID>"));
        // Nor is a survivor recorded before it is killed or loosened, as `ratchet` would refuse it.
        let f = faults(repo, "record-mutants --picker p --author a");
        assert!(f[0].fault.contains("survived_mutants") && f[0].fix.contains("--loosen survived_mutants"), "{f:?}");
        assert!(!repo.join(crate::landing::DIR).exists(), "a refused record-mutants writes no record");
        // The records' flags are not `ratchet`'s.
        assert!(faults(repo, "ratchet --picker p")[0].fault.contains("unexpected argument '--picker'"));
        slimfit(repo, "ratchet --loosen survived_mutants --reason r").unwrap();
        let (out, _) = slimfit(repo, "record-mutants --picker p --author a").unwrap();
        let record = out["record"].as_str().unwrap().to_string();
        assert!(record.starts_with(".slimfit/mutants/"), "{out:#}");
        let text = std::fs::read_to_string(repo.join(&record)).unwrap();
        assert!(text.contains("\"why\": \"the age bound\"") && text.contains("\"outcome\": \"killed\""), "{text}");
        assert!(text.contains("\"picker\": \"p\"") && text.contains("\"author\": \"a\""), "{text}");
        // A record with a picker other than its author passes the gate; the change is the branch's, committed.
        commit("a");
        assert_eq!(held(slimfit_core::EXIT_OK)["landing"]["records"], serde_json::json!([record]));

        // Another branch records that nothing in its change is worth a mutant.
        git(repo, &["checkout", "-qb", "b", "target"]);
        add("src/b.rs", "pub fn b_two() -> u8 {\n    2\n}\n");
        // A record that names no picker other than its author (as the oldest do) does not count
        // (`Record::counts` holds which texts do).
        std::fs::create_dir_all(repo.join(crate::landing::DIR)).unwrap();
        let unnamed = repo.join(crate::landing::DIR).join("unnamed.json");
        std::fs::write(&unnamed, r#"{"none":"mine","picker":"a","author":"a"}"#).unwrap();
        git(repo, &["add", "-A"]);
        let fix = held(slimfit_core::EXIT_VIOLATION)["verdict"]["violations"][0]["fix"].clone();
        assert!(fix.as_str().unwrap().contains("no record of its mutants that names a picker other"), "{fix}");
        git(repo, &["rm", "-qf", &unnamed.to_string_lossy()]);
        assert!(faults(repo, "record-mutants --no-mutants")[0].fault.contains("a value is required"));
        let no_mutants =
            ["record-mutants", "--no-mutants", "a constant: no decision to mutate", "--picker", "p", "--author", "b"];
        let (out, _) = slimfit_args(repo, &no_mutants).unwrap();
        let none = std::fs::read_to_string(repo.join(out["record"].as_str().unwrap())).unwrap();
        assert!(none.contains("\"none\": \"a constant: no decision to mutate\"") && !none.contains("picks"), "{none}");
        assert!(none.contains("\"picker\": \"p\""), "{none}");
        // Which lines a record covers is not held: an edit after it passes.
        let text = std::fs::read_to_string(repo.join("src/b.rs")).unwrap();
        std::fs::write(repo.join("src/b.rs"), text.replace("    2\n}\n", "    3\n}\n")).unwrap();
        commit("b");
        held(slimfit_core::EXIT_OK);
        git(repo, &["checkout", "-q", "a"]);
        git(repo, &["merge", "-q", "--no-edit", "b"]);
        let out = held(slimfit_core::EXIT_OK);
        assert_eq!(
            (out["landing"]["lines"].as_u64(), out["landing"]["records"].as_array().unwrap().len()),
            (Some(6), 2)
        );
        // A per-line record from before picks counts as older.
        std::fs::write(repo.join(crate::landing::DIR).join("old.json"), r#"{"lines": {}}"#).unwrap();
        let (report, _) = slimfit(repo, "report --points 1").unwrap();
        let r = &report["mutants_records"];
        assert_eq!((&r["with_picks"], &r["without_picks"], &r["older"]), (&json!(1), &json!(1), &json!(1)), "{r:#}");
        // Each record's picks against the source lines its change added: the older one is not listed.
        let mut picked: Vec<(u64, u64)> = r["picked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["picks"].as_u64().unwrap(), p["added_lines"].as_u64().unwrap()))
            .collect();
        picked.sort();
        assert_eq!(picked, [(0, 3), (2, 3)], "{r:#}");
        // A target that is not there is refused.
        std::fs::remove_file(repo.join(crate::landing::DIR).join("old.json")).unwrap();
        cfg.check.target = Some("gone".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        let f = faults(repo, "check");
        assert!(
            f[0].fault.starts_with("the target gone (`--target`, or slimfit.toml's [check] target) shares no commit"),
            "{f:?}"
        );
    }

    /// A repo that holds the record of mutants at its base branch
    /// (`[check] mutants_target`): a landing's plain `check`
    /// owes none, nor does `next` ask; `check --target <base>` owes one for
    /// every landing since, until a promotion's picks over the whole range
    /// are recorded with `record-mutants --target <base>`. The range's growth is
    /// its landings', not held again.
    #[test]
    fn a_record_held_at_the_base_covers_every_landing_since() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("proving".into());
        cfg.check.mutants_target = Some("base".into());
        cfg.check.growth_allowance = 4;
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "base"]);
        git(repo, &["branch", "proving"]);
        let check = |args: &str, want: u8| {
            let (out, code) = slimfit(repo, args).unwrap();
            assert_eq!(code, want, "{out:#}");
            out
        };
        let land = |branch: &str, f: &str| {
            git(repo, &["checkout", "-qb", branch, "proving"]);
            let lib = repo.join("src/lib.rs");
            let text = std::fs::read_to_string(&lib).unwrap();
            std::fs::write(&lib, text + &format!("\npub fn {f}() -> u8 {{\n    1\n}}\n")).unwrap();
            git(repo, &["commit", "-qam", branch]);
            // Its own landing: no record of mutants owed, and its growth (3, of 4 allowed) held.
            let out = check("check", slimfit_core::EXIT_OK);
            assert_eq!(
                (out["landing"]["lines"].as_u64(), &out["landing"]["mutants_held_at"]),
                (Some(3), &json!("base"))
            );
            git(repo, &["checkout", "-q", "proving"]);
            git(repo, &["merge", "-q", "--ff-only", branch]);
        };
        land("a", "a_one");
        land("b", "b_two");
        let (next, _) = slimfit(repo, "next --all --kind pick-mutants").unwrap();
        assert_eq!(next["tasks"], json!([]), "{next:#}");

        // The promotion owes one record for the range: 6 lines, past the growth allowance and not held for it.
        let out = check("check --target base", slimfit_core::EXIT_VIOLATION);
        let v = &out["verdict"]["violations"];
        assert_eq!(
            (v.as_array().unwrap().len(), v[0]["metric"].as_str(), v[0]["current"].as_f64()),
            (1, Some("unrecorded_mutants"), Some(6.0)),
            "{out:#}"
        );
        assert_eq!((out["landing"]["target"].as_str(), out["landing"].get("mutants_held_at")), (Some("base"), None));
        // Promoted before its mutants issue ran: base has moved past the range, which is named by the commit it
        // starts from, and is held as the same range.
        let from = crate::git::run(repo, &["rev-parse", "base"]).unwrap().trim().to_string();
        git(repo, &["branch", "-f", "base", "proving"]);
        let moved = check(&format!("check --target {from}"), slimfit_core::EXIT_VIOLATION);
        let held = |o: &Value| -> Vec<(Value, Value)> {
            o["verdict"]["violations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| (v["metric"].clone(), v["current"].clone()))
                .collect()
        };
        assert_eq!(held(&moved), held(&out), "{moved:#}");
        assert_eq!(
            (moved["landing"]["target"].as_str(), moved["landing"].get("mutants_held_at")),
            (Some(&*from), None)
        );
        git(repo, &["branch", "-f", "base", &from]);
        let (listed, _) = slimfit(repo, "check --mutants --target base").unwrap();
        let names: Vec<&str> =
            listed["candidates"]["rust"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
        // The sample's stand-in lists its own mutants, whatever the diff: the one that survives is picked.
        let pick = "src/lib.rs:12:5: replace is_adult -> bool with true";
        assert!(names.contains(&pick), "{names:?}");
        let (out, _) = slimfit_args(repo, &["check", "--mutants", pick, "--why", "w", "--target", "base"]).unwrap();
        assert_eq!(out["mutated"]["rust"]["picks"][0]["outcome"], "survived", "{out:#}");
        slimfit(repo, "ratchet --target base --loosen survived_mutants --reason r").unwrap();
        // The same loosening again converges: the baseline is left byte for byte as it was.
        let loosened = std::fs::read(repo.join(crate::ratchet::FILE)).unwrap();
        let (out, _) = slimfit(repo, "ratchet --target base --loosen survived_mutants --reason r").unwrap();
        assert_eq!(
            (out["changed"].as_bool(), std::fs::read(repo.join(crate::ratchet::FILE)).unwrap()),
            (Some(false), loosened.clone())
        );
        let (out, _) = slimfit(repo, "record-mutants --target base --picker p --author a").unwrap();
        assert!(out["record"].as_str().unwrap().starts_with(".slimfit/mutants/"), "{out:#}");
        // The step the help prescribes next, a plain ratchet, honours the loosening the range made.
        let (out, code) = slimfit(repo, "ratchet --target base").unwrap();
        assert_eq!((code, out["changed"].as_bool()), (slimfit_core::EXIT_OK, Some(false)), "{out:#}");
        assert_eq!(std::fs::read(repo.join(crate::ratchet::FILE)).unwrap(), loosened);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "the promotion's record"]);
        check("check --target base", slimfit_core::EXIT_OK);
        check("check", slimfit_core::EXIT_OK);
    }

    /// A change that removes tests owes a record of picks over the lines
    /// they ran, from the measurement of the tree it starts from.
    /// Deleting `adult`, the one test of `is_adult`: the gate fails as
    /// `unrecorded_mutants`, `next` asks for picks among the mutants of the
    /// lines it ran (each naming it), the tool is given those lines, and a
    /// pick the tests left miss fails, so `record-mutants` refuses it. Deleting
    /// `adds_again`, whose lines `adds` runs too: its pick is killed, and the
    /// record, naming the removed test, passes the gate.
    #[test]
    fn a_change_that_removes_tests_owes_picks_over_their_lines() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        let r = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports");
        // The tool's verdicts on a tree without `adult`: no test left runs `is_adult`.
        let mut outcomes: Value =
            serde_json::from_str(&std::fs::read_to_string(r.join("outcomes.json")).unwrap()).unwrap();
        for o in outcomes["outcomes"].as_array_mut().unwrap() {
            if o["scenario"]["Mutant"]["function"]["function_name"] == "is_adult" {
                o["summary"] = "MissedMutant".into();
            }
        }
        let tools = tempfile::tempdir().unwrap();
        let without_adult = tools.path().join("outcomes.json");
        std::fs::write(&without_adult, outcomes.to_string()).unwrap();
        let (r, gone) = (r.display(), without_adult.display());
        // Each test run's reach is the sample's (its paths in the tree run), less the tests whose `fn` is gone:
        // one awk, as each run spawns it; each literal on one line, as slimfit's reader cuts a `fn` by its braces.
        let awk = concat!(
            r#"NR==FNR { if (match($0, /fn [a-z_]+\(\)/)) has[substr($0, RSTART+3, RLENGTH-5)]=1; next } "#,
            r#"/^test /{ n=split($0, a, "::"); skip=!(a[n] in has) } !skip { sub("/REPO/", pwd); print }"#,
        );
        let reach = format!("awk -v pwd=\"$PWD/\" '{awk}' src/lib.rs {r}/reach.txt > \"$SLIMFIT_OUT/reach.txt\"");
        let test = cfg.suites[0].resolve().test_command;
        cfg.suites[0].overrides.test_command = Some(format!("{test} && {reach}"));
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.suites[0].overrides.mutants_command = Some(format!(
            "f() {{ case \" $* \" in *\" --list-files \"*) cat {r}/mutants.files.txt;; *\" --list \"*) cp \"$2\" \"$SLIMFIT_OUT/listed.diff\"; cat {r}/mutants.list.json;; \
             *) mkdir -p \"$SLIMFIT_OUT/mutants.out\"; if grep -q 'fn adult()' src/lib.rs; then o={r}/outcomes.json; \
             else o={gone}; fi; cp \"$o\" \"$SLIMFIT_OUT/mutants.out/outcomes.json\";; esac; }}; f"
        ));
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let lib = repo.join("src/lib.rs");
        let original = std::fs::read_to_string(&lib).unwrap();
        let delete = |test: &str| {
            let body =
                original.split(&format!("    #[test]\n    fn {test}()")).nth(1).unwrap().split_once("}\n").unwrap().0;
            std::fs::write(&lib, original.replace(&format!("    #[test]\n    fn {test}(){body}}}\n\n"), "")).unwrap();
        };
        let violations = |out: &Value| -> Vec<String> {
            let v = out["verdict"]["violations"].as_array().unwrap();
            v.iter().map(|v| v["metric"].as_str().unwrap().to_string()).collect()
        };

        git(repo, &["checkout", "-qb", "a"]);
        delete("adult");
        let (out, code) = slimfit(repo, "check").unwrap();
        assert_eq!(
            (code, violations(&out)),
            (slimfit_core::EXIT_VIOLATION, vec!["unrecorded_mutants".to_string()]),
            "{out:#}"
        );
        let v = &out["verdict"]["violations"][0];
        assert_eq!(v["current"].as_f64(), Some(1.0), "{v:#}");
        assert!(v["fix"].as_str().unwrap().starts_with("the change removes 1 test(s) since "), "{v:#}");
        assert_eq!(out["landing"]["removed_tests"], json!({ "rust": ["src/lib.rs:38: adult"] }), "{out:#}");
        // `next` asks for picks over what `adult` ran, `is_adult`'s lines; the tool is given those lines.
        let (next, _) = slimfit(repo, "next").unwrap();
        let task = &next["task"];
        assert_eq!(
            (task["kind"].as_str(), &task["evidence"]["removed_tests"]),
            (Some("pick-mutants"), &json!(["src/lib.rs:38: adult"]))
        );
        let candidates = task["evidence"]["candidates"].as_array().unwrap();
        let named: Vec<u64> =
            candidates.iter().filter(|c| c["removed"] == json!([0])).map(|c| c["line"].as_u64().unwrap()).collect();
        assert_eq!(named, [12, 12, 12], "{task:#}");
        let listed = std::fs::read_to_string(repo.join(".slimfit/out/rust/listed.diff")).unwrap();
        let hunks: Vec<&str> = listed.lines().filter(|l| l.starts_with("@@")).collect();
        assert_eq!(hunks, ["@@ -10,0 +11,1 @@", "@@ -10,0 +12,1 @@", "@@ -10,0 +13,1 @@"], "{listed}");
        // The pick runs against the tests left, which miss it: a test removed too many.
        let missed = "src/lib.rs:12:9: replace >= with < in is_adult";
        let (out, code) = slimfit_args(repo, &["check", "--mutants", missed, "--why", "the age bound"]).unwrap();
        assert_eq!(
            (code, violations(&out)),
            (slimfit_core::EXIT_VIOLATION, vec!["survived_mutants".to_string()]),
            "{out:#}"
        );
        let f = faults(repo, "record-mutants --picker p --author a");
        assert!(f.iter().any(|f| f.fault.contains("survived_mutants")), "{f:?}");
        assert!(!repo.join(crate::landing::DIR).exists(), "a refused record-mutants writes no record");

        git(repo, &["checkout", "-q", "--", "src/lib.rs"]);
        git(repo, &["checkout", "-qb", "b", "target"]);
        delete("adds_again");
        let (out, code) = slimfit(repo, "check").unwrap();
        assert_eq!(
            (code, violations(&out)),
            (slimfit_core::EXIT_VIOLATION, vec!["unrecorded_mutants".to_string()]),
            "{out:#}"
        );
        let killed = "src/lib.rs:2:7: replace + with - in add";
        let (listed, _) = slimfit(repo, "check --mutants").unwrap();
        let pick =
            listed["candidates"]["rust"].as_array().unwrap().iter().find(|c| c["name"] == killed).unwrap().clone();
        assert_eq!(listed["removed_tests"]["rust"], json!(["src/lib.rs:33: adds_again"]), "{listed:#}");
        assert_eq!((&pick["removed"], &listed["functions"]), (&json!([0]), &Value::Null), "{listed:#}");
        assert_eq!(pick.get("added"), None, "no line is added: {pick:#}");
        // One function's listing in full, as a grouped listing says to ask it: its picks run.
        let (one, _) = slimfit_args(repo, &["check", "--mutants", "--function", "src/lib.rs: add"]).unwrap();
        let one = one["candidates"]["rust"].as_array().unwrap();
        assert!(one.iter().all(|c| c["function"] == "add") && one.iter().any(|c| c["name"] == killed), "{one:#?}");
        assert!(listed["next"].as_str().unwrap().starts_with("ask a second agent"), "{listed:#}");
        let (out, code) = slimfit_args(repo, &["check", "--mutants", killed, "--why", "the sum"]).unwrap();
        assert_eq!(code, slimfit_core::EXIT_OK, "{out:#}");
        slimfit(repo, "ratchet").unwrap();
        let (out, _) = slimfit(repo, "record-mutants --picker p --author a").unwrap();
        let record = std::fs::read_to_string(repo.join(out["record"].as_str().unwrap())).unwrap();
        let record: Value = serde_json::from_str(&record).unwrap();
        assert_eq!(record["removed_tests"], json!({ "rust": ["src/lib.rs:33: adds_again"] }), "{record:#}");
        assert_eq!(record["picks"]["rust"][0]["outcome"], "killed", "{record:#}");
        // The survivor of the change left above, run on the same HEAD: the change still lists it, so it is not gone.
        assert_eq!(record["picks"]["rust"].as_array().unwrap().len(), 1, "{record:#}");
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "b"]);
        let (out, code) = slimfit(repo, "check").unwrap();
        assert_eq!(code, slimfit_core::EXIT_OK, "{out:#}");
    }

    /// The sample, its mutation tool `mutants_command`, adopted at `target`,
    /// with its source's path and text.
    fn adopted(mutants_command: String) -> (tempfile::TempDir, std::path::PathBuf, String) {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.suites[0].overrides.mutants_command = Some(mutants_command);
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let lib = repo.join("src/lib.rs");
        let original = std::fs::read_to_string(&lib).unwrap();
        (dir, lib, original)
    }

    /// The no-name listing answers the landing as `check` does: a change of
    /// tests adds no line, and one adding a source line the tool lists no
    /// mutant of needs no record, and says so. Nothing is measured.
    #[test]
    fn an_empty_listing_says_whether_a_record_is_due() {
        let (dir, lib, original) = adopted("true".into());
        let repo = dir.path();
        std::fs::remove_dir_all(repo.join(crate::measure::OUT)).unwrap();
        let listed = |text: String| {
            std::fs::write(&lib, text).unwrap();
            let (out, code) = slimfit(repo, "check --mutants").unwrap();
            assert_eq!((code, &out["candidates"]["rust"]), (slimfit_core::EXIT_OK, &json!([])), "{out:#}");
            out["landing"].clone()
        };
        let tests_only = listed(original.replacen("mod tests {\n", "mod tests {\n    #[test]\n    fn more() {}\n", 1));
        assert_eq!((tests_only["lines"].as_u64(), tests_only.get("removed_tests")), (Some(0), None), "{tests_only:#}");
        assert_eq!(tests_only.get("no_record_needed"), None, "none was owed: {tests_only:#}");
        let source = listed(original.clone() + "\npub const ONE: u8 = 1;\n");
        assert!(source["lines"].as_u64() >= Some(1), "{source:#}");
        assert_eq!(source["no_record_needed"], crate::landing::NOTHING_TO_PICK, "{source:#}");
        assert!(!repo.join(crate::measure::OUT).join("measurement.json").exists(), "a listing measures nothing");
    }

    /// Plain `check` asks the listing before it wants a record of a change
    /// that adds source lines (ADR 0008): an empty one passes, and the answer
    /// says why. One candidate, a mutant that cannot run alone, a tool that
    /// fails, or a removed test leaves the violation, which says what the
    /// listing could not. `next` agrees, and a change with its record lists
    /// nothing.
    #[test]
    fn a_change_with_nothing_to_pick_needs_no_record() {
        // The tool lists what `tool/list.json` holds, and fails without it.
        let tool = tempfile::tempdir().unwrap();
        let (list, asked) = (tool.path().join("list.json"), tool.path().join("asked"));
        let (dir, lib, original) = adopted(format!(
            "f() {{ case \" $* \" in *\" --list-files \"*) ;; *) touch {}; cat {};; esac; }}; f",
            asked.display(),
            list.display()
        ));
        let repo = dir.path();
        let source = original + "\npub const ONE: u8 = 1;\n";
        std::fs::write(&lib, &source).unwrap();
        // The real tool's mutants of `genre` in `function`, listed alone.
        let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust-fields/reports/mutants.list.json");
        let real: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(real).unwrap()).unwrap();
        let lists = |genre: &str, function: &str| {
            let of = |m: &&Value| m["genre"] == genre && m["function"]["function_name"] == function;
            std::fs::write(&list, json!(real.iter().filter(of).collect::<Vec<_>>()).to_string()).unwrap();
        };
        let check = || {
            let (out, code) = slimfit(repo, "check").unwrap();
            let v = out["verdict"]["violations"].as_array().unwrap().clone();
            let metrics: Vec<&str> = v.iter().map(|v| v["metric"].as_str().unwrap()).collect();
            assert_eq!(code == slimfit_core::EXIT_OK, metrics.is_empty(), "{out:#}");
            assert!(metrics.iter().all(|m| *m == "unrecorded_mutants"), "{out:#}");
            assert_eq!(out["landing"].get("no_record_needed").is_some(), metrics.is_empty(), "{out:#}");
            v.first().map(|v| v["fix"].as_str().unwrap().to_string())
        };
        let tasks = || slimfit(repo, "next --all --kind pick-mutants").unwrap().0["tasks"].as_array().unwrap().len();
        let says = |fix: Option<String>, what: &str| assert!(fix.as_ref().unwrap().contains(what), "{fix:?}");

        std::fs::write(&list, "[]").unwrap();
        assert_eq!((check(), tasks()), (None, 0));

        lists("FnValue", "corner");
        says(check(), "and no record of its mutants: list the change's mutants");
        assert_eq!(tasks(), 1);
        let (listed, _) = slimfit(repo, "check --mutants").unwrap();
        assert_eq!((listed["candidates"]["rust"].as_array().unwrap().len(), &listed["notes"]), (1, &json!([])));

        // Two field deletions on one line: neither runs without the other, so the listing holds neither.
        lists("StructField", "shifted");
        let left_out = "2 mutant(s) not listed in suite rust: none of them runs alone";
        says(check(), left_out);
        assert_eq!(tasks(), 1);
        let (listed, _) = slimfit(repo, "check --mutants").unwrap();
        assert_eq!((&listed["candidates"]["rust"], listed["landing"].get("no_record_needed")), (&json!([]), None));
        assert!(listed["notes"][0].as_str().unwrap().starts_with(left_out), "{listed:#}");
        assert!(listed["next"].as_str().unwrap().contains("record-mutants --no-mutants"), "{listed:#}");

        std::fs::remove_file(&list).unwrap();
        says(check(), "suite rust: its mutation tool listed no mutants of the change");

        // A removed test owes its record whatever is listed, so nothing is asked.
        std::fs::write(&list, "[]").unwrap();
        std::fs::write(&lib, source.replacen("fn adult()", "fn renamed_and_changed() {}\n    fn was()", 1)).unwrap();
        std::fs::remove_file(&asked).unwrap();
        says(check(), "removes 1 test(s)");
        assert!(!asked.exists());

        std::fs::write(&lib, &source).unwrap();
        slimfit(repo, "record-mutants --no-mutants w --picker p --author a").unwrap();
        git(repo, &["add", "-A"]);
        let (out, code) = slimfit(repo, "check").unwrap();
        assert_eq!((code, out["landing"].get("no_record_needed")), (slimfit_core::EXIT_OK, None), "{out:#}");
        assert!(!asked.exists(), "a change that carries its record lists nothing");
        // Asked for all the same, the listing says what to do with a candidate.
        lists("FnValue", "corner");
        let (listed, _) = slimfit(repo, "check --mutants").unwrap();
        assert!(listed["next"].as_str().unwrap().starts_with("ask a second agent"), "{listed:#}");
    }

    /// A change past `growth_allowance` net fails every `check` as
    /// `unrecorded_growth` until it adds a complete growth record
    /// (ADR 0012); one at or under it needs
    /// none, and code it deletes pays for what it adds. `next` asks for the
    /// review; `report` counts the records.
    #[test]
    fn growth_past_the_allowance_passes_only_with_a_reviewed_record() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.check.target = Some("target".into());
        cfg.check.growth_allowance = 4;
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        git(repo, &["checkout", "-qb", "grow"]);
        let lib = repo.join("src/lib.rs");
        let original = std::fs::read_to_string(&lib).unwrap();
        // `check --growth` answers from git alone, as plain `check`'s `unrecorded_growth` does.
        let growth = || {
            let (owes, violation, out) = unrecorded_growth(repo, "");
            assert_eq!(owes["allowance"].as_u64(), Some(4));
            (out["landing"]["growth"].as_i64().unwrap(), violation, out["landing"]["growth_records"].clone())
        };
        std::fs::write(&lib, original.clone() + "\npub fn one() -> u8 {\n    1\n}\npub fn two() -> u8 {\n    2\n}\n")
            .unwrap();
        std::fs::remove_dir_all(repo.join(crate::measure::OUT)).unwrap();
        let (owes, _) = slimfit(repo, "check --growth").unwrap();
        assert_eq!((owes["growth"].as_i64(), owes["owed"].as_bool()), (Some(6), Some(true)), "{owes:#}");
        assert!(!repo.join(crate::measure::OUT).join("measurement.json").exists(), "`--growth` measures nothing");
        assert!(faults(repo, "check --growth --mutants")[0].fault.contains("cannot be used with"));
        std::fs::write(&lib, original.clone() + "\npub fn one() -> u8 {\n    1\n}\n// c\n").unwrap();
        let (lines, due, _) = growth();
        assert_eq!((lines, due), (3, None), "under the allowance: no record due");
        std::fs::write(&lib, original.clone() + "\npub fn one() -> u8 {\n    1\n}\npub fn two() -> u8 {\n    2\n}\n")
            .unwrap();
        let (lines, v, _) = growth();
        assert_eq!(lines, 6);
        let v = v.unwrap();
        assert_eq!(
            (v["suite"].as_str(), v["limit"].as_f64(), v["current"].as_f64()),
            (Some("rust"), Some(4.0), Some(6.0))
        );
        assert!(v["fix"].as_str().unwrap().contains("`slimfit help reviewer`"), "{v:#}");
        assert!(v["fix"].as_str().unwrap().contains("no growth record"));
        // Code deleted in the same change pays for what it adds.
        let without_unused = original.replace("pub fn unused(x: i64) -> i64 {\n    let doubled = x * 2;\n", "");
        std::fs::write(
            &lib,
            without_unused.clone() + "pub fn one() -> u8 {\n    1\n}\npub fn two() -> u8 {\n    2\n}\n",
        )
        .unwrap();
        let (lines, due, _) = growth();
        assert_eq!((lines, due), (4, None));
        std::fs::write(&lib, original.clone() + "\npub fn one() -> u8 {\n    1\n}\npub fn two() -> u8 {\n    2\n}\n")
            .unwrap();
        let (next, _) = slimfit(repo, "next --kind justify-growth").unwrap();
        assert_eq!(
            (next["task"]["evidence"]["lines"].as_i64(), &next["task"]["files"]),
            (Some(6), &json!(["src/lib.rs"]))
        );
        assert!(next["task"]["summary"].as_str().unwrap().contains("no growth record"));
        // The author does not judge its own growth, and a record says what it serves and what was weighed.
        let full = ["--serves", "#75", "--considered", "add() does not do it", "--reviewer", "r", "--author", "a"];
        let refused = |args: &[&str]| slimfit_args(repo, &[&["record-growth"][..], args].concat()).unwrap_err();
        let f = refused(&["--as-is", "x", "--author", "a"]);
        assert!(f[0].fix.contains("--serves <ISSUE>") && f[0].fix.contains("--reviewer <ID>"), "{f:?}");
        assert!(refused(&[&full[..], &["--cut", "two()"]].concat())[0].fix.contains("--answer <WHAT>"));
        assert!(refused(&[&full[..6], &["--as-is", "x"]].concat())[0].fix.contains("--author <ID>"));
        let blank = [&["--serves", " "], &full[2..], &["--as-is", "x"]].concat();
        assert!(refused(&blank)[0].fault.contains("a field that is not one line"), "{:?}", refused(&blank));
        let mine = [&full[..6], &["--author", "r", "--as-is", "x"]].concat();
        assert!(refused(&mine)[0].fault.contains("--reviewer is the change's author"));
        assert!(!repo.join(growth::DIR).exists(), "a refused record-growth writes no record");
        let grow = [&["record-growth"][..], &full, &["--as-is", "each fn is new"]].concat();
        let (out, _) = slimfit_args(repo, &[&grow[..], &["--dry-run"]].concat()).unwrap();
        assert!(!repo.join(growth::DIR).exists() && out["would_write"].as_object().unwrap().len() == 1, "{out:#}");
        // Names alone give neither a review nor a verdict to count.
        std::fs::create_dir(repo.join(growth::DIR)).unwrap();
        let bad = ".slimfit/growth/names.json";
        std::fs::write(repo.join(bad), r#"{"author":"a","reviewer":"r"}"#).unwrap();
        git(repo, &["add", bad]);
        let (_, violation, paths) = growth();
        assert_eq!(paths, json!([bad]));
        let violation = violation.unwrap();
        let (next, _) = slimfit(repo, "next --kind justify-growth").unwrap();
        assert_eq!(next["task"]["kind"], "justify-growth");
        let (report, _) = slimfit(repo, "report --points 1 --lines-only").unwrap();
        assert_eq!(report["growth_records"], json!({"as_is":0,"cut":0}));
        for (why, fix) in [(&violation["fix"], &violation["fix"]), (&next["task"]["summary"], &next["task"]["steps"])] {
            assert!(
                why.as_str().unwrap().contains("invalid") && fix.as_str().unwrap().contains("slimfit record-growth"),
                "{why}"
            );
        }
        let (out, _) = slimfit_args(repo, &grow).unwrap();
        let record = out["record"].as_str().unwrap();
        let text = std::fs::read_to_string(repo.join(record)).unwrap();
        assert!(text.contains("\"lines\": 6") && text.contains("\"reviewer\": \"r\""), "{text}");
        assert_eq!(slimfit_args(repo, &grow).unwrap().0["changed"], false);
        let dry = slimfit_args(repo, &[&grow[..], &["--dry-run"]].concat()).unwrap().0;
        assert_eq!(dry["would_write"], json!({}));
        std::fs::write(repo.join(record), b"bad").unwrap();
        for flags in [&grow[..], &[&grow[..], &["--dry-run"]].concat()] {
            let errors = slimfit_args(repo, flags).unwrap_err();
            assert!(errors[0].fault.contains(record) && errors[0].fix.contains("retry"));
            assert_eq!(std::fs::read(repo.join(record)).unwrap(), b"bad");
        }
        std::fs::write(repo.join(record), &text).unwrap();
        git(repo, &["add", record]);
        assert!(growth().1.is_none());
        std::fs::remove_file(repo.join(record)).unwrap();
        let cut = [&["record-growth"][..], &full, &["--cut", "two()", "--answer", "needed for parity"]].concat();
        slimfit_args(repo, &cut).unwrap();
        git(repo, &["add", "-A"]);
        assert!(growth().1.is_none());
        std::fs::write(repo.join(record), text).unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "grow"]);
        let (_, violation, paths) = growth();
        let paths = paths.as_array().unwrap();
        assert!(violation.is_none() && paths.contains(&json!(record)) && paths.contains(&json!(bad)));
        let (next, _) = slimfit(repo, "next --kind justify-growth").unwrap();
        assert!(next["task"].is_null(), "{next:#}");
        let (report, _) = slimfit(repo, "report --points 1").unwrap();
        assert_eq!(report["growth_records"], json!({ "as_is": 1, "cut": 1 }), "{report:#}");
        assert_eq!(report["history"][0]["growth_records"], report["growth_records"]);
    }

    /// A stale remote ref must not hide any of the 54 added lines.
    /// Only an explicit target at the intermediate commit gives 9.
    #[test]
    fn growth_ignores_a_stale_proving_tip_unless_targeted() {
        let (dir, cfg) = sample_repo();
        let repo = dir.path();
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        let lib = repo.join("src/lib.rs");
        let commit = |fns: std::ops::Range<u32>, msg: &str| {
            let mut text = std::fs::read_to_string(&lib).unwrap();
            fns.for_each(|i| text += &format!("pub fn f{i}() -> u32 {{\n    {i}\n}}\n"));
            std::fs::write(&lib, text).unwrap();
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", msg]);
        };
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "B"]);
        git(repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        commit(0..15, "P: 45 lines of other landings");
        git(repo, &["update-ref", "refs/remotes/origin/proving", "HEAD"]);
        let p = String::from_utf8(
            std::process::Command::new("git").arg("-C").arg(repo).args(["rev-parse", "HEAD"]).output().unwrap().stdout,
        )
        .unwrap();
        commit(15..18, "the change: 9 lines");
        let landing = |args| {
            let (_, v, out) = unrecorded_growth(repo, args);
            (out["landing"]["growth"].as_i64().unwrap(), v.is_some(), out["landing"].clone())
        };
        let (growth, due, l) = landing("");
        assert_eq!((growth, due, l["target"].as_str()), (54, true, Some("origin/HEAD")), "{l:#}");
        let explicit = " --target origin/proving";
        let (growth, due, l) = landing(explicit);
        assert_eq!((growth, due), (9, false), "{l:#}");
        assert_eq!((l["target"].as_str(), l["from"].as_str()), (Some("origin/proving"), Some(p.trim())), "{l:#}");
        // The same explicit target also works after a merge.
        git(repo, &["checkout", "-q", "--detach", "origin/proving"]);
        git(repo, &["merge", "-q", "--no-ff", "--no-edit", "@{-1}"]);
        assert_eq!(landing(explicit).0, 9);
        git(repo, &["update-ref", "refs/remotes/origin/proving", "HEAD"]);
        assert_eq!(landing(explicit).0, 0);
        assert_eq!(landing("").0, 54);
        for stale in [
            &["update-ref", "refs/remotes/origin/proving", "origin/main~1"][..],
            &["update-ref", "-d", "refs/remotes/origin/proving"],
        ] {
            git(repo, stale);
            let (growth, due, l) = landing("");
            assert_eq!((growth, due, l["target"].as_str()), (54, true, Some("origin/HEAD")), "{l:#}");
        }
    }

    /// Naming the usual target explicitly still holds growth when it
    /// shares a commit with the configured mutants range and a stale ref.
    #[test]
    fn a_landing_owes_its_growth_while_proving_is_main() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.check.mutants_target = Some("origin/main".into());
        cfg.check.growth_allowance = 4;
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "B"]);
        git(repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        git(repo, &["update-ref", "refs/remotes/origin/proving", "HEAD"]);
        git(repo, &["checkout", "-qb", "grow"]);
        let lib = repo.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(&lib, text + "\npub fn one() -> u8 {\n    1\n}\npub fn two() -> u8 {\n    2\n}\n").unwrap();
        git(repo, &["commit", "-qam", "the change: 6 lines"]);
        // Move the refs together while the change is in progress.
        git(repo, &["checkout", "-qb", "other", "origin/main"]);
        std::fs::write(repo.join("NOTES"), "x\n").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "other"]);
        git(repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(repo, &["update-ref", "refs/remotes/origin/proving", "HEAD"]);
        git(repo, &["checkout", "-q", "grow"]);
        git(repo, &["merge", "-q", "--no-ff", "--no-edit", "origin/HEAD"]);
        let plain = unrecorded_growth(repo, "").1.expect("plain check owes a growth record");
        assert!(plain["fix"].as_str().unwrap().contains("adds 6 source line(s) net"), "{plain:#}");
        let (owes, named, _) = unrecorded_growth(repo, " --target origin/HEAD");
        assert_eq!((owes["owed"].as_bool(), &owes["fix"], named.as_ref()), (Some(true), &plain["fix"], Some(&plain)));
        assert_eq!(unrecorded_growth(repo, " --target origin/main").1, None, "the configured mutants range");
    }

    /// Code from before the rule is not charged: the baseline's
    /// `mutants_from` moves where a landing starts while the target is
    /// behind it, and a line added after it is held as ever. A cut that is
    /// not on HEAD's history counts for nothing.
    #[test]
    fn code_from_before_the_rule_is_not_charged() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let add = |file: &str, text: &str| {
            let p = repo.join(file);
            std::fs::write(&p, std::fs::read_to_string(&p).unwrap() + text).unwrap();
        };
        let cut = |at: &str| {
            let p = repo.join(crate::ratchet::FILE);
            let mut b: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            b["mutants_from"] = at.into();
            std::fs::write(p, b.to_string()).unwrap();
        };
        let out = |args: &[&str]| {
            let o = std::process::Command::new("git")
                .args(["-c", "user.email=t@slimfit", "-c", "user.name=t", "-C"])
                .arg(repo)
                .args(args)
                .output()
                .unwrap();
            String::from_utf8(o.stdout).unwrap().trim().to_string()
        };
        let held = |want: u8| {
            let (out, code) = slimfit(repo, "check").unwrap();
            assert_eq!(code, want, "{out:#}");
            (out["landing"]["from"].as_str().unwrap().to_string(), out["landing"]["lines"].as_u64().unwrap())
        };
        git(repo, &["checkout", "-qb", "a"]);
        add("src/lib.rs", "\npub fn before_the_rule() -> u8 {\n    1\n}\n");
        git(repo, &["commit", "-qam", "before the rule"]);
        let before = out(&["rev-parse", "HEAD"]);
        cut(&before);
        let (from, n) = held(slimfit_core::EXIT_OK);
        assert_eq!((from.as_str(), n), (before.as_str(), 0));
        // A ratchet keeps the cut.
        slimfit(repo, "ratchet").unwrap();
        assert_eq!(crate::ratchet::load(repo).unwrap().mutants_from.as_deref(), Some(before.as_str()));
        // A line added after the cut is the change's, with no record: check fails.
        add("src/lib.rs", "\npub fn after_the_rule() -> u8 {\n    2\n}\n");
        assert_eq!(held(slimfit_core::EXIT_VIOLATION), (before.clone(), 3));
        // A cut not on HEAD's history (or no commit at all) moves nothing.
        let target = out(&["rev-parse", "target"]);
        for elsewhere in [out(&["commit-tree", "-m", "x", "-p", "target", "target^{tree}"]), "0".repeat(40)] {
            cut(&elsewhere);
            assert_eq!(held(slimfit_core::EXIT_VIOLATION), (target.clone(), 6));
        }
    }

    /// A change that adds uncovered lines leaves `check` green:
    /// its answer says how far `uncovered_lines` rose and names the spans
    /// holding a line the change adds, and only those; `ratchet` keeps the
    /// lower count, and refuses to loosen what bounds nothing.
    #[test]
    fn new_uncovered_lines_are_named_not_failed() {
        let dir = covered_sample(|cfg| cfg.check.target = Some("target".into()));
        let repo = dir.path();
        // The target lacks `unused`'s body (lines 6-8), which the sample's coverage leaves unrun.
        let lib = repo.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        let body = "    let doubled = x * 2;\n    let shifted = doubled + 7;\n    shifted / 3\n";
        std::fs::write(&lib, text.replace(body, "")).unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "target"]);
        git(repo, &["branch", "target"]);
        std::fs::write(&lib, &text).unwrap();
        slimfit(repo, "ratchet").unwrap();
        let none = ["record-mutants", "--no-mutants", "arithmetic", "--picker", "p", "--author", "a"];
        let (out, _) = slimfit_args(repo, &none).unwrap();
        assert!(out["record"].is_string(), "{out:#}");
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "a"]);
        let p = repo.join(crate::ratchet::FILE);
        let mut b: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let measured = b["suites"]["rust"]["uncovered_lines"].as_u64().unwrap();
        b["suites"]["rust"]["uncovered_lines"] = 0.into();
        std::fs::write(&p, b.to_string()).unwrap();
        let (out, code) = slimfit(repo, "check").unwrap();
        assert_eq!((code, &out["verdict"]["violations"]), (slimfit_core::EXIT_OK, &serde_json::json!([])), "{out:#}");
        let t = &out["verdict"]["uncovered_lines"][0];
        assert_eq!((t["baseline"].as_f64(), t["current"].as_f64()), (Some(0.0), Some(measured as f64)), "{t:#}");
        let hash = crate::test_shape::fnv(&text.lines().skip(4).take(5).collect::<Vec<_>>().join("\n"));
        let span = serde_json::json!([
            { "file": "src/lib.rs", "start": 5, "end": 9, "lines": 5, "function": "unused", "hash": hash }
        ]);
        assert_eq!(t["new_spans"], span, "{t:#}");
        // Kept low, and not loosened: there is no bound to raise.
        slimfit(repo, "ratchet").unwrap();
        assert_eq!(crate::ratchet::load(repo).unwrap().suites["rust"].uncovered_lines, 0);
        let f = faults(repo, "ratchet --loosen uncovered_lines --reason r");
        assert!(f[0].fault.contains("never loosened") && f[0].fix.contains("asserts what the lines decide"), "{f:?}");
    }

    /// An uncovered span kept is not proposed while its lines'
    /// text is unchanged; an edit in it brings it back, and `ratchet` drops
    /// the stale verdict.
    #[test]
    fn a_kept_span_returns_once_a_line_of_it_changes() {
        let dir = covered_sample(|_| ());
        let repo = dir.path();
        slimfit(repo, "init").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "init"]);
        let proposed = |repo: &Path| {
            let (out, _) = slimfit(repo, "next --all --kind uncovered").unwrap();
            out["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["summary"].as_str().unwrap().starts_with("src/lib.rs:5-9 "))
        };
        assert!(proposed(repo));
        let f = faults(repo, "keep src/lib.rs:5-8 --reason r");
        assert!(f[0].fault.contains("no suite's coverage has an uncovered span src/lib.rs:5-8"), "{f:?}");
        // Verdicts on the same lines in another suite, and on other lines in this one.
        let p = repo.join(crate::ratchet::FILE);
        let mut b: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let verdict = |suite: &str, start: u32, end: u32| json!({ "suite": suite, "file": "src/lib.rs", "start": start, "end": end, "hash": "h", "reason": "r" });
        b["kept_spans"] = json!([verdict("go", 5, 9), verdict("rust", 1, 2)]);
        std::fs::write(&p, b.to_string()).unwrap();
        let keep = |why: &str| slimfit_args(repo, &["keep", "src/lib.rs:5-9", "--reason", why]).unwrap().0;
        keep("first");
        let out = keep("runs only under the real host");
        // Kept again, it replaces its own verdict only.
        let spans = out["kept_spans"].as_array().unwrap();
        assert_eq!(spans[..2], [verdict("go", 5, 9), verdict("rust", 1, 2)], "{out:#}");
        let k = &spans[2];
        assert_eq!(
            (spans.len(), &k["file"], &k["start"], &k["end"], &k["function"], &k["reason"]),
            (3, &json!("src/lib.rs"), &json!(5), &json!(9), &json!("unused"), &json!("runs only under the real host"))
        );
        assert!(!proposed(repo));
        // A line of it edited: proposed again, and the ratchet drops the verdict.
        let lib = repo.join("src/lib.rs");
        std::fs::write(&lib, std::fs::read_to_string(&lib).unwrap().replace("doubled + 7", "doubled + 8")).unwrap();
        assert!(proposed(repo));
        slimfit(repo, "ratchet").unwrap();
        slimfit_args(repo, &["record-mutants", "--no-mutants", "a constant", "--picker", "p", "--author", "a"])
            .unwrap();
        // The other suite's verdict is not this measurement's to judge: it stays.
        let left = crate::ratchet::load(repo).unwrap().kept_spans;
        assert_eq!(left.iter().map(|k| k.suite.as_str()).collect::<Vec<_>>(), ["go"]);
    }

    /// Given LLVM prefixes a file-private function's coverage name with its
    /// source path (`<path>:<symbol>`)
    /// When a span in such a function is kept and the same tree is later
    /// measured under another path
    /// Then the baseline holds no path, the span stays kept across paths, and
    /// a verdict already recorded with a path still matches until rewritten.
    #[test]
    fn a_kept_span_in_a_private_function_holds_across_worktree_paths() {
        let name_dir = tempfile::tempdir().unwrap();
        let name_file = name_dir.path().join("name");
        let symbol = "$s17BoltDisplaySenderC20prepare33_ABCDEFySb_tF";
        let path_a = "/Users/a/wt-1/.slimfit/out/sender/stage/Conn.swift";
        let path_b = "/Users/b/wt-2/.slimfit/out/sender/stage/Conn.swift";
        std::fs::write(&name_file, format!("{path_a}:{symbol}")).unwrap();
        let dir = covered_sample(|cfg| {
            let tests = cfg.suites[0].overrides.test_command.as_mut().unwrap();
            tests.push_str(&format!(
                " && n=$(cat '{}') && sed \"s#_RNvCsdQ98wxMlzei_4calc6unused#$n#g\" \"$SLIMFIT_OUT/lcov.info\" > \"$SLIMFIT_OUT/l\" && mv \"$SLIMFIT_OUT/l\" \"$SLIMFIT_OUT/lcov.info\"",
                name_file.display()
            ));
        });
        let repo = dir.path();
        slimfit(repo, "init").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "init"]);
        let proposed = || {
            let (out, _) = slimfit(repo, "next --all --kind uncovered").unwrap();
            out["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["summary"].as_str().unwrap().starts_with("src/lib.rs:5-9 "))
                .cloned()
        };
        let task = proposed().expect("uncovered span proposed");
        assert_eq!(task["evidence"]["function"], json!(symbol));
        assert!(!task["summary"].as_str().unwrap().contains(path_a));

        let (out, _) = slimfit_args(repo, &["keep", "src/lib.rs:5-9", "--reason", "host only"]).unwrap();
        assert_eq!(out["kept_spans"][0]["function"], json!(symbol));
        let p = repo.join(crate::ratchet::FILE);
        let baseline_text = std::fs::read_to_string(&p).unwrap();
        assert!(!baseline_text.contains(path_a), "{baseline_text}");
        assert!(proposed().is_none());

        std::fs::write(&name_file, format!("{path_b}:{symbol}")).unwrap();
        slimfit(repo, "check --fresh").unwrap();
        assert!(proposed().is_none());
        slimfit(repo, "ratchet").unwrap();
        assert_eq!(crate::ratchet::load(repo).unwrap().kept_spans.len(), 1);

        let mut b: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        b["kept_spans"][0]["function"] = json!(format!("{path_a}:{symbol}"));
        std::fs::write(&p, serde_json::to_string_pretty(&b).unwrap()).unwrap();
        assert!(proposed().is_none());
        slimfit(repo, "ratchet").unwrap();
        assert_eq!(crate::ratchet::load(repo).unwrap().kept_spans.len(), 1);

        slimfit_args(repo, &["keep", "src/lib.rs:5-9", "--reason", "host only"]).unwrap();
        let baseline_text = std::fs::read_to_string(&p).unwrap();
        assert!(!baseline_text.contains(path_a), "{baseline_text}");
        assert_eq!(crate::ratchet::load(repo).unwrap().kept_spans[0].function.as_deref(), Some(symbol));
    }

    /// Two suites over one file: `uncovered` tasks are due
    /// only for lines neither runs, each once, a span cut where the other
    /// suite runs a line of it; `keep` takes such a piece; each suite's
    /// `uncovered_lines` is its own.
    #[test]
    fn a_line_any_suite_runs_is_tested() {
        let dir = covered_sample(|cfg| {
            // `other` runs line 7 of `unused` and not `negate` (16-17), which `rust` runs.
            let mut other = cfg.suites[0].clone();
            other.name = "other".into();
            let tests = other.overrides.test_command.as_mut().unwrap();
            let edit = "s/^DA:7,0/DA:7,1/; s/^DA:16,1/DA:16,0/; s/^DA:17,1/DA:17,0/";
            tests.push_str(&format!(" && sed '{edit}' \"$SLIMFIT_OUT/lcov.info\" > \"$SLIMFIT_OUT/l\" && mv \"$SLIMFIT_OUT/l\" \"$SLIMFIT_OUT/lcov.info\""));
            cfg.suites.push(other);
        });
        let repo = dir.path();
        slimfit(repo, "init").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "init"]);
        let proposed = || {
            let (out, _) = slimfit(repo, "next --all --kind uncovered").unwrap();
            let tasks = out["tasks"].as_array().unwrap().clone();
            tasks
                .iter()
                .map(|t| (t["suite"].as_str().unwrap().to_string(), t["summary"].as_str().unwrap().to_string()))
                .collect::<Vec<_>>()
        };
        let summary = |at: &str| format!("src/lib.rs:{at} (2 lines) runs under no test");
        assert_eq!(
            proposed(),
            [
                ("rust".to_string(), "src/lib.rs:5-6 (2 lines, in unused) runs under no test".to_string()),
                ("rust".into(), summary("8-9"))
            ]
        );
        let b = crate::ratchet::load(repo).unwrap();
        assert_eq!((b.suites["rust"].uncovered_lines, b.suites["other"].uncovered_lines), (5, 6));
        let out = slimfit_args(repo, &["keep", "src/lib.rs:8-9", "--reason", "r"]).unwrap().0;
        assert_eq!(out["kept_spans"][0]["suite"], "rust", "{out:#}");
        assert_eq!(proposed().len(), 1);
    }

    /// A repo holding its mutants at the base (`mutants_target`) with one
    /// landing on proving since: what a promotion samples.
    fn promotion_repo(edit: impl FnOnce(&mut crate::config::Config)) -> tempfile::TempDir {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("proving".into());
        cfg.check.mutants_target = Some("base".into());
        edit(&mut cfg);
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "base"]);
        let p = repo.join("src/lib.rs");
        std::fs::write(&p, std::fs::read_to_string(&p).unwrap() + "\npub fn a_one() -> u8 {\n    1\n}\n").unwrap();
        git(repo, &["commit", "-qam", "a, landed"]);
        git(repo, &["branch", "proving"]);
        dir
    }

    /// Of a range, a record counts only when the commit of its tree holds a
    /// landing of it: not one made where the range starts, or before, nor on
    /// a branch's own commit, merged into it since (the record of the range
    /// before, landing late). One whose commit the repo lacks counts.
    #[test]
    fn a_range_is_not_held_by_the_record_of_the_range_before() {
        let dir = promotion_repo(|_| ());
        let repo = dir.path();
        // The change is a branch's own commit, and its merge the range's one landing.
        git(repo, &["branch", "own"]);
        git(repo, &["checkout", "-qB", "proving", "base"]);
        git(repo, &["commit", "-q", "--allow-empty", "-m", "the last landing of the range before"]);
        git(repo, &["branch", "-f", "base", "proving"]);
        git(repo, &["checkout", "-qb", "late"]);
        git(repo, &["merge", "-q", "--no-ff", "--no-edit", "own"]);
        git(repo, &["checkout", "-q", "proving"]);
        git(repo, &["merge", "-q", "--no-ff", "--no-edit", "late"]);
        let record = |rev: &str| {
            let commit = crate::git::run(repo, &["rev-parse", rev]).map_or(rev.to_string(), |c| c.trim().to_string());
            let record = crate::landing::Record {
                tree: format!("{commit}+0"),
                picker: "p".into(),
                author: "a".into(),
                none: Some("w".into()),
                ..Default::default()
            };
            let (path, text) = crate::landing::file_in(crate::landing::DIR, &record).unwrap();
            std::fs::create_dir_all(repo.join(crate::landing::DIR)).unwrap();
            std::fs::write(repo.join(&path), text).unwrap();
            git(repo, &["add", &path]);
            path
        };
        let check = || {
            let (out, code) = slimfit(repo, "check --target base").unwrap();
            let failed = out["verdict"]["violations"].as_array().unwrap().iter().map(|v| v["metric"].clone()).collect();
            (code, Value::Array(failed), out["landing"]["records"].clone())
        };
        for before in ["base", "base~1", "late"] {
            record(before);
            assert_eq!(check(), (slimfit_core::EXIT_VIOLATION, json!(["unrecorded_mutants"]), json!([])), "{before}");
        }
        for of_the_range in ["proving", &"0".repeat(40)] {
            let path = record(of_the_range);
            assert_eq!(check(), (slimfit_core::EXIT_OK, json!([]), json!([path])), "{of_the_range}");
            git(repo, &["rm", "-qf", &path]);
        }
    }

    /// The sample runs at a promotion, over its range, beside its picks:
    /// no name picked is drawn, a sampled survivor answers as
    /// a `sampled` surviving-mutant task and never a bound, the same tip
    /// draws the same, `ratchet --target` writes the record beside the
    /// range's, and `report` tallies it beside the picks. `next --sample`
    /// draws nothing and says where the sample runs.
    #[test]
    fn a_promotion_samples_its_range_and_records_it_with_its_picks() {
        let dir = promotion_repo(|_| ());
        let repo = dir.path();
        let (next, code) = slimfit(repo, "next --all --sample 5").unwrap();
        assert_eq!(code, 0, "{next:#}");
        assert!(next["tasks"].as_array().unwrap().iter().all(|t| t["kind"] != "record-sample"), "{next:#}");
        assert!(next["notes"].as_array().unwrap().iter().any(|n| n == crate::tasks::SAMPLE_MOVED), "{next:#}");
        assert!(!repo.join(".slimfit/out/sample.json").exists());

        // A promotion past `mutants_bound` has already moved `mutants_target` to HEAD:
        // its range is taken by its base, as the picks take it.
        let rev = |r: &str| {
            let o = std::process::Command::new("git").arg("-C").arg(repo).args(["rev-parse", r]).output().unwrap();
            String::from_utf8(o.stdout).unwrap().trim().to_string()
        };
        let from = rev("base");
        git(repo, &["branch", "-f", "base", "proving"]);
        let killed = "src/lib.rs:12:9: replace >= with < in is_adult";
        let promote = ["check", "--mutants", killed, "--why", "the age bound", "--sample", "25", "--target", &from];
        let (out, code) = slimfit_args(repo, &promote).unwrap();
        // Never a bound: the range's picks pass with the sampled survivors outstanding.
        assert_eq!((code, out["verdict"]["ok"].as_bool()), (0, Some(true)), "{out:#}");
        let sampled = &out["sampled"];
        let survivors = sampled["tasks"].as_array().unwrap();
        assert!(
            !survivors.is_empty()
                && survivors.iter().all(|t| t["kind"] == "surviving-mutant" && t["evidence"]["source"] == "sampled"),
            "{out:#}"
        );
        let named = survivors.iter().flat_map(|t| t["evidence"]["survivors"].as_array().unwrap().clone());
        assert!(named.map(|m| m["name"].clone()).any(|n| n == "src/lib.rs:12:5: replace is_adult -> bool with true"));
        let sample: crate::measure::sample::Sample = serde_json::from_value(sampled["record"].clone()).unwrap();
        let drawn: Vec<&str> = sample.drawn["rust"].iter().map(|d| d.name.as_str()).collect();
        assert_eq!((drawn.len(), sample.pool), (25, 25), "{sample:?}");
        assert!(!drawn.contains(&killed), "{drawn:?}");
        assert_eq!((sample.from.as_str(), sample.tip.as_str()), (from.as_str(), rev("HEAD").as_str()));
        let path = format!("{}/{}-{from}.json", crate::measure::sample::DIR, sample.tip);
        assert_eq!(sampled["path"], json!(path));
        // The same tip draws the same.
        let (again, _) = slimfit_args(repo, &promote).unwrap();
        assert_eq!(again["sampled"], out["sampled"]);

        // A sample conflict leaves both the evidence and the baseline alone.
        let file = repo.join(&path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{").unwrap();
        let baseline = || std::fs::read(repo.join(crate::ratchet::FILE)).ok();
        let old = baseline();
        assert!(faults(repo, &format!("ratchet --target {from}"))[0].fault.contains(&path));
        assert_eq!(baseline(), old);
        assert_eq!(std::fs::read(&file).unwrap(), b"{");
        std::fs::remove_file(file).unwrap();

        // Recorded beside the range's picks, and committed with them.
        let (out, _) = slimfit(repo, &format!("ratchet --target {from}")).unwrap();
        assert_eq!(out["sample"], json!(path), "{out:#}");
        assert_eq!(out["changed"], true);
        std::fs::remove_file(repo.join(&path)).unwrap();
        let only_sample = slimfit(repo, &format!("ratchet --target {from}")).unwrap().0;
        assert_eq!(only_sample["changed"], true);
        let (out, _) = slimfit(repo, &format!("record-mutants --target {from} --picker p --author a")).unwrap();
        assert!(out["record"].as_str().unwrap().starts_with(".slimfit/mutants/"), "{out:#}");
        let written: crate::measure::sample::Sample =
            serde_json::from_str(&std::fs::read_to_string(repo.join(&path)).unwrap()).unwrap();
        assert_eq!(written, sample);
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "the promotion's record"]);
        let (held, code) = slimfit(repo, &format!("check --target {from}")).unwrap();
        assert_eq!(code, 0, "{held:#}");
        let (report, _) = slimfit(repo, "report --points 1").unwrap();
        let survival = &report["history"][0]["mutants_survival"];
        assert_eq!((survival["picker"]["ran"].as_u64(), survival["picker"]["survived"].as_u64()), (Some(1), Some(0)));
        assert_eq!(survival["sampled"]["ran"].as_u64(), Some(25), "{survival:#}");
    }

    /// A sample leaves out the mutant picked, not its twin, the same change
    /// elsewhere in its function: a pick of this run by its name, and a
    /// record's wherever its line has moved since. Once that line is
    /// rewritten either twin may be the pick: both are left out, and named.
    /// Their names end in turtles' id, which changes as the line moves.
    #[test]
    fn a_sample_draws_the_twin_of_a_pick() {
        let list = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports/mutants.list.json"),
        )
        .unwrap();
        let list = list.replace("16:5: delete - in negate", "16:5: replace >= with < in is_adult");
        let list = list.replace("replace >= with < in is_adult", "replace >= with < in is_adult [m-0a]");
        let dir = promotion_repo(|cfg| {
            let command = cfg.suites[0].overrides.mutants_command.as_mut().unwrap();
            let real = command.split_whitespace().find(|w| w.contains("mutants.list.json")).unwrap();
            *command = command.replace(real.trim_end_matches(";;"), ".git/list.json");
        });
        let repo = dir.path();
        std::fs::write(repo.join(".git/list.json"), &list).unwrap();
        let (pick, twin) = ("12:9: replace >= with < in is_adult [m-0a]", "16:5: replace >= with < in is_adult [m-0a]");
        // Every mutant drawn (their names without the file), and what the answer notes.
        let sampled = |picks: &[&str]| {
            let args = [&["check", "--sample", "30", "--target", "base"], picks].concat();
            let sampled = slimfit_args(repo, &args).unwrap().0["sampled"].clone();
            let drawn = sampled["record"]["drawn"]["rust"].as_array().unwrap().iter();
            let drawn: Vec<String> =
                drawn.map(|d| d["name"].as_str().unwrap().replacen("src/lib.rs:", "", 1)).collect();
            assert_eq!(sampled["record"]["pool"].as_u64(), Some(drawn.len() as u64), "{sampled:#}");
            (drawn, sampled["notes"].clone())
        };
        let has = |drawn: &[String], name: &str| drawn.iter().any(|d| d == name);

        let (drawn, notes) = sampled(&["--mutants", &format!("src/lib.rs:{pick}"), "--why", "the age bound"]);
        assert_eq!((drawn.len(), has(&drawn, pick), has(&drawn, twin)), (25, false, true), "{drawn:?}");
        assert_eq!(notes, json!([]));

        slimfit(repo, "record-mutants --target base --picker p --author a").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "the record"]);
        let lib = repo.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(&lib, format!("// moved\n{text}")).unwrap();
        git(repo, &["commit", "-qam", "an edit above"]);
        let moved = list.replace("rs:16:5: ", "rs:17:5: ").replace("rs:12:9: ", "rs:13:9: ").replace("m-0a", "m-0b");
        std::fs::write(repo.join(".git/list.json"), moved).unwrap();
        let (pick, twin) = (pick.replace("12:9", "13:9"), twin.replace("16:5", "17:5"));
        let (pick, twin) = (pick.replace("m-0a", "m-0b"), twin.replace("m-0a", "m-0b"));
        let (drawn, notes) = sampled(&[]);
        assert_eq!((drawn.len(), has(&drawn, &pick), has(&drawn, &twin)), (25, false, true), "{drawn:?}");
        assert_eq!(notes, json!([]));

        std::fs::write(&lib, format!("// moved\n{}", text.replace("age >= 18", "age >= 18 // of age"))).unwrap();
        git(repo, &["commit", "-qam", "its line rewritten"]);
        let (drawn, notes) = sampled(&[]);
        assert_eq!((drawn.len(), has(&drawn, &pick), has(&drawn, &twin)), (24, false, false), "{drawn:?}");
        let note = notes[0].as_str().unwrap();
        assert!(note.contains(&pick) && note.contains(&twin) && notes.as_array().unwrap().len() == 1, "{notes:#}");
    }

    /// A MoonBit mutant inside a proof clause (a function's contract, a loop's
    /// invariants, a `proof_assert`) is neither listed nor drawn, as no test can
    /// kill it, and the answer says how many were left out; those of the bodies
    /// beside the clauses are.
    #[test]
    fn a_mutant_only_the_prover_reads_is_neither_listed_nor_drawn() {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/moonbit-proof");
        let moonbit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/moonbit/reports");
        let dir = promotion_repo(|cfg| {
            let suite: crate::config::Config = toml::from_str(&format!(
                r#"
                [[suite]]
                name = "moonbit"
                preset = "moonbit"
                build_command = "true"
                test_command = "cp {r}/moon-test.txt {r}/cobertura.xml \"$SLIMFIT_OUT\""
                tests_report = {{ format = "moon-test", path = "$SLIMFIT_OUT/moon-test.txt" }}
                coverage_report = {{ format = "cobertura", path = "$SLIMFIT_OUT/cobertura.xml" }}
                mutants_command = "f() {{ case \" $* \" in *\" --list \"*) cat {s}/reports/mutants.list.json;; *) echo '{{\"outcomes\": []}}' > \"$SLIMFIT_OUT/turtles.json\";; esac; }}; f"
                "#,
                r = moonbit.display(),
                s = sample.display(),
            ))
            .unwrap();
            cfg.suites = suite.suites;
        });
        let repo = dir.path();
        std::fs::create_dir(repo.join("calc")).unwrap();
        std::fs::copy(sample.join("calc/calc.mbt"), repo.join("calc/calc.mbt")).unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "a function with a contract"]);
        let bodies = [
            "calc/calc.mbt:11:16: replace + with - in sum_below",
            "calc/calc.mbt:11:25: replace + with - in sum_below",
            "calc/calc.mbt:25:7: replace >= with < in is_adult",
            "calc/calc.mbt:9:25: replace < with > in sum_below",
        ];
        let names = |of: &serde_json::Value| {
            let mut names: Vec<String> = (of.as_array().unwrap().iter())
                .map(|c| crate::model::untagged(c["name"].as_str().unwrap()).to_string())
                .collect();
            names.sort();
            names
        };
        let note = |done| {
            format!(
                "25 mutant(s) not {done} in suite moonbit: each is inside a proof clause, which only `moon prove` reads, so no test can kill it"
            )
        };

        let (listing, _) = slimfit(repo, "check --mutants --target base").unwrap();
        assert_eq!(names(&listing["candidates"]["moonbit"]), bodies);
        assert_eq!(listing["notes"], json!([note("listed")]));
        let (out, _) = slimfit(repo, "check --sample 30 --target base").unwrap();
        assert_eq!(out["sampled"]["record"]["pool"], json!(4), "{out:#}");
        assert_eq!(names(&out["sampled"]["record"]["drawn"]["moonbit"]), bodies);
        assert_eq!(out["sampled"]["notes"], json!([note("sampled")]));
    }

    /// Two promotions whose ranges end at one tip each record their sample
    /// in a file of its own, and `report` counts both, and one committed
    /// under the name samples had before, the tip alone.
    #[test]
    fn samples_of_two_ranges_at_one_tip_are_two_files_and_both_count() {
        let dir = promotion_repo(|_| ());
        let repo = dir.path();
        let p = repo.join("src/lib.rs");
        std::fs::write(&p, std::fs::read_to_string(&p).unwrap() + "\npub fn b_two() -> u8 {\n    2\n}\n").unwrap();
        git(repo, &["commit", "-qam", "b, landed"]);
        let mut paths = std::collections::BTreeSet::new();
        for target in ["base", "proving"] {
            let (out, _) = slimfit(repo, &format!("check --sample 2 --target {target}")).unwrap();
            let (ratcheted, _) = slimfit(repo, &format!("ratchet --target {target}")).unwrap();
            assert_eq!(ratcheted["sample"], out["sampled"]["path"], "{ratcheted:#}");
            paths.insert(repo.join(ratcheted["sample"].as_str().unwrap()));
        }
        assert_eq!(paths.len(), 2, "{paths:?}");
        let ran = || {
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", "samples"]);
            let (report, _) = slimfit(repo, "report --points 1").unwrap();
            report["history"][0]["mutants_survival"]["sampled"]["ran"].as_u64()
        };
        assert_eq!(ran(), Some(4));
        let old = repo.join(crate::measure::sample::DIR).join("956a6eb97e2d4f4f3aa73861d8853202d0d85280.json");
        std::fs::copy(paths.first().unwrap(), old).unwrap();
        assert_eq!(ran(), Some(6));
    }

    /// `--sample` runs only at a promotion: refused without `--target`
    /// naming `mutants_target` or a base HEAD holds, with a listing, and in a repo without
    /// `mutants_target`. It draws only from suites whose tool runs a
    /// mutant by name, and names the others.
    #[test]
    fn a_sample_runs_only_at_a_promotion_and_skips_suites_that_cannot_pick() {
        let dir = promotion_repo(|cfg| {
            let mut other = cfg.suites[0].clone();
            other.name = "unpicked".into();
            other.overrides.mutants_pick_flag = Some(String::new());
            cfg.suites.push(other);
        });
        let repo = dir.path();
        let f = faults(repo, "check --sample 5");
        assert_eq!(f[0].fault, "--sample without `--target base`", "{f:?}");
        // A rev off HEAD's history has no range to draw from.
        git(repo, &["checkout", "-qb", "aside", "base"]);
        git(repo, &["commit", "-q", "--allow-empty", "-m", "aside"]);
        git(repo, &["checkout", "-q", "proving"]);
        let f = faults(repo, "check --sample 5 --target aside");
        assert_eq!(f[0].fault, "--sample with `--target aside`, not an ancestor of HEAD", "{f:?}");
        assert!(f[0].fix.contains("--target base"), "{f:?}");
        let f = faults(repo, "check --mutants --sample 5 --target base");
        assert!(f[0].fault.starts_with("--sample with a listing"), "{f:?}");

        let (out, code) = slimfit(repo, "check --sample 5 --target base").unwrap();
        assert_eq!(code, slimfit_core::EXIT_VIOLATION, "the range still owes its record: {out:#}");
        let note = "mutants not sampled in suite unpicked: its mutation tool cannot run a mutant by name";
        assert_eq!(out["sampled"]["notes"], json!([note]), "{out:#}");
        let sample: crate::measure::sample::Sample = serde_json::from_value(out["sampled"]["record"].clone()).unwrap();
        assert_eq!(sample.drawn.keys().collect::<Vec<_>>(), ["rust"], "{out:#}");
        assert_eq!(sample.drawn["rust"].len(), 5, "{out:#}");

        let mut cfg = crate::config::load(repo).unwrap();
        cfg.check.mutants_target = None;
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        let f = faults(repo, "check --sample 5 --target base");
        assert!(f[0].fault.starts_with("--sample in a repo without [check] mutants_target"), "{f:?}");
    }

    /// A Rust suite below the repository's root, a workspace whose program
    /// the other members reach only through `[dev-dependencies]` (a server
    /// its tests start): the comparison a promotion's range adds in the
    /// program is a source line, listed for the picker, counted in
    /// `landing.lines` and drawn by the sample.
    #[test]
    fn a_suite_below_the_root_lists_what_its_program_adds() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        let app = repo.join("sub/app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::rename(repo.join("src"), app.join("src")).unwrap();
        std::fs::remove_file(repo.join("Cargo.toml")).unwrap();
        let probe = "[package]\nname = \"probe\"\n[dev-dependencies]\napp = { path = \"../app\" }\n";
        crate::workspace::t::write(
            &repo.join("sub"),
            &[
                ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"probe\"]\n"),
                ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
                ("app/src/main.rs", "fn main() -> ExitCode {}\n"),
                ("probe/Cargo.toml", probe),
            ],
        );
        cfg.suites[0].root = "sub".into();
        // The stand-in's mutants, of the program's file where it now is.
        let mutants = cfg.suites[0].overrides.mutants_command.as_mut().unwrap();
        let (r, at) =
            (Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports"), "s#src/lib.rs#app/&#g");
        for f in ["mutants.list.json", "outcomes.json"] {
            let from = r.join(f).to_string_lossy().into_owned();
            *mutants = mutants.replace(&format!("cat {from}"), &format!("sed '{at}' {from}")).replace(
                &format!("cp {from} \"$SLIMFIT_OUT/mutants.out\""),
                &format!("sed '{at}' {from} > \"$SLIMFIT_OUT/mutants.out/{f}\""),
            );
        }
        assert_eq!(mutants.matches("app/&").count(), 2, "{mutants}");
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("proving".into());
        cfg.check.mutants_target = Some("base".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "base"]);
        let lib = app.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        std::fs::write(&lib, text + "\npub fn of_age(age: u8) -> bool {\n    age >= 21\n}\n").unwrap();
        git(repo, &["commit", "-qam", "a, landed"]);
        git(repo, &["branch", "proving"]);

        let (listed, _) = slimfit(repo, "check --mutants --target base").unwrap();
        assert_eq!(listed["landing"]["lines"].as_u64(), Some(3), "{listed:#}");
        assert!(!listed["candidates"]["rust"].as_array().unwrap().is_empty(), "{listed:#}");
        let diff = std::fs::read_to_string(repo.join(".slimfit/out/rust/change.diff")).unwrap();
        assert!(diff.contains("+++ b/app/src/lib.rs") && diff.contains("+    age >= 21"), "{diff}");
        let (out, _) = slimfit(repo, "check --sample 5 --target base").unwrap();
        let sample: crate::measure::sample::Sample = serde_json::from_value(out["sampled"]["record"].clone()).unwrap();
        assert!(sample.pool > 0 && sample.drawn["rust"].len() == 5, "{out:#}");
    }

    /// Three landings whose measured `uncovered_lines` rise:
    /// the ratcheted bound hides it, `report`'s history shows it in
    /// `measured`, and `next` gives a `rising-trend` task naming the
    /// landings and the uncovered span they added; `check` stays green.
    #[test]
    fn a_run_of_rises_shows_in_report_and_is_a_task() {
        let dir = covered_sample(|_| ());
        let repo = dir.path();
        // The first landing lacks `unused`'s body (lines 6-8), which the sample's coverage leaves unrun.
        let lib = repo.join("src/lib.rs");
        let text = std::fs::read_to_string(&lib).unwrap();
        let body = "    let doubled = x * 2;\n    let shifted = doubled + 7;\n    shifted / 3\n";
        std::fs::write(&lib, text.replace(body, "")).unwrap();
        let f = faults(repo, "keep rust:uncovered_lines --kind rising-trend --reason r");
        assert!(f[0].fault.starts_with("no landing's baseline measured uncovered_lines"), "{f:?}");
        // With no landing to read, `check`'s trends say so.
        let (fresh, _) = slimfit(repo, "check").unwrap();
        for metric in ["uncovered_lines", "test_seconds"] {
            let trend = &fresh["verdict"][metric][0];
            assert_eq!(
                (trend.get("last"), trend.get("reference")),
                (Some(&Value::Null), Some(&Value::Null)),
                "{trend:#}"
            );
        }
        slimfit(repo, "ratchet").unwrap();
        let measured = crate::ratchet::load(repo).unwrap().measured["rust"].uncovered_lines;
        // Each landing as its ratchet would have written it, two lines more uncovered each time.
        let land = |uncovered: u64, message: &str| {
            let mut b = crate::ratchet::load(repo).unwrap();
            b.measured.get_mut("rust").unwrap().uncovered_lines = uncovered;
            std::fs::write(repo.join(crate::ratchet::FILE), crate::ratchet::render(&b).unwrap()).unwrap();
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", message]);
        };
        land(measured - 4, "landing 1");
        std::fs::write(&lib, &text).unwrap();
        land(measured - 2, "landing 2");
        let (out, _) = slimfit(repo, "ratchet").unwrap();
        assert!(out["changed"].as_bool().unwrap(), "{out:#}");
        git(repo, &["commit", "-qam", "landing 3"]);
        let b = crate::ratchet::load(repo).unwrap();
        // The bound keeps the first count; what was measured rose past it with `unused` back.
        let last = b.measured["rust"].uncovered_lines;
        assert_eq!(b.suites["rust"].uncovered_lines, measured);
        assert!(last >= measured, "{b:?}");

        let (report, _) = slimfit(repo, "report").unwrap();
        let history = report["history"].as_array().unwrap();
        let seen: Vec<Value> =
            history.iter().map(|p| p["suites"]["rust"]["measured"]["uncovered_lines"].clone()).collect();
        assert_eq!(seen, [Value::Null, (measured - 4).into(), (measured - 2).into(), last.into()], "{report:#}");

        let (next, _) = slimfit(repo, "next --all --kind rising-trend").unwrap();
        let tasks = next["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 1, "{next:#}");
        let e = &tasks[0]["evidence"];
        assert_eq!(e["metric"], "uncovered_lines", "{e:#}");
        let landed: Vec<&str> =
            e["landings"].as_array().unwrap().iter().map(|l| l["subject"].as_str().unwrap()).collect();
        assert_eq!(landed, ["landing 1", "landing 2", "landing 3"]);
        let mut spans = e["spans"].clone();
        assert!(spans[0].as_object_mut().unwrap().remove("hash").is_some_and(|h| h.is_string()), "{e:#}");
        let span =
            serde_json::json!([{ "file": "src/lib.rs", "start": 5, "end": 9, "lines": 5, "function": "unused" }]);
        assert_eq!(spans, span, "{e:#}");
        assert!(tasks[0]["steps"].as_str().unwrap().contains("`git show <commit>`"), "{next:#}");
        // `report` shows what the trend is read against beside `measured`.
        let trend = &report["trends"]["rust"]["uncovered_lines"];
        assert_eq!(
            (trend["reference"].as_f64(), trend["accepted"].clone()),
            (Some((measured - 2) as f64), Value::Null),
            "{report:#}"
        );
        // The levels accepted, each its own: the task stays away while it holds, and `report` shows it.
        let keep = |at: &str| slimfit_args(repo, &["keep", at, "--kind", "rising-trend", "--reason", "host-only"]);
        for at in ["rust:nope", "other:uncovered_lines"] {
            let f = keep(at).unwrap_err();
            assert!(f[0].fault.contains("names none of one suite") && f[0].fix.contains("evidence.keep"), "{f:?}");
        }
        for at in ["test_seconds", "rust:uncovered_lines", "rust:uncovered_lines"] {
            keep(at).unwrap();
        }
        let levels = crate::ratchet::load(repo).unwrap().kept_levels;
        let metrics: Vec<&str> = levels.iter().map(|k| k.metric.as_str()).collect();
        assert_eq!(metrics, ["test_seconds", "uncovered_lines"], "{levels:?}");
        let (next, _) = slimfit(repo, "next --all --kind rising-trend").unwrap();
        assert_eq!(next["tasks"], serde_json::json!([]), "{next:#}");
        let (report, _) = slimfit(repo, "report --lines-only --points 0").unwrap();
        let accepted = |metric: &str| report["trends"]["rust"][metric]["accepted"].as_f64();
        let seconds = b.measured["rust"].test_seconds;
        assert_eq!((accepted("uncovered_lines"), accepted("test_seconds")), (Some(last as f64), seconds), "{report:#}");
        // A task, never a bound: `check` answers each trend beside the last landing and the same reference.
        let (held, code) = slimfit(repo, "check").unwrap();
        assert_eq!((code, held["verdict"]["ok"].as_bool()), (slimfit_core::EXIT_OK, Some(true)), "{held:#}");
        let trend = &held["verdict"]["uncovered_lines"][0];
        assert_eq!(
            ["baseline", "last", "reference", "current"].map(|k| trend[k].as_f64()),
            [measured, last, measured - 2, last].map(|n| Some(n as f64)),
            "{held:#}"
        );
        let time = &held["verdict"]["test_seconds"][0];
        assert_eq!(time["last"].as_f64(), seconds, "{held:#}");
        assert_eq!(time["reference"], report["trends"]["rust"]["test_seconds"]["reference"], "{held:#}");
    }

    /// `report --lines-only` runs no test, and answers `by` only when asked;
    /// `report --fresh` measures again where the cache would answer.
    #[test]
    fn report_lines_only_runs_no_test_and_fresh_measures_again() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        let runs = repo.join("runs");
        let tests = cfg.suites[0].overrides.test_command.as_mut().unwrap();
        *tests = format!("echo run >> '{}'; {tests}", runs.display());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\nruns\n").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "config"]);
        let ran = || std::fs::read_to_string(&runs).map_or(0, |t| t.lines().count());
        let (out, _) = slimfit(repo, "report --lines-only --by src --points 0").unwrap();
        assert_eq!(
            (ran(), out["by"]["src"]["rust"]["prod_lines"].clone()),
            (0, out["current"]["rust"]["prod_lines"].clone())
        );
        assert!(
            out["current"]["rust"]["tests"].is_null() && out["by"]["src"]["rust"]["prod_lines"].as_u64() > Some(0),
            "{out:#}"
        );
        let (out, _) = slimfit(repo, "report --points 0").unwrap();
        assert!(out.get("by").is_none() && ran() == 1, "{out:#}");
        slimfit(repo, "report --fresh --points 0").unwrap();
        assert_eq!(ran(), 2);
    }

    /// A landing whose ratchet followed `--mutants` keeps its
    /// time. The gate's run before the commit times the files the
    /// mutants run then finds under a new HEAD: its time stands, not the
    /// mutants run's own. With no such run, `ratchet` times the tests
    /// itself. Landings so recorded show their rise to `rising-trend`.
    #[test]
    fn a_landing_recorded_after_mutants_keeps_its_time() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        // The slow test's CPU time, as the test command finds it when it runs.
        let clock = tempfile::tempdir().unwrap();
        let cpu = clock.path().join("cpu");
        let set = |secs: &str| std::fs::write(&cpu, format!("0m{secs}s")).unwrap();
        let tests = cfg.suites[0].overrides.test_command.as_mut().unwrap();
        *tests = tests.replace("0m0.600s", &format!("'\"$(cat {})\"'", cpu.display()));
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        set("1.000");
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let lib = repo.join("src/lib.rs");
        let killed = "src/lib.rs:12:9: replace >= with < in is_adult";
        let land = |n: u32, secs: &str, gated: bool| {
            let text = std::fs::read_to_string(&lib).unwrap();
            std::fs::write(&lib, format!("{text}\npub fn f{n}() -> u8 {{\n    {n}\n}}\n")).unwrap();
            set(secs);
            if gated {
                slimfit(repo, "check").unwrap();
            }
            git(repo, &["commit", "-qam", &format!("change {n}")]);
            // A time no gate took: the mutants run's own test run would, and
            // a ratchet timing the tests again would.
            set("9.000");
            let (out, code) = slimfit_args(repo, &["check", "--mutants", killed, "--why", "the age bound"]).unwrap();
            assert_eq!(code, slimfit_core::EXIT_OK, "{out:#}");
            if !gated {
                set(secs);
            }
            slimfit(repo, "ratchet").unwrap();
            slimfit(repo, "record-mutants --picker p --author a").unwrap();
            git(repo, &["add", "-A"]);
            git(repo, &["commit", "-qm", &format!("landing {n}")]);
            crate::ratchet::load(repo).unwrap().measured["rust"].test_seconds
        };
        assert_eq!(land(1, "1.500", true), Some(1.525));
        // No gate's run of these files: the ratchet's own.
        assert_eq!(land(2, "2.000", false), Some(2.025));
        assert_eq!(land(3, "4.000", true), Some(4.025));

        let (next, _) = slimfit(repo, "next --all --kind rising-trend").unwrap();
        let tasks: Vec<&Value> =
            next["tasks"].as_array().unwrap().iter().filter(|t| t["evidence"]["metric"] == "test_seconds").collect();
        assert_eq!(tasks.len(), 1, "{next:#}");
        let landed: Vec<(&str, f64)> = tasks[0]["evidence"]["landings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l["subject"].as_str().unwrap(), l["value"].as_f64().unwrap()))
            .collect();
        assert_eq!(landed, [("adopt", 1.025), ("landing 1", 1.525), ("landing 2", 2.025), ("landing 3", 4.025)]);
    }

    /// A pick that survives its first run and is then killed:
    /// its record keeps `survived` as its first outcome beside the `killed`
    /// it ends with, though the run the record is made of only saw it
    /// killed; `report` counts it as a first-run survivor of a second
    /// agent's picks.
    #[test]
    fn a_pick_killed_after_it_survived_keeps_its_first_outcome() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        // The mutation tool's outcomes, which the author's new test changes.
        let tool_dir = tempfile::tempdir().unwrap();
        let outcomes = tool_dir.path().join("outcomes.json");
        let reports = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports");
        let real = std::fs::read_to_string(reports.join("outcomes.json")).unwrap();
        std::fs::write(&outcomes, &real).unwrap();
        let tool = cfg.suites[0].overrides.mutants_command.as_mut().unwrap();
        *tool = tool.replace(&format!("{}/outcomes.json", reports.to_string_lossy()), &outcomes.to_string_lossy());
        cfg.suites[0].overrides.mutants_tests = Some(crate::config::MutantTests::All);
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let p = repo.join("src/lib.rs");
        std::fs::write(&p, std::fs::read_to_string(&p).unwrap() + "\npub fn a_one() -> u8 {\n    1\n}\n").unwrap();
        let pick = "src/lib.rs:12:5: replace is_adult -> bool with true";
        let (out, code) = slimfit_args(repo, &["check", "--mutants", pick, "--why", "the age bound"]).unwrap();
        assert_eq!(
            (code, out["mutated"]["rust"]["picks"][0]["outcome"].as_str()),
            (slimfit_core::EXIT_VIOLATION, Some("survived"))
        );
        // The author's test kills it: the tree and the tool's outcome change.
        let mut caught: Value = serde_json::from_str(&real).unwrap();
        for o in caught["outcomes"].as_array_mut().unwrap() {
            if o["scenario"]["Mutant"]["name"] == pick {
                o["summary"] = "CaughtMutant".into();
            }
        }
        std::fs::write(&outcomes, caught.to_string()).unwrap();
        std::fs::write(repo.join("src/minor.rs"), "// a minor is no adult\n").unwrap();
        let (out, code) = slimfit_args(repo, &["check", "--mutants", pick, "--why", "the age bound"]).unwrap();
        assert_eq!(
            (code, out["mutated"]["rust"]["picks"][0]["outcome"].as_str()),
            (slimfit_core::EXIT_OK, Some("killed")),
            "{out:#}"
        );
        let (out, _) = slimfit(repo, "record-mutants --picker p --author a").unwrap();
        let record: crate::landing::Record =
            serde_json::from_str(&std::fs::read_to_string(repo.join(out["record"].as_str().unwrap())).unwrap())
                .unwrap();
        let p = &record.picks["rust"][0];
        assert_eq!((p.outcome, p.first_outcome), (Some(MutantStatus::Killed), Some(MutantStatus::Survived)));
        // Written into its record, the first outcomes start afresh for the next change.
        assert!(!repo.join(crate::landing::FIRSTS).exists());
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "a, recorded"]);
        let (report, _) = slimfit(repo, "report --points 1").unwrap();
        let picker = &report["history"][0]["mutants_survival"]["picker"];
        let counted = ["survived", "first_survived", "first_unknown"].map(|k| picker[k].as_u64().unwrap());
        assert_eq!(counted, [0, 1, 0], "{picker:#}");
    }

    /// A change's only pick survives and simpler code deletes its code, so
    /// no pick is left to run: the record, of a run of none, keeps it `gone`
    /// by its first outcome, and `report` counts it. `--no-mutants` would
    /// lose it, and is refused, as is a record while its mutant is listed.
    #[test]
    fn a_sole_pick_whose_code_is_deleted_is_recorded_gone() {
        let (dir, mut cfg) = sample_repo();
        let repo = dir.path();
        // What the mutation tool lists, which deleting the pick's code changes.
        let tool_dir = tempfile::tempdir().unwrap();
        let list = tool_dir.path().join("list.json");
        let reports = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports");
        let real = std::fs::read_to_string(reports.join("mutants.list.json")).unwrap();
        std::fs::write(&list, &real).unwrap();
        let tool = cfg.suites[0].overrides.mutants_command.as_mut().unwrap();
        *tool = tool.replace(&format!("{}/mutants.list.json", reports.to_string_lossy()), &list.to_string_lossy());
        cfg.check.target = Some("target".into());
        std::fs::write(repo.join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        std::fs::write(repo.join(".gitignore"), ".slimfit/out\n").unwrap();
        slimfit(repo, "ratchet").unwrap();
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "adopt"]);
        git(repo, &["branch", "target"]);
        let p = repo.join("src/lib.rs");
        let original = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, original.clone() + "\npub fn a_one() -> u8 {\n    1\n}\n").unwrap();
        let pick = "src/lib.rs:12:5: replace is_adult -> bool with true";
        let (out, _) = slimfit_args(repo, &["check", "--mutants", pick, "--why", "the age bound"]).unwrap();
        assert_eq!(out["mutated"]["rust"]["picks"][0]["outcome"], "survived", "{out:#}");
        std::fs::write(&p, original + "\npub const ONE: u8 = 1;\n").unwrap();
        slimfit(repo, "check").unwrap();
        // Still listed: the pick is to run again, by the name the fix gives, which says when it need not.
        let f = faults(repo, "record-mutants --picker p --author a");
        assert!(
            f[0].fault.contains("no picks to record") && f[0].fix.contains(&format!("--mutants \"{pick}\"")),
            "{f:?}"
        );
        // Recording none instead answers it as left out, before anything is written.
        let none = ["record-mutants", "--no-mutants", "a constant", "--picker", "p", "--author", "a", "--dry-run"];
        let (out, _) = slimfit_args(repo, &none).unwrap();
        let left = json!([{ "suite": "rust", "name": pick, "first_outcome": "survived", "listed": [pick] }]);
        assert_eq!(out["left_out"], left, "{out:#}");
        let mut left: Vec<Value> = serde_json::from_str(&real).unwrap();
        left.retain(|m| m["name"] != pick);
        std::fs::write(&list, json!(left).to_string()).unwrap();
        let f = slimfit_args(repo, &none).unwrap_err();
        assert!(f[0].fix.contains("`slimfit record-mutants --picker <its id> --author <yours>`"), "{f:?}");
        let (out, _) = slimfit(repo, "record-mutants --picker p --author a").unwrap();
        assert_eq!(out["left_out"], json!([]), "{out:#}");
        let record = std::fs::read_to_string(repo.join(out["record"].as_str().unwrap())).unwrap();
        let record: Value = serde_json::from_str(&record).unwrap();
        let gone = json!([{ "name": pick, "why": "the age bound", "outcome": null, "first_outcome": "survived", "gone": true }]);
        assert_eq!((&record["picks"]["rust"], record.get("none")), (&gone, None), "{record:#}");
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-qm", "a, recorded"]);
        let (report, _) = slimfit(repo, "report --points 1").unwrap();
        let picker = &report["history"][0]["mutants_survival"]["picker"];
        assert_eq!((&picker["first_survived"], &picker["gone"]), (&json!(1), &json!(1)), "{picker:#}");
    }

    /// No task left of a kind, and nothing to ratchet, are answers: exit 0.
    #[test]
    fn nothing_to_do_is_an_answer() {
        let (dir, cfg) = sample_repo();
        std::fs::write(dir.path().join("slimfit.toml"), toml::to_string(&cfg).unwrap()).unwrap();
        let (first, code) = slimfit(dir.path(), "ratchet").unwrap();
        assert_eq!((first["changed"].as_bool(), code), (Some(true), 0));
        // No mutants ran, and none is said to be worth one: no record.
        assert_eq!(first["record"], Value::Null, "{first}");
        let (again, code) = slimfit(dir.path(), "ratchet").unwrap();
        assert_eq!((again["changed"].as_bool(), code), (Some(false), 0));
        assert!(again["next"].as_str().unwrap().starts_with("nothing to ratchet"));
        let (all, _) = slimfit(dir.path(), "next --all").unwrap();
        assert_eq!(all["counts"], serde_json::json!({ "slow-test": 1 }));
        assert!(all["notes"][0].as_str().unwrap().starts_with("mutants not measured"), "{all}");
        let (held, code) = slimfit(dir.path(), "check").unwrap();
        assert_eq!((held["next"].as_str(), code), (Some("slimfit next"), 0));
        let (none, code) = slimfit(dir.path(), "next --kind deepen").unwrap();
        assert_eq!((none["task"].clone(), code), (Value::Null, 0));
    }
}

/// The manual, which the binary crate writes, names the types' own keys.
#[cfg(test)]
mod manual_tests {
    use crate::{model, ratchet, tasks};

    /// The keys `value` is written with, in the order written.
    fn keys(value: &impl serde::Serialize) -> Vec<String> {
        let text = serde_json::to_string(value).unwrap();
        let object = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&text).unwrap();
        let mut keys: Vec<String> = object.keys().cloned().collect();
        keys.sort_by_key(|k| text.find(&format!("\"{k}\":")));
        keys
    }

    /// The names `text` writes in backticks, in order.
    fn named(text: &str) -> Vec<String> {
        text.split('`').skip(1).step_by(2).map(String::from).collect()
    }

    /// The line of `page` that starts with `prefix`.
    fn line<'a>(page: &'a str, prefix: &str) -> &'a str {
        page.lines().find(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("no line {prefix:?}"))
    }

    /// Every output key help names is one the code writes, and none is left
    /// out: help describes each key in words, so the list is checked here.
    #[test]
    fn help_names_every_output_key_in_order() {
        assert_eq!(named(model::METRICS_HELP), keys(&model::Metrics::default()));
        let violation = ratchet::Violation::example();
        assert_eq!(named(ratchet::VIOLATION_HELP), keys(&violation));
        let removed = [("rust".to_string(), vec!["t.rs:1: t".to_string()])];
        let held = crate::landing::Held {
            removed_tests: removed.clone().into(),
            mutants_held_at: Some("base".into()),
            no_record_needed: Some(crate::landing::NOTHING_TO_PICK),
            ..Default::default()
        };
        assert_eq!(named(crate::landing::HELD_HELP), keys(&held));
        let picked = crate::landing::Picked { added_lines: Some(1), ..Default::default() };
        assert_eq!(named(crate::landing::PICKED_HELP), keys(&picked));
        let records = crate::landing::Records { picked: vec![picked], ..Default::default() };
        assert_eq!(named(crate::landing::RECORDS_HELP), keys(&records));
        assert_eq!(named(crate::report::RATE_HELP), keys(&crate::report::Rate::default()));
        assert_eq!(
            named(crate::measure::sample::SAMPLE_HELP)[..4],
            keys(&crate::measure::sample::Sample::default())[..]
        );
        let candidate = model::Candidate { added: true, ..Default::default() };
        let entry = crate::listing::Entry { candidate: &candidate, removed: vec![0] };
        assert_eq!(named(crate::listing::ENTRY_HELP), keys(&entry));
        let function = crate::listing::Function { file: "", function: "", mutants: 1, added: 1, removed: vec![0] };
        assert_eq!(named(crate::listing::FUNCTION_HELP), keys(&function));
        assert_eq!(named(crate::listing::LEFT_OUT_HELP), keys(&crate::listing::LeftOut::default()));
        let pick = model::Pick::new("", "");
        assert_eq!(named(model::PICK_HELP)[..3], keys(&pick)[..]);
        let left_out = crate::landing::LeftOut {
            suite: String::new(),
            name: String::new(),
            first_outcome: model::MutantStatus::Survived,
            listed: vec![],
        };
        assert_eq!(named(crate::landing::LEFT_OUT_HELP), keys(&left_out));
        let check = slimfit::help().command_help(&["check"]).unwrap();
        assert!(check.contains(crate::listing::ENTRY_HELP) && check.contains(model::PICK_HELP), "{check}");
        let loosening = ratchet::Loosening {
            suite: String::new(),
            metric: ratchet::Bound::Failures,
            from: 0.0,
            to: 0.0,
            reason: String::new(),
        };
        assert_eq!(named(ratchet::LOOSENING_HELP), keys(&loosening));

        let help = slimfit::help();
        let next = help.command_help(&["next"]).unwrap();
        let task = line(&next, "A task has ");
        assert_eq!(named(&task[..task.find("Its `evidence`").unwrap()]), keys(&tasks::Task::example()));
        let config = help.topic_help("config").unwrap();
        let fields = |heading: &str| {
            let section = config.split("\n## ").find(|s| s.starts_with(heading)).unwrap();
            let rows = section.lines().filter(|l| l.starts_with("| `"));
            rows.map(|l| named(l)[0].clone()).collect::<Vec<_>>()
        };
        assert_eq!(fields("`[[suite]]`"), keys(&crate::preset::Preset::Rust.suite()));
        let set = || Some(String::new());
        let check = crate::config::CheckConfig {
            target: set(),
            mutants_target: set(),
            before_make: set(),
            before_remove: set(),
            ..Default::default()
        };
        assert_eq!(fields("`[check]`"), keys(&check));
        let check = help.command_help(&["check"]).unwrap();
        let improved = line(&check, "- `verdict`:");
        let improved = &improved[improved.find("`improved`").unwrap()..improved.find("; `new_suites`").unwrap()];
        let change =
            ratchet::Change { suite: String::new(), metric: ratchet::Bound::Failures, baseline: 0.0, current: 0.0 };
        assert_eq!(named(improved)[2..], keys(&change)[..]);
    }

    /// The reader has the binary and its help, nothing else: help names no
    /// design record and no file of slimfit's own repository (the presets'
    /// globs are of the reader's: Kotlin's sources are under `src/main`).
    #[test]
    fn the_manual_names_nothing_the_reader_cannot_open() {
        let manual = slimfit::help().manual().unwrap().replace(&crate::preset::table(), "");
        for unopenable in ["ADR", "docs/", "src/", "testdata/", ".rs`", ".md`"] {
            assert!(!manual.contains(unopenable), "the manual names {unopenable:?}");
        }
    }

    /// The config topic lists each preset with its own marker files and globs.
    #[test]
    fn the_config_topic_lists_each_presets_markers_and_globs() {
        let config = slimfit::help().topic_help("config").unwrap();
        assert_eq!(line(&config, "| `go`"), "| `go` | `go.mod` | `**/*.go` | `**/*_test.go`, `**/testdata/**` |");
        assert!(line(&config, "| `moonbit`").starts_with("| `moonbit` | `moon.mod`, `moon.mod.json` | `**/*.mbt` |"));
        assert!(line(&config, "| `xcode`").starts_with("| `xcode` | `project.yml`, `*.xcodeproj` | `**/*.swift` |"));
        assert!(line(&config, "Every preset's `excludes`").contains("`**/node_modules/**`"));
    }

    /// The manual names the command every task ends with, and the languages
    /// whose tool lists the mutants of a diff.
    #[test]
    fn the_manual_names_the_accept_command_and_the_diff_limited_languages() {
        let help = slimfit::help();
        let index = help.index().unwrap();
        assert!(index.contains("Run the task's accept command (`slimfit check`)"), "{index}");
        let scope = help.topic_help("mutants-scope").unwrap();
        assert!(
            scope.contains("(Rust, Go, Swift, Xcode, Python and MoonBit: the suite's `mutants_diff_flag`"),
            "{scope}"
        );
    }
}
