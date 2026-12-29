//! The change's mutants (ADR 0006-0008): what each suite's tool lists of
//! the change, the agent's picks among them, and the run of the picks
//! alone, each with the tests that ran its function. Measuring a suite
//! asks this module for one thing: run the suite's picks on its test run.

use super::place::Place;
use super::removed::Reached;
use super::{Resolver, Run, Scratch, quoted, tail, unreadable};
use crate::config::{Config, MutantTests, Suite};
use crate::fault::{self, Faults, fault};
use crate::formats;
use crate::git;
use crate::landing;
use crate::model::*;
use crate::preset::Preset;
use crate::workspace;
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The directory of a run's plan and shim, in its scratch directory.
pub(super) const SHIMS: &str = "shim";

/// How much mutation testing a measurement runs.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Mutants {
    #[default]
    None,
    /// The mutants of the change the agent picked, by the names the
    /// suite's tool lists them by, each with why (ADR 0008): the tool runs
    /// only those. There is no other: no run mutates the whole codebase
    /// (ADR 0006), nor every mutant of a change.
    Picks(Vec<Pick>),
}

impl Mutants {
    /// The picks `check --mutants <name>... --why <why>...` names, as many
    /// as the picker sized to the change (ADR 0008), each with its own
    /// one-line reason; none names `None`.
    pub fn of(names: Vec<String>, why: Vec<String>) -> Result<Mutants> {
        if names.len() != why.len() || why.iter().any(|w| w.trim().is_empty() || w.contains('\n')) {
            return Err(fault(
                format!("{} mutant(s) picked, with {} `--why`", names.len(), why.len()),
                "give each pick one `--why` of one line, in the order of the names",
            ));
        }
        if names.is_empty() {
            return Ok(Mutants::None);
        }
        Ok(Mutants::Picks(names.into_iter().zip(why).map(|(name, why)| Pick::new(name, why)).collect()))
    }
}

/// The names of the picks a measurement ran, in every suite.
pub(super) fn picked(m: &Measurement) -> BTreeSet<&str> {
    m.suites.iter().filter_map(|s| s.mutated.as_ref()).flat_map(|d| &d.picks).map(|p| p.name.as_str()).collect()
}

/// The notes on the mutants not `done` (`listed` by `check --mutants`,
/// `sampled` by `check --sample`): one per suite whose tool cannot list a
/// change's mutants and run them by name, which no command mutates, and one
/// per suite of `listed` with mutants no test can kill.
pub(super) fn left_out(cfg: &Config, listed: &BTreeMap<String, Listed>, done: &str) -> Vec<String> {
    let unnamed = (cfg.suites.iter().map(|s| s.resolve()).filter(|s| !s.mutates()))
        .map(|s| format!("mutants not {done} in suite {}: its mutation tool cannot run a mutant by name", s.name));
    let proofs = listed.iter().filter(|(_, l)| l.in_proofs > 0).map(|(suite, l)| {
        format!(
            "{} mutant(s) not {done} in suite {suite}: each is inside a proof clause, which only `moon prove` reads, \
             so no test can kill it",
            l.in_proofs
        )
    });
    unnamed.chain(proofs).collect()
}

/// The change's mutants in one suite: the source lines it adds and those
/// the tests it removes ran, and what its tool lists of them.
#[derive(Debug, Default)]
pub(super) struct Listed {
    pub(super) lines: landing::Lines,
    pub(super) candidates: Vec<Candidate>,
    /// How many more its tool lists inside MoonBit's proof clauses, which
    /// are no candidates: the compiler drops them, so no test can kill one.
    in_proofs: usize,
    climbing: Climbing,
}

/// The files the suite's tool names only by a path that climbs, each under
/// its own path, both relative to the suite's root: cargo-mutants names the
/// files of a crate with `[lib] path = "../src/core.rs"`, or of a module
/// with such a `#[path]`, `core/../src/a.rs`, and matches a diff's paths to
/// its own by their text. The tool is given its own path for a file, and
/// whatever it answers is read back to the file's.
#[derive(Debug, Default, PartialEq)]
struct Climbing(BTreeMap<String, String>);

impl Climbing {
    /// Those among the files `listed` names, one a line. A file it names
    /// twice, as two crates' own, is one file: its mutants are listed once.
    fn read(listed: &str) -> Self {
        let names: BTreeSet<&str> = listed.lines().filter(|n| !workspace::leaves(Path::new(n))).collect();
        let mut climbing = BTreeMap::new();
        for name in &names {
            let file = workspace::normal(name);
            if !names.contains(file.as_str()) {
                climbing.entry(file).or_insert(name.to_string());
            }
        }
        Self(climbing)
    }

    /// The tool's path for `file`.
    fn name<'a>(&'a self, file: &'a str) -> &'a str {
        self.0.get(file).map_or(file, String::as_str)
    }

    /// git's diff `patch`, each file it changes under the tool's path.
    fn rename(&self, patch: &str) -> String {
        let (mut out, mut header) = (String::new(), false);
        for line in patch.split_inclusive('\n') {
            // A hunk's lines begin with none of these.
            header = line.starts_with("diff --git ") || header && !line.starts_with("@@ ");
            let file = line.strip_prefix("+++ b/").filter(|_| header);
            match file.and_then(|f| self.0.get(f.trim_end())) {
                Some(name) => out.push_str(&format!("+++ b/{name}\n")),
                None => out.push_str(line),
            }
        }
        out
    }
}

/// The candidates the agent picks from: what `check --mutants` with no
/// names answers.
pub struct Candidates {
    /// Per suite whose tool can pick, those that run alone ([`Listed::alone`]).
    pub by_suite: BTreeMap<String, Vec<Candidate>>,
    /// The notes on those a test could kill that are left out all the same,
    /// as none of them runs alone: with any, no candidate is not no mutant.
    pub not_alone: Vec<String>,
    /// The notes on the others left out: no test can kill one, or no command
    /// runs one.
    pub left_out: Vec<String>,
}

/// The change's [`Candidates`]. Nothing builds.
pub fn candidates(repo: &Path, cfg: &Config, tree: &landing::Tree) -> Result<Candidates> {
    let scratch = Scratch::new(repo, false)?;
    let listed = listed(repo, cfg, tree, &scratch.0)?;
    let left_out = left_out(cfg, &listed, "listed");
    let (mut by_suite, mut not_alone) = (BTreeMap::new(), Vec::new());
    for (suite, l) in listed {
        let alone = l.alone();
        let n = l.candidates.len() - alone.len();
        if n > 0 {
            not_alone.push(format!(
                "{n} mutant(s) not listed in suite {suite}: none of them runs alone, each on a line of a field \
                 deletion it cannot run without"
            ));
        }
        by_suite.insert(suite, alone);
    }
    Ok(Candidates { by_suite, not_alone, left_out })
}

/// Takes the mutants inside a proof clause of MoonBit source, in the
/// suite's `root`, out of `candidates`, and says how many they were.
fn drop_in_proofs(root: &Path, candidates: &mut Vec<Candidate>) -> Result<usize> {
    let mut proofs = BTreeMap::new();
    for c in candidates.iter() {
        if !proofs.contains_key(&c.file) {
            let text = std::fs::read_to_string(root.join(&c.file))?;
            proofs.insert(c.file.clone(), crate::moonbit_source::proofs(&text));
        }
    }
    let all = candidates.len();
    candidates.retain(|c| {
        let at = (c.line, column(&c.name).unwrap_or_default());
        !proofs[&c.file].iter().any(|p| p.contains(&at))
    });
    Ok(all - candidates.len())
}

/// What each suite whose tool can pick lists of the change (ADR 0008): its
/// files that add a source line, as a diff the tool lists the mutants of,
/// and the lines the tests it removes ran. Refuses with no
/// branch to land on, rather than list more than the change.
pub(super) fn listed(
    repo: &Path,
    cfg: &Config,
    tree: &landing::Tree,
    scratch: &Path,
) -> Result<BTreeMap<String, Listed>> {
    let Some(l) = tree.landing(repo, &cfg.check)? else {
        return Err(fault(
            format!(
                "no branch to take the change from: slimfit.toml sets no [check] target and the repository has \
                 no {}, so `--mutants` would list more than the change",
                landing::DEFAULT_TARGET
            ),
            "set `target` under [check] in slimfit.toml to the branch changes land on (e.g. \"origin/main\"), \
             or `git remote set-head origin --auto`",
        ));
    };
    eprintln!("slimfit: the change is what HEAD adds since {} ({})", l.from, l.target);
    let mut reached = super::removed::reached(repo, cfg, tree, l)?;
    let mut out = BTreeMap::new();
    for (name, lines) in landing::required(cfg, tree, &l.added)? {
        let reached = reached.remove(&name).unwrap_or_default();
        let listed = list_suite(repo, &tree.suite(cfg, &name)?.suite, (&l.from, &l.to), lines, reached, scratch);
        out.insert(name.clone(), listed.map_err(|e| fault::within(&format!("suite {name}"), e))?);
    }
    Ok(out)
}

/// What one suite's tool lists of `lines`, those a diff `from` → `to` adds
/// in it, and of those `reached`, that tests the diff removes ran: nothing,
/// and the tool not run, when there are none. The tool is given the diff,
/// or, with lines it does not add, a diff that adds each line listed.
pub(super) fn list_suite(
    repo: &Path,
    suite: &Suite,
    (from, to): (&str, &str),
    mut lines: landing::Lines,
    reached: Reached,
    scratch: &Path,
) -> Result<Listed> {
    let name = &suite.name;
    let run = Run::new(repo, suite, scratch.join(name));
    if lines.is_empty() && reached.lines.is_empty() {
        return Ok(Listed::default());
    }
    std::fs::create_dir_all(&run.out)?;
    let failed = |log: &Path| {
        fault(
            format!("its mutation tool listed no mutants of the change; the command's log ends:\n{}", tail(log)),
            format!("fix the command's failure in its log {}", log.display()),
        )
    };
    let mut climbing = Climbing::default();
    if suite.preset == Preset::Rust {
        let files = run.out.join("mutants.files.txt");
        let command = format!("{} --list-files > {}", suite.mutants_command, quoted(&files.to_string_lossy()));
        let (log, ok) = run.shell(&command, "mutants-files", &[])?;
        if !ok {
            return Err(failed(&log));
        }
        climbing = Climbing::read(&std::fs::read_to_string(&files)?);
    }
    let added = lines.clone();
    let patch = if reached.lines.is_empty() {
        let files: Vec<String> = lines.keys().cloned().collect();
        climbing.rename(&git::diff(repo, from, to, &suite.root, &files)?)
    } else {
        for (f, ls) in &reached.lines {
            lines.entry(f.clone()).or_default().extend(ls.clone());
        }
        let prefix = run.suite.prefix();
        let name = |f| climbing.name(str::strip_prefix(f, &prefix).unwrap_or(f));
        let at = lines.iter().map(|(f, ls)| (name(f), ls.keys().copied().collect()));
        adding(&run.root, at)?
    };
    let (diff, list) = (run.out.join("change.diff"), run.out.join("mutants.list.json"));
    std::fs::write(&diff, &patch)?;
    let command = format!(
        "{} {} {} --list --json > {}",
        suite.mutants_command,
        suite.mutants_diff_flag,
        quoted(&diff.to_string_lossy()),
        quoted(&list.to_string_lossy())
    );
    let (log, ok) = run.shell(&command, "mutants-list", &[])?;
    let listing = std::fs::read_to_string(&list).unwrap_or_default();
    // A diff that holds none of its mutants: cargo-mutants says "No mutants
    // to filter", prints nothing and exits 0. That is the empty listing.
    let read = match listing.trim() {
        "" => Some(Vec::new()),
        l => formats::read_mutants_list(l).ok(),
    }
    .filter(|_| ok);
    let Some(mut candidates) = read else {
        return Err(failed(&log));
    };
    let in_proofs = if suite.preset == Preset::Moonbit { drop_in_proofs(&run.root, &mut candidates)? } else { 0 };
    for c in &mut candidates {
        c.file = suite.mutated_file(&c.file);
        let span = c.line..=c.end.max(c.line);
        c.added = added.get(&c.file).is_some_and(|ls| ls.range(span.clone()).next().is_some());
        c.removed_tests = reached.tests(&c.file, span);
    }
    Ok(Listed { lines, candidates, in_proofs, climbing })
}

/// The change's picks, per suite: each suite's share, taken as it is measured.
pub(super) struct Change(BTreeMap<String, Picked>);

impl Change {
    /// The change's mutants listed by each suite's tool, and the picks among
    /// them; refuses, before anything runs, a name no suite lists, a pick
    /// named twice, and one that cannot run without a field deletion not
    /// picked.
    pub(super) fn pick(
        repo: &Path,
        cfg: &Config,
        tree: &landing::Tree,
        scratch: &Path,
        picks: &[Pick],
    ) -> Result<Self> {
        choose(listed(repo, cfg, tree, scratch)?, picks).map(Self)
    }

    /// The picks of suite `name`: none when it adds no source line, or its
    /// tool cannot pick.
    pub(super) fn take(&mut self, name: &str) -> Picked {
        self.0.remove(name).unwrap_or_default()
    }
}

/// One suite's picks, and what its tool listed of the change.
#[derive(Debug, Default)]
pub(super) struct Picked {
    listed: Listed,
    picks: Vec<Pick>,
}

/// The picks, each in the suite whose tool lists it; refuses a name no
/// suite lists, and a pick named twice.
fn choose(listed: BTreeMap<String, Listed>, picks: &[Pick]) -> Result<BTreeMap<String, Picked>> {
    let mut out: BTreeMap<String, Picked> =
        listed.into_iter().map(|(s, listed)| (s, Picked { listed, picks: Vec::new() })).collect();
    let mut faults = Vec::new();
    for (i, p) in picks.iter().enumerate() {
        let suite = out.values_mut().find(|s| s.listed.candidates.iter().any(|c| c.name == p.name));
        match suite {
            _ if picks[..i].iter().any(|q| q.name == p.name) => faults.push(crate::fault::Fault {
                fault: format!("`{}` is picked twice", p.name),
                fix: "name each pick once".into(),
            }),
            Some(s) => s.picks.push(p.clone()),
            None => faults.push(crate::fault::Fault {
                fault: format!("no mutant of the change is named `{}`", p.name),
                fix: "pick from what `slimfit check --mutants` lists now: a name holds its line and column, so an \
                      edit above it renames it"
                    .into(),
            }),
        }
    }
    for s in out.values() {
        faults.extend(run_lines(&s.listed, &s.picks).err().into_iter().flatten());
    }
    if !faults.is_empty() {
        return Err(Faults(faults).into());
    }
    Ok(out)
}

impl Picked {
    /// Runs the picks on `tested`, this tree's test run of `suite` (which
    /// tests each mutant runs is chosen from it), and records in it the
    /// mutants the run reports and each pick's outcome.
    pub(super) fn run(&self, run: &Run, resolver: &Resolver, tested: &mut SuiteMeasurement) -> Result<()> {
        mutate_picks(run, resolver, &self.listed, &self.picks, tested, None)?.record(tested);
        Ok(())
    }
}

/// A sample's stop: its picks are its draw, `ranks` their ranks in it, and
/// once `viable` of those drawn before a pick have built (`known`: in an
/// earlier run), it is not built (see [`crate::select::Budget`]).
pub(super) struct Stop {
    pub(super) viable: usize,
    pub(super) ranks: Vec<usize>,
    pub(super) known: Vec<usize>,
}

/// Whether a run of `suite` on `tested` can [`Stop`]: its mutants run
/// through the shim (the Rust preset's cargo-mutants).
pub(super) fn stops(run: &Run, tested: &SuiteMeasurement) -> bool {
    let suite = run.suite;
    suite.mutants_tests == MutantTests::Reached
        && suite.preset == Preset::Rust
        && tested.reach.is_some()
        && run.path().is_ok_and(|p| crate::select::real_tool(crate::select::SHIM, &p, &run.out.join(SHIMS)).is_some())
}

/// Runs the suite's picked mutants of the change, and reads each pick's
/// outcome. `tested` is this tree's test run: which tests each mutant runs
/// is chosen from it.
pub(super) fn mutate_picks(
    run: &Run,
    resolver: &Resolver,
    listed: &Listed,
    picks: &[Pick],
    tested: &SuiteMeasurement,
    stop: Option<&Stop>,
) -> Result<Mutation> {
    // A suite none of whose mutants is picked runs none: no `-F` would run them all.
    if picks.is_empty() {
        return Ok(Mutation { mutants: Vec::new(), mutated: Mutated::default() });
    }
    let suite = run.suite;
    let diff = run.out.join("change.diff");
    std::fs::write(&diff, run_diff(&run.root, &run.suite.prefix(), listed, picks)?)?;
    eprintln!("slimfit: {}: running the {} picked mutant(s) of the change", suite.name, picks.len());
    let mut command =
        format!("{} {} {}", suite.mutants_command, suite.mutants_diff_flag, quoted(&diff.to_string_lossy()));
    for p in picks {
        command.push_str(&format!(" {} {}", suite.mutants_pick_flag, quoted(&anchored(&p.name))));
    }
    let prefix = run.suite.prefix();
    let files: BTreeSet<&str> = listed.candidates.iter().map(|c| c.file.as_str()).collect();
    let files = files.into_iter().map(|f| f.strip_prefix(&prefix).unwrap_or(f).to_string()).collect();
    let mut env = selecting(run, tested, &command, files, picks, stop)?;
    env.push((crate::tools::SUITE_SECONDS_ENV.into(), tested.command_seconds.to_string().into()));
    let reported = mutate(run, resolver, &command, &env)?;
    // A pick is the mutant the run reports at its place, its column too where
    // the report gives one, as its name describes it.
    let ran = |name: &str| {
        let c = listed.candidates.iter().find(|c| c.name == name)?;
        let described = name.splitn(4, ':').nth(3).map(str::trim)?;
        let at = |m: &&Mutant| m.file == c.file && m.line == c.line && m.column.is_none_or(|n| Some(n) == column(name));
        reported.iter().filter(at).find(|m| m.description == described)
    };
    let mutants: Vec<Mutant> = picks.iter().filter_map(|p| ran(&p.name)).cloned().collect();
    let picks = picks
        .iter()
        .map(|p| match ran(&p.name) {
            Some(m) => Pick { outcome: Some(m.status), killed_by: m.killed_by.clone(), ..p.clone() },
            None => p.clone(),
        })
        .collect();
    let failing_unmutated = crate::select::failing_unmutated(&run.out.join(SHIMS));
    for t in &failing_unmutated {
        eprintln!("slimfit: {}: fails where the mutants run with no mutant, so it killed none: {t}", suite.name);
    }
    // As the shim found them, or as the tool's report names them.
    let failed_once = mutants.iter().flat_map(|m| m.failed_once.iter().cloned());
    let failed_once: BTreeSet<_> = failed_once.chain(crate::select::failed_once(&run.out.join(SHIMS))).collect();
    let failed_once = Vec::from_iter(failed_once);
    for t in &failed_once {
        eprintln!("slimfit: {}: failed once on a mutant and passed when run again, so it killed none: {t}", suite.name);
    }
    Ok(Mutation {
        mutated: Mutated { picks, change: MutantCounts::of(&mutants), failing_unmutated, failed_once },
        mutants,
    })
}

/// The diff a run of `picks` is limited to: one line of each, chosen so
/// that no field deletion not picked touches it, a line the change adds
/// where there is one. cargo-mutants 27 runs every field deletion on its
/// diff's lines whatever its name filter says (it never asks the filter of
/// them), so the change's whole diff would run them all. Refuses a pick
/// every line of which a field deletion not picked touches.
pub(super) fn run_diff(root: &Path, prefix: &str, listed: &Listed, picks: &[Pick]) -> Result<String> {
    let lines = run_lines(listed, picks).map_err(Faults)?;
    let name = |file| listed.climbing.name(str::strip_prefix(file, prefix).unwrap_or(file));
    adding(root, lines.into_iter().map(|(file, at)| (name(file), at)))
}

/// A diff that adds, in each file (relative to `root`), the lines `at`, as
/// they read now: what the tool is limited to when the lines are not the
/// ones a real diff adds.
fn adding<'a>(root: &Path, files: impl IntoIterator<Item = (&'a str, BTreeSet<u32>)>) -> Result<String> {
    let mut diff = String::new();
    for (file, at) in files {
        let text = std::fs::read_to_string(root.join(file))?;
        let text: Vec<&str> = text.lines().collect();
        diff.push_str(&format!("--- a/{file}\n+++ b/{file}\n"));
        for (k, l) in at.into_iter().enumerate() {
            let line = text.get(l as usize - 1).copied().unwrap_or_default();
            diff.push_str(&format!("@@ -{},0 +{l},1 @@\n+{line}\n", l as usize - 1 - k));
        }
    }
    Ok(diff)
}

/// The lines of [`run_diff`], per file; or a fault per pick that cannot run alone.
fn run_lines<'a>(
    listed: &'a Listed,
    picks: &[Pick],
) -> Result<BTreeMap<&'a str, BTreeSet<u32>>, Vec<crate::fault::Fault>> {
    let picked: BTreeSet<&str> = picks.iter().map(|p| p.name.as_str()).collect();
    let mut lines: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    let mut faults = Vec::new();
    for p in picks {
        let Some(c) = listed.candidates.iter().find(|c| c.name == p.name) else { continue };
        match line_alone(listed, c, &picked) {
            Ok(l) => {
                lines.entry(c.file.as_str()).or_default().insert(l);
            }
            Err(held) => faults.push(crate::fault::Fault {
                fault: format!(
                    "`{}` cannot run alone: cargo-mutants runs every field deletion on the lines it is given, \
                     whatever its name filter says, and on each of its lines is one not picked: {}",
                    c.name,
                    held.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
                ),
                fix: "pick those field deletions too, or another mutant".into(),
            }),
        }
    }
    if faults.is_empty() { Ok(lines) } else { Err(faults) }
}

/// A line of `c` no field deletion outside `picked` touches, one the
/// change adds where there is one; or the field deletions that hold every
/// line of it.
fn line_alone<'a>(listed: &'a Listed, c: &Candidate, picked: &BTreeSet<&str>) -> Result<u32, Vec<&'a str>> {
    let holding = |l: u32| {
        listed.candidates.iter().filter(move |o| {
            o.field && o.file == c.file && o.line <= l && l <= o.end.max(o.line) && !picked.contains(o.name.as_str())
        })
    };
    let span = c.line..=c.end.max(c.line);
    let free: Vec<u32> = span.clone().filter(|l| holding(*l).next().is_none()).collect();
    let added = |l: &&u32| listed.lines.get(&c.file).is_some_and(|a| a.contains_key(l));
    if let Some(l) = free.iter().find(added).or(free.first()) {
        return Ok(*l);
    }
    let held: BTreeSet<&str> = span.flat_map(|l| holding(l).map(|o| o.name.as_str())).collect();
    Err(held.into_iter().collect())
}

impl Listed {
    /// The candidates that run picked alone, none of them refused for a
    /// field deletion beside it: what the picker is given, and what a sample
    /// draws from. One left out runs only picked with the field deletions on
    /// its lines, which the listing leaves out too when they share a line.
    pub(super) fn alone(&self) -> Vec<Candidate> {
        let alone = |c: &&Candidate| line_alone(self, c, &BTreeSet::from([c.name.as_str()])).is_ok();
        self.candidates.iter().filter(alone).cloned().collect()
    }
}

/// `name` as a regular expression that matches it alone.
fn anchored(name: &str) -> String {
    let mut re = String::from("^");
    for c in name.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            re.push('\\');
        }
        re.push(c);
    }
    re + "$"
}

/// The environment in which the tool's `command` runs each mutant's tests
/// only (ADR 0007): the plan, from the mutants it lists and the tests that
/// ran each function, and first on PATH the preset's shim, which alone tells
/// a test that fails with no mutant. cargo-mutants' shim chooses the tests;
/// Go's mutator reads the plan itself. Every test runs when the suite says
/// so, the test run recorded no reach, or the mutants cannot be listed;
/// stderr says which. The shim still stands then. With no real tool for it
/// to stand before, or a preset with neither, the environment is empty.
fn selecting(
    run: &Run,
    tested: &SuiteMeasurement,
    command: &str,
    files: Vec<String>,
    picks: &[Pick],
    stop: Option<&Stop>,
) -> Result<Vec<(String, std::ffi::OsString)>> {
    let suite = run.suite;
    // One directory per run: the plan, the shim, and what it writes.
    let shims = run.out.join(SHIMS);
    let _ = std::fs::remove_dir_all(&shims);
    let shim = match suite.preset {
        Preset::Rust => Some((crate::select::SHIM, crate::select::NEXTEST_ENV)),
        Preset::Moonbit => Some((crate::select::moon::SHIM, crate::select::moon::MOON_ENV)),
        Preset::Go => Some((crate::select::go::SHIM, crate::select::go::GO_ENV)),
        // Its driver chooses its tests, if any are left out.
        _ if suite.mutants_tests == MutantTests::All => return Ok(Vec::new()),
        _ => None,
    };
    let path = run.path()?;
    let real = shim.and_then(|(shim, _)| crate::select::real_tool(shim, &path, &shims));
    if let (Some((shim, _)), None) = (shim, &real) {
        // With no moon or go, its driver says so.
        if suite.preset == Preset::Rust {
            every::<()>(suite, &format!("no {shim} on PATH or in cargo's bin directory"));
        }
        return Ok(Vec::new());
    }
    let (mut plan, listed) = match planned(run, tested, command)? {
        Some(p) => p,
        None if shim.is_none() => return Ok(Vec::new()),
        None => {
            let reach = tested.reach.clone().unwrap_or_default();
            (crate::select::plan(&run.root, "[]", |f| f.into(), &reach, &tested.tests)?, "[]".into())
        }
    };
    plan.files = files;
    let rank = |name: &str| picks.iter().position(|p| p.name == name);
    if let Some(s) = stop {
        let mutants = crate::select::drawn(&listed, |n| Some(s.ranks[rank(n)?]))?;
        plan.budget = Some(crate::select::Budget { viable: s.viable, known: s.known.clone(), mutants });
    }
    std::fs::create_dir_all(&shims)?;
    let plan_path = shims.join("plan.json");
    std::fs::write(&plan_path, serde_json::to_string_pretty(&plan)?)?;
    let memory = suite.mutants_memory.to_string();
    let mut env = vec![
        (crate::select::PLAN_ENV.into(), plan_path.into()),
        (crate::select::memory::MEMORY_ENV.into(), memory.into()),
    ];
    if let (Some((shim, real_env)), Some(real)) = (shim, real) {
        #[cfg(windows)]
        std::fs::copy(std::env::current_exe()?, shims.join(format!("{shim}.exe")))?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(std::env::current_exe()?, shims.join(shim))?;
        if suite.preset == Preset::Rust {
            crate::select::own_wrapper(&shims, std::env::var_os("RUSTC_WRAPPER"))?;
        }
        let path = std::env::join_paths(std::iter::once(shims).chain(path))?;
        env.extend([("PATH".into(), path), (real_env.into(), real.into())]);
    }
    Ok(env)
}

/// The plan of which tests each of `command`'s mutants runs, and their
/// listing it was made from; none when every one runs every test.
fn planned(run: &Run, tested: &SuiteMeasurement, command: &str) -> Result<Option<(crate::select::Plan, String)>> {
    let suite = run.suite;
    if suite.mutants_tests == MutantTests::All {
        return Ok(every(suite, "its mutants_tests is \"all\""));
    }
    let Some(reach) = &tested.reach else { return Ok(every(suite, "the test run recorded no test's functions")) };
    let list = run.out.join("mutants.list.json");
    let listing = format!("{command} --list --json > {}", quoted(&list.to_string_lossy()));
    let (log, ok) = run.shell(&listing, "mutants-list", &[])?;
    let listed = std::fs::read_to_string(&list).unwrap_or_default();
    let prefix = run.suite.prefix();
    let plan = match crate::select::plan(&run.root, &listed, |f| format!("{prefix}{f}"), reach, &tested.tests) {
        Ok(p) if ok => p,
        _ => return Ok(every(suite, &format!("its mutation tool listed no mutants (log {})", log.display()))),
    };
    let unknown = plan.functions.iter().filter(|f| f.tests.is_none()).count();
    eprintln!(
        "slimfit: {}: each mutant runs only the tests that ran its function ({} function(s), {unknown} of them \
         run by tests unknown)",
        suite.name,
        plan.functions.len()
    );
    Ok(Some((plan, listed)))
}

/// Says why every mutant of `suite` runs every test: no plan.
fn every<T>(suite: &Suite, why: &str) -> Option<T> {
    eprintln!("slimfit: {}: {why}: every mutant runs every test", suite.name);
    None
}

/// One run of the mutation tool, its paths resolved to the suite's files.
/// A run limited to a change may have no mutant to test, and a tool may
/// then write no report: a clean exit then reads as none. A run whose tool
/// could not load the workspace fails with what cargo said.
fn mutate(run: &Run, resolver: &Resolver, command: &str, env: &[(String, std::ffi::OsString)]) -> Result<Vec<Mutant>> {
    let suite = run.suite;
    run.clear(&suite.mutants_report)?;
    let place = Place::of(run)?;
    let run = &place.run;
    let (log, ok) = place.shell(command, env)?;
    let reports = match run.texts("mutants_report", &suite.mutants_report, &log) {
        Err(_) if ok => vec![],
        r => r?,
    };
    // Where the report is: a mutant's log is named relative to it.
    let at = run.paths(&suite.mutants_report)?.pop().and_then(|p| Some(p.parent()?.to_path_buf())).unwrap_or_default();
    let mut mutants = formats::read_mutants(suite.mutants_report.format, &reports).map_err(|e| match e
        .downcast::<formats::Unloaded>()
    {
        Ok(u) => unloaded(&u.name, &at.join(&u.log)),
        Err(e) => unreadable("mutants_report", suite.mutants_report.format, e),
    })?;
    if let Some(why) = crate::select::barred(&run.out.join(SHIMS)) {
        return Err(barred(&why, &at.join("log")));
    }
    for m in &mut mutants {
        m.file = resolver.resolve(&m.file).unwrap_or_else(|| m.file.clone());
        // cargo-mutants names no test: the shim does, in the mutant's log.
        if let Some(log) = m.log.take() {
            m.killed_by = crate::select::killed_by(&std::fs::read_to_string(at.join(log)).unwrap_or_default());
        }
    }
    Ok(mutants)
}

/// The fault of a run whose tool could not load the workspace when it
/// came to build mutant `name`, `log` that mutant's log: no mutant was
/// tested, whatever the report counts unviable.
fn unloaded(name: &str, log: &Path) -> anyhow::Error {
    let text = std::fs::read_to_string(log).unwrap_or_default();
    let said: Vec<&str> = text.lines().filter(|l| l.starts_with("error")).collect();
    let said = if said.is_empty() { tail(log) } else { said.join("\n") };
    fault(
        format!("cargo could not load the workspace to build `{name}`, so no mutant was tested: {said}"),
        format!(
            "make the suite's workspace load (`cargo metadata` in its root) as cargo-mutants' copy of it does; the \
             mutant's log is {}",
            log.display()
        ),
    )
}

/// The fault of a run where `why` let no test run even with no mutant,
/// `logs` its mutants' logs: what the report counts missed was not tested.
fn barred(why: &str, logs: &Path) -> anyhow::Error {
    fault(
        format!("{why} where the mutants run, with no mutant too, before any test ran: no mutant was tested"),
        format!(
            "fix that, not the mutant, then run the mutants again: the logs in {} show why it failed, and \
             `slimfit help mutants-scope` how that run differs from the test run",
            logs.display()
        ),
    )
}

/// A mutation run's mutants, and what it covered.
pub(crate) struct Mutation {
    mutants: Vec<Mutant>,
    pub(super) mutated: Mutated,
}

impl Mutation {
    /// Records the run in `s`, the suite's measurement, over what it held.
    pub(super) fn record(self, s: &mut SuiteMeasurement) {
        (s.mutants, s.mutated) = (self.mutants, Some(self.mutated));
    }
}

/// Mutants read from reports alone, none of them in a change.
#[cfg(test)]
impl From<Vec<Mutant>> for Mutation {
    fn from(mutants: Vec<Mutant>) -> Self {
        Self { mutants, mutated: Mutated::default() }
    }
}

#[cfg(test)]
mod t {
    use super::*;

    /// Picks have no cap: as many as the picker sized to the change, each
    /// with its own why.
    #[test]
    fn picks_are_as_many_as_named_each_with_its_why() {
        let names: Vec<String> = (0..12).map(|i| format!("n{i}")).collect();
        let Mutants::Picks(p) = Mutants::of(names.clone(), vec!["w".into(); 12]).unwrap() else { panic!() };
        assert_eq!(p.iter().map(|p| &p.name).collect::<Vec<_>>(), names.iter().collect::<Vec<_>>());
        assert!(Mutants::of(names, vec!["w".into(); 11]).is_err());
        assert_eq!(Mutants::of(vec![], vec![]).unwrap(), Mutants::None);
    }

    /// The tool is given its own path for a file it names only by one that
    /// climbs; a file it also names plainly keeps that path, and one outside
    /// the root is no file of the suite's. Only a diff's headers are renamed.
    #[test]
    fn a_diff_names_each_file_as_the_tool_does() {
        let c = Climbing::read("a/core/../src/w.rs\na/more/../src/w.rs\nb/../b/l.rs\nb/l.rs\nc/../../d/l.rs\n");
        assert_eq!(c.0, [("a/src/w.rs".to_string(), "a/core/../src/w.rs".to_string())].into());
        let patch = |name: &str| {
            format!(
                "diff --git a/a/src/w.rs b/a/src/w.rs\n--- a/a/src/w.rs\n+++ b/{name}\n@@ -0,0 +1 @@\n\
                 +++ b/a/src/w.rs\ndiff --git a/b/l.rs b/b/l.rs\n--- a/b/l.rs\n+++ b/b/l.rs\n@@ -0,0 +1 @@\n+x\n"
            )
        };
        assert_eq!(c.rename(&patch("a/src/w.rs")), patch("a/core/../src/w.rs"));
    }

    /// A listing its tool failed on plans nothing, whatever it printed:
    /// every mutant then runs every test.
    #[test]
    fn a_failed_listing_chooses_no_tests() {
        let d = tempfile::tempdir().unwrap();
        let (suite, list) = (
            Preset::Rust.suite(),
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust/reports/mutants.list.json"),
        );
        let run = Run::new(d.path(), &suite, d.path().to_path_buf());
        let tested = SuiteMeasurement { reach: Some(Reach::default()), ..Default::default() };
        let exits = |code: i32| {
            planned(&run, &tested, &format!("f() {{ cat '{}'; return {code}; }}; f", list.display())).unwrap()
        };
        assert_eq!(exits(0).unwrap().0.functions.len(), 5);
        assert!(exits(1).is_none());
    }

    /// A run whose tool could not load the workspace fails with what cargo
    /// said: the `error` lines of the mutant's log, found beside the report,
    /// or with none of those, how that log ends.
    #[test]
    fn a_workspace_that_does_not_load_fails_the_run_as_cargo_said_it() {
        let d = tempfile::tempdir().unwrap();
        let suite = Preset::Rust.suite();
        let run = Run::new(d.path(), &suite, d.path().to_path_buf());
        let report = r#"{"outcomes":[{"scenario":{"Mutant":{"name":"m"}},"summary":"Unviable","log_path":"log/m.log",
            "phase_results":[{"phase":"Build","process_status":{"Failure":102}}]}]}"#;
        let said = |log: &str| {
            crate::workspace::t::write(d.path(), &[("report", report), ("mutants.out/log/m.log", log)]);
            let command = format!("cp report {}", crate::tools::CARGO_MUTANTS_OUTCOMES);
            let resolver = Resolver::new(d.path(), &Default::default());
            crate::fault::of(mutate(&run, &resolver, &command, &[]).unwrap_err()).remove(0)
        };
        let f = said("*** cargo nextest\nerror: no `../x`\n  Caused by: y\nerror: command failed\n");
        let fault = "cargo could not load the workspace to build `m`, so no mutant was tested: ";
        assert_eq!(f.fault, format!("{fault}error: no `../x`\nerror: command failed"));
        assert!(f.fix.ends_with(&d.path().join("mutants.out/log/m.log").display().to_string()), "{}", f.fix);
        assert_eq!(said("*** cargo nextest\nkilled\n").fault, format!("{fault}*** cargo nextest\nkilled"));
    }

    /// The real list of a crate whose struct literals cargo-mutants lists
    /// field deletions of (`testdata/rust-fields`), the whole file a change.
    fn fields() -> (std::path::PathBuf, Listed) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/rust-fields");
        let list = std::fs::read_to_string(root.join("reports/mutants.list.json")).unwrap();
        let text = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
        let added = text.lines().enumerate().map(|(i, l)| (i as u32 + 1, l.to_string())).collect();
        let listed = Listed {
            lines: [("src/lib.rs".into(), added)].into(),
            candidates: formats::read_mutants_list(&list).unwrap(),
            ..Listed::default()
        };
        (root, listed)
    }

    fn picks(names: &[&str]) -> Vec<Pick> {
        names.iter().map(|n| Pick::new(*n, "")).collect()
    }

    const CORNER: &str = "src/lib.rs:13:5: replace corner -> Point with Default::default()";
    const X: &str = "src/lib.rs:14:9: delete field x from struct Point expression in corner";
    const Y: &str = "src/lib.rs:15:9: delete field y from struct Point expression in corner";
    const TIMES: &str = "src/lib.rs:14:14: replace * with + in corner";

    /// cargo-mutants runs every field deletion on the lines it is given, so
    /// a run is given one line of each pick that no field deletion not
    /// picked touches: `corner`'s body is 13-17, and 13 is free; a pick on
    /// a field deletion's line runs only with it picked too, else is refused
    /// naming it. A mutant no line of which is free of another's field
    /// deletion is not drawn: `shifted` sets two fields on one line, so
    /// neither field deletion runs without the other, and neither is listed,
    /// nor what else is on that line; every candidate listed runs alone.
    #[test]
    fn a_run_holds_no_field_deletion_not_picked() {
        let (root, listed) = fields();
        let hunks = |names: &[&str]| -> Vec<String> {
            let diff = run_diff(&root, "", &listed, &picks(names)).unwrap();
            diff.lines().filter(|l| l.starts_with('@')).map(String::from).collect()
        };
        assert_eq!(hunks(&[CORNER, Y]), ["@@ -12,0 +13,1 @@", "@@ -13,0 +15,1 @@"]);
        assert_eq!(hunks(&[TIMES, X]), ["@@ -13,0 +14,1 @@"]);
        let refused = crate::fault::of(run_diff(&root, "", &listed, &picks(&[TIMES])).unwrap_err());
        assert!(refused[0].fault.starts_with(&format!("`{TIMES}` cannot run alone")), "{refused:?}");
        assert!(refused[0].fault.ends_with(&format!(": `{X}`")) && refused.len() == 1, "{refused:?}");
        let alone = listed.alone();
        let shifted = listed.candidates.iter().filter(|c| c.field && c.line == 9).count();
        assert_eq!(shifted, 2, "`shifted`'s two field deletions on line 9");
        assert!(alone.iter().all(|c| c.function != "shifted"), "{alone:?}");
        for c in &alone {
            run_diff(&root, "", &listed, &picks(&[&c.name])).unwrap_or_else(|e| panic!("{} alone: {e:#}", c.name));
        }
        assert_eq!(alone.into_iter().map(|c| c.name).collect::<Vec<_>>(), [CORNER, X, Y]);
    }
}
