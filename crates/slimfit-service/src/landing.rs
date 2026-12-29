//! The landing: the source lines a branch adds to the branch it lands on,
//! and whether it adds a record of the mutants picked for it (ADR 0008).
//! Each record is a file of its own in `.slimfit/mutants/`, named by its
//! contents, so two branches never write the same one.

use crate::config::{CheckConfig, Config, Suite};
use crate::fault::fault;
use crate::git;
use crate::loc::{Classifier, FileLines, Kind, Totals};
use crate::measure::{Candidates, Resolver};
use crate::model::{Measurement, MutantStatus, Pick};
use crate::test_shape::fnv;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::Path;

pub mod removed;

/// Where the records of picked mutants are kept, one file each.
pub const DIR: &str = ".slimfit/mutants";

/// The branch a change lands on when `slimfit.toml` names none.
pub const DEFAULT_TARGET: &str = "origin/HEAD";

/// Strip this retired override from suite commands that may run an older slimfit.
pub const MERGED_ONTO: &str = "FACTORIUM_MERGED_ONTO";

/// The target branch and its merge base with HEAD, if available.
pub fn fork(repo: &Path, check: &CheckConfig) -> Option<(String, String)> {
    let target = check.target.as_deref().unwrap_or(DEFAULT_TARGET);
    git::merge_base(repo, target).map(|from| (target.to_string(), from))
}

/// Lines by file (repository relative): number → text.
pub type Lines = BTreeMap<String, BTreeMap<u32, String>>;

/// A record of one change's mutants: the picks a ratcheted run ran, each
/// with why and its outcome, per suite; or, with none picked, why none was
/// worth a mutant. Either way, who picked and who made the change, as the
/// caller names them: the gate holds only that they differ.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Record {
    /// The working tree the record was made of (`git::Worktree::key`: its
    /// commit, `+` and a hash): two branches' records differ, and so do
    /// their names.
    #[serde(default)]
    pub tree: String,
    /// The agent that picked: an opaque id its caller gives (a session id,
    /// with harness and model). Empty in records from before one was named.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub picker: String,
    /// The agent that made the change, named as `picker` is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub picks: BTreeMap<String, Vec<Pick>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none: Option<String>,
    /// Per suite, the tests the change removes (`file:line: name`, where it
    /// starts): the picks are over the lines they ran too.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub removed_tests: BTreeMap<String, Vec<String>>,
    /// The source lines the change adds whose mutants can be picked: what
    /// `slimfit report` sets its picks against. Absent in records from
    /// before it was kept, or written with no branch to land on. Not
    /// `lines`: per-line records from before picks used that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_lines: Option<usize>,
}

impl Record {
    /// Whether it names a picker other than the change's author: what the
    /// gate holds of a record, compared as given, never judged.
    pub fn picked_by_another(&self) -> bool {
        by_another(&self.picker, &self.author)
    }

    /// Whether a record file's `text` counts for the gate: it reads as a
    /// record that names a picker other than its author. One that does not
    /// read is not refused, it just does not count.
    pub fn counts(text: &str) -> bool {
        serde_json::from_str::<Record>(text).is_ok_and(|r| r.picked_by_another())
    }

    /// Whether a record file's `text` may be of the range whose oldest
    /// landing is `first`: the commit of its tree holds that landing. One
    /// that names no commit `repo` has is taken for the range's.
    fn of_range(repo: &Path, text: &str, first: &str) -> bool {
        let tree = serde_json::from_str::<Record>(text).unwrap_or_default().tree;
        let commit = tree.split('+').next().unwrap_or_default();
        git::is_ancestor(repo, first, commit) || !git::has_commit(repo, commit)
    }

    /// The picks `m` ran, in a record to complete with [`Record::signed`].
    fn ran(m: &Measurement) -> Record {
        let picks = m
            .suites
            .iter()
            .filter_map(|s| Some((s.suite.clone(), s.mutated.as_ref()?.picks.clone())))
            .filter(|(_, p)| !p.is_empty())
            .collect();
        Record { tree: m.tree.clone(), picks, ..Default::default() }
    }

    /// The record `record-mutants` writes: its picks, or, with
    /// `no_mutants`, why none was picked; refused when there is neither.
    /// Either names its picker and the change's author, who differ,
    /// and from the landing `held`, the source lines it adds
    /// (`added_lines`) and the tests it removes (`removed_tests`).
    /// `left_out`, the picks it leaves out, are named when it has none.
    fn signed(
        self,
        no_mutants: Option<String>,
        picker: &str,
        author: &str,
        held: Option<Held>,
        left_out: &[LeftOut],
    ) -> Result<Record> {
        let none = match no_mutants {
            Some(_) if !self.picks.is_empty() => {
                return Err(fault(
                    "--no-mutants, but the change ran picked mutants",
                    "leave out `--no-mutants`: `slimfit record-mutants --picker <its id> --author <yours>` records those \
                     picks, one whose code was deleted since as `gone` (or `--fresh` to measure without those this \
                     tree still has)",
                ));
            }
            Some(why) if why.trim().is_empty() || why.contains('\n') => {
                return Err(fault(
                    "--no-mutants without a reason",
                    "say in one line why nothing in the change is worth a mutant",
                ));
            }
            none => none,
        };
        if let (true, None, Some(l)) = (self.picks.is_empty(), &none, left_out.first()) {
            return Err(fault(
                format!("no picks to record: {} ran before, not in this tree's measurement", l.name),
                format!(
                    "run the mutant of its file and description the change still lists, which takes its first outcome: \
                     `slimfit check --mutants \"{}\" --why <why>`. A pick whose code was deleted is recorded with no \
                     run only when no such mutant is listed",
                    l.listed[0]
                ),
            ));
        }
        if self.picks.is_empty() && none.is_none() {
            return Err(fault(
                "no picks to record: this tree's measurement ran none",
                "run the picks first (`slimfit check --mutants <name>... --why <why>...`), or, when the picker picked \
                 none, add `--no-mutants \"<its why>\"`. A pick run before whose code was deleted needs no run: \
                 `slimfit record-mutants --picker <its id> --author <yours>` records it once `slimfit check \
                 --mutants` no longer lists it",
            ));
        }
        let id = |v: &str| Some(v.trim().to_string()).filter(|v| !v.is_empty() && !v.contains('\n'));
        let record = Record {
            picker: id(picker).unwrap_or_default(),
            author: id(author).unwrap_or_default(),
            none,
            added_lines: held.as_ref().map(|h| h.lines),
            removed_tests: held.map(|h| h.removed_tests).unwrap_or_default(),
            ..self
        };
        if !record.picked_by_another() {
            let what = if record.picker.is_empty() || record.author.is_empty() {
                "a record of the change's mutants without `--picker` and `--author`, each one line"
            } else {
                "--picker is the change's author: a record's picker is a second agent"
            };
            return Err(fault(
                what,
                "ask a second agent to pick with `ringmaster start`. Give it the goal (`slimfit help picker`), the change's \
                 diff and the candidates, nothing else; then `slimfit record-mutants --picker <its id> --author <yours>`",
            ));
        }
        Ok(record)
    }
}

/// Whether a record names `who` (its picker, or reviewer) and `author`, and
/// they differ: compared as given, never judged.
pub fn by_another(who: &str, author: &str) -> bool {
    let (w, a) = (who.trim(), author.trim());
    !w.is_empty() && !a.is_empty() && w != a
}

/// The path of `record` in `dir`, named by its contents, and its text.
pub fn file_in(dir: &str, record: &impl Serialize) -> Result<(String, String)> {
    let text = serde_json::to_string_pretty(record)? + "\n";
    Ok((format!("{dir}/{}.json", fnv(&text)), text))
}

/// The change's record of its mutants, as `record-mutants` writes it of `m`,
/// the measurement of `tree` in `repo`: its path in the repo, its text and
/// the picks it leaves out, each pick with its first outcome, those whose code was deleted since
/// they ran among them; refused as `Record::signed` refuses.
/// Refused too when `ratchet` would refuse `m` but for the survivors the
/// change loosened in the baseline since it starts.
pub fn record_mutants(
    s: &crate::session::Session,
    m: &Measurement,
    no_mutants: Option<String>,
    picker: &str,
    author: &str,
) -> Result<(String, String, Vec<LeftOut>)> {
    crate::ratchet::ratchet(&s.base, &start_baseline(s)?, m, &s.cfg.check, &[], None)?;
    let held = hold(&s.repo, &s.cfg, &s.tree, false)?;
    let ran = Record::ran(m);
    let firsts = Firsts::load(&s.repo);
    let head = s.tree.wt.head.commit.as_deref();
    let unrun = ran.unrun(&firsts, |c| head.is_some_and(|h| git::is_ancestor(&s.repo, c, h)));
    // Only picks the last run left out need the change's mutants listed again.
    let listed = if unrun.is_empty() { BTreeMap::new() } else { crate::measure::listed(&s.repo, &s.tree, &s.cfg)? };
    let (record, left_out) = ran.with_firsts(&firsts).with_gone(unrun, &listed);
    let (path, text) = file_in(DIR, &record.signed(no_mutants, picker, author, held, &left_out)?)?;
    Ok((path, text, left_out))
}

/// The baseline where the change starts, at its landing's `from`: empty
/// when there is no branch it lands on (a target not found included: a
/// ratchet needs none, and `check` names that fault), or no baseline there.
pub fn start_baseline(s: &crate::session::Session) -> Result<crate::ratchet::Baseline> {
    let Ok(Some(l)) = s.tree.landing(&s.repo, &s.cfg.check) else { return Ok(Default::default()) };
    let text = git::files_at(&s.repo, &l.from, &[crate::ratchet::FILE.into()])?.into_iter().flatten().next();
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

/// The `.json` files in the working copy's `dir`: (path in the repo, text).
pub fn json_files(repo: &Path, dir: &str) -> Result<Vec<(String, String)>> {
    let Ok(entries) = std::fs::read_dir(repo.join(dir)) else { return Ok(vec![]) };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".json") {
            out.push((format!("{dir}/{name}"), std::fs::read_to_string(e.path())?));
        }
    }
    Ok(out)
}

/// Where each pick's first outcome on the change waits for its record: a
/// survivor its author then kills reads `killed` in the run the record is
/// made of, and only this keeps that it survived first. In `.slimfit/out`:
/// of this working copy, never committed.
pub const FIRSTS: &str = ".slimfit/out/first-outcomes.json";

/// The first outcome of each mutant picked since the last record, and why
/// it was picked, by suite and name.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Firsts(BTreeMap<String, BTreeMap<String, First>>);

/// A pick's first outcome, why it was picked, and the commit HEAD was at
/// when it ran (empty before the first commit): a pick whose code is then
/// deleted is recorded from this alone, while HEAD still holds that commit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(from = "FirstKept")]
struct First {
    outcome: MutantStatus,
    why: String,
    head: String,
}

/// A [`First`] as kept: the outcome alone before the rest was kept too.
#[derive(Deserialize)]
#[serde(untagged)]
enum FirstKept {
    Outcome(MutantStatus),
    First { outcome: MutantStatus, why: String, head: String },
}

impl From<FirstKept> for First {
    fn from(k: FirstKept) -> Self {
        match k {
            FirstKept::Outcome(outcome) => First { outcome, why: String::new(), head: String::new() },
            FirstKept::First { outcome, why, head } => First { outcome, why, head },
        }
    }
}

/// A mutant's file and description, its name (`file:line:column:
/// description`) without what an edit above it changes: the line and
/// column, and the id turtles ends a MoonBit one in.
fn place(name: &str) -> Option<(&str, &str)> {
    let p: Vec<&str> = name.splitn(4, ':').collect();
    Some((p.first().copied()?, crate::model::untagged(p.get(3)?)))
}

/// Whether `a` and `b` name the same mutant: by name, or by its place.
fn same_mutant(a: &str, b: &str) -> bool {
    a == b || place(a).is_some_and(|p| place(b) == Some(p))
}

impl Firsts {
    fn load(repo: &Path) -> Self {
        let text = std::fs::read_to_string(repo.join(FIRSTS)).unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// The first outcome of `name` in `suite`: by its name, or else by its
    /// file and description when one mutant alone has them, since an edit
    /// above it (the test that kills it) moves its line and column.
    /// Answers the name it was first seen by too.
    fn of(&self, suite: &str, name: &str) -> Option<(&str, MutantStatus)> {
        let seen = self.0.get(suite)?;
        if let Some((n, f)) = seen.get_key_value(name) {
            return Some((n, f.outcome));
        }
        let at = place(name)?;
        let mut same = seen.iter().filter(|(n, _)| place(n) == Some(at)).map(|(n, f)| (n.as_str(), f.outcome));
        match (same.next(), same.next()) {
            (Some(s), None) => Some(s),
            _ => None,
        }
    }
}

/// Keeps the outcome of each pick `m` ran that is the first seen of its
/// mutant since the last record, why it was picked, and `head`, the commit
/// it ran on.
pub fn remember_firsts(repo: &Path, head: Option<&str>, m: &Measurement) -> Result<()> {
    // Whether a mutant was seen is asked of what was kept before this run: two of its picks are two mutants.
    let before = Firsts::load(repo);
    let mut firsts = Firsts::load(repo);
    for s in &m.suites {
        for p in s.mutated.iter().flat_map(|d| &d.picks) {
            let Some(outcome) = p.outcome.filter(|_| before.of(&s.suite, &p.name).is_none()) else { continue };
            firsts.0.entry(s.suite.clone()).or_default().insert(
                p.name.clone(),
                First { outcome, why: p.why.clone(), head: head.unwrap_or_default().to_string() },
            );
        }
    }
    std::fs::create_dir_all(repo.join(FIRSTS).parent().expect("a directory"))?;
    std::fs::write(repo.join(FIRSTS), serde_json::to_string_pretty(&firsts)?)?;
    Ok(())
}

/// A pick run since the last record that the record's own run left out:
/// its suite, name and first run.
type Unrun<'a> = (&'a str, &'a str, &'a First);

/// A pick run since the last record that its record holds neither run nor
/// `gone`: mutants of its file and description are still `listed`, and it
/// may be one of them, moved.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LeftOut {
    pub suite: String,
    pub name: String,
    pub first_outcome: MutantStatus,
    pub listed: Vec<String>,
}

/// What a [`LeftOut`] prints, as the command pages name it.
pub const LEFT_OUT_HELP: &str = "each with `suite`, `name`, `first_outcome` and `listed` (the mutants of its file and \
     description the change still has, by name)";

impl Record {
    /// Sets each pick's `first_outcome`: the first seen of its mutant since
    /// the last record, else the outcome it holds.
    fn with_firsts(mut self, firsts: &Firsts) -> Self {
        for (suite, picks) in &mut self.picks {
            for p in picks {
                p.first_outcome = firsts.of(suite, &p.name).map(|(_, o)| o).or(p.outcome);
            }
        }
        self
    }

    /// The picks run since the last record that this record's run left out,
    /// on a commit HEAD still `holds` (not on a branch since left): those
    /// whose first outcome none of its picks takes.
    fn unrun<'a>(&self, firsts: &'a Firsts, holds: impl Fn(&str) -> bool) -> Vec<Unrun<'a>> {
        let ran = |suite: &str, name: &str| {
            self.picks
                .get(suite)
                .is_some_and(|ps| ps.iter().any(|p| firsts.of(suite, &p.name).is_some_and(|(n, _)| n == name)))
        };
        let mut out = Vec::new();
        for (suite, seen) in &firsts.0 {
            out.extend(
                seen.iter()
                    .filter(|(n, f)| !ran(suite, n) && holds(&f.head))
                    .map(|(n, f)| (suite.as_str(), n.as_str(), f)),
            );
        }
        out
    }

    /// Adds each pick of `unrun` whose mutant the change no longer has
    /// (`listed`: the names each suite's tool lists now) as `gone`: its
    /// code was deleted, so its first run alone is recorded. One of whose
    /// place a mutant is still listed is left out, and answered: that may be
    /// it, moved, or another, and it may be another change's, run in this
    /// working copy and left uncommitted.
    fn with_gone(mut self, unrun: Vec<Unrun>, listed: &BTreeMap<String, Vec<String>>) -> (Self, Vec<LeftOut>) {
        let mut left_out = Vec::new();
        for (suite, name, first) in unrun {
            let same: Vec<String> =
                listed.get(suite).into_iter().flatten().filter(|n| same_mutant(n, name)).cloned().collect();
            if !same.is_empty() {
                let (suite, name) = (suite.to_string(), name.to_string());
                left_out.push(LeftOut { suite, name, first_outcome: first.outcome, listed: same });
                continue;
            }
            let gone = Pick { first_outcome: Some(first.outcome), gone: true, ..Pick::new(name, &first.why) };
            self.picks.entry(suite.to_string()).or_default().push(gone);
        }
        (self, left_out)
    }
}

/// Forgets the first outcomes once their record is written: the next
/// change's picks start afresh.
pub fn forget_firsts(repo: &Path) -> Result<()> {
    match std::fs::remove_file(repo.join(FIRSTS)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// How many records `.slimfit/mutants/` holds: with picks, with none (a
/// reason instead), and older ones that are neither (per-line records from
/// before picks).
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Records {
    pub with_picks: usize,
    pub without_picks: usize,
    pub older: usize,
    /// Per record of the working copy, its picks against its change's
    /// lines; history's points count records only.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub picked: Vec<Picked>,
}

/// What [`Records`] prints, as the command pages name it.
pub const RECORDS_HELP: &str = "`with_picks` (records of picked mutants run), `without_picks` (records of none \
     picked, with a reason), `older` (records from before picks, of lines measured) and, of the working copy's, \
     `picked`";

/// One record's picks against the lines of the change it records.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Picked {
    pub record: String,
    pub picks: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_lines: Option<usize>,
}

/// What a [`Picked`] prints, as the command pages name it.
pub const PICKED_HELP: &str = "`record` (its path), `picks` (the mutants it picked, in all suites; 0 for none \
     picked) and `added_lines` (the source lines its change adds whose mutants could be picked; absent in records from \
     before it was kept)";

/// Counts the records in `.slimfit/mutants/`, and lists each one's picks
/// against its lines, by path.
pub fn records(repo: &Path) -> Result<Records> {
    let mut n = Records::default();
    let mut files = json_files(repo, DIR)?;
    files.sort();
    for (p, text) in files {
        let r: Record = serde_json::from_str(&text).map_err(|e| {
            fault(
                format!("{} is not a record of picked mutants: {e}", repo.join(&p).display()),
                format!("restore it from git: `git checkout -- {DIR}`"),
            )
        })?;
        n.add(&r);
        let picks = r.picks.values().map(Vec::len).sum();
        if picks > 0 || r.none.is_some() {
            n.picked.push(Picked { record: p, picks, added_lines: r.added_lines });
        }
    }
    Ok(n)
}

impl Records {
    /// Counts `r` as the kind of record it is.
    pub fn add(&mut self, r: &Record) {
        match (r.picks.values().any(|p| !p.is_empty()), r.none.is_some()) {
            (true, _) => self.with_picks += 1,
            (false, true) => self.without_picks += 1,
            (false, false) => self.older += 1,
        }
    }
}

/// The change a landing brings: from where the branch forks from its target
/// to the working tree (untracked files included).
pub struct Landing {
    /// The branch it lands on, as named.
    pub target: String,
    /// The merge base of HEAD and the target, or the baseline's
    /// `mutants_from` when that is later.
    pub from: String,
    /// The working tree, written as a tree object.
    pub to: String,
    /// The lines it adds.
    pub added: Lines,
    /// The files it adds, changes or deletes.
    pub touched: Vec<String>,
}

/// The working tree as a command found it, read once, and what is found of
/// it once when first asked for: its landing, and each suite's view of it.
/// Each git spawn costs CPU time, which `test_seconds` counts (ADR 0010).
/// A command that writes code reads its tree after it writes.
pub struct Tree {
    pub wt: git::Worktree,
    landing: OnceCell<Option<Landing>>,
    suites: OnceCell<BTreeMap<String, OnceCell<SuiteTree>>>,
}

/// One suite's view of the working tree: which files it counts, of what
/// kind, their lines, and where a tool's path for one of them resolves.
pub struct SuiteTree {
    pub suite: Suite,
    classifier: Classifier,
    pub totals: Totals,
    pub resolver: Resolver,
}

impl SuiteTree {
    /// `path`'s kind in the suite (relative to the repository root), whether
    /// or not it is in the tree; `None` when the suite does not count it.
    pub fn kind(&self, path: &str) -> Option<Kind> {
        self.classifier.kind(path)
    }

    /// The lines of `file`, when it is a source file of the tree.
    pub fn source_lines(&self, file: &str) -> Option<&FileLines> {
        self.totals.files.get(file).filter(|(k, _)| *k == Kind::Source).map(|(_, l)| l)
    }

    /// The source lines `file` would have with `text`: 0 unless it is a
    /// source file of the suite.
    pub fn prod(&self, file: &str, text: &str) -> u64 {
        self.classifier.file(file, text).filter(|(k, _)| *k == Kind::Source).map_or(0, |(_, l)| l.prod)
    }
}

impl Tree {
    pub fn read(head: &git::Head) -> Result<Tree> {
        Ok(Tree::of(git::worktree(head)?))
    }

    fn of(wt: git::Worktree) -> Tree {
        Tree { wt, landing: Default::default(), suites: Default::default() }
    }

    /// The tree of `files` under `top`, with no repository: a test's sample
    /// directory.
    #[cfg(test)]
    pub fn at(top: &Path, files: Vec<String>) -> Tree {
        Tree::of(git::Worktree::of(top, files))
    }

    /// [`find`], of this tree.
    pub fn landing(&self, repo: &Path, check: &CheckConfig) -> Result<Option<&Landing>> {
        if let Some(l) = self.landing.get() {
            return Ok(l.as_ref());
        }
        let found = find(repo, check, &self.wt.head)?;
        Ok(self.landing.get_or_init(|| found).as_ref())
    }

    /// The suite of `cfg` named `name`, resolved, and its view of this tree,
    /// built when first asked for.
    pub fn suite(&self, cfg: &Config, name: &str) -> Result<&SuiteTree> {
        let suites = self.suites.get_or_init(|| cfg.suites.iter().map(|s| (s.name.clone(), OnceCell::new())).collect());
        let Some((sc, cell)) = cfg.suites.iter().find(|s| s.name == name).zip(suites.get(name)) else {
            anyhow::bail!("no suite {name} in slimfit.toml");
        };
        if let Some(s) = cell.get() {
            return Ok(s);
        }
        let (repo, files) = (self.wt.head.top.as_path(), &self.wt.files);
        let suite = sc.resolve();
        let read = |f: &str| std::fs::read_to_string(repo.join(f)).ok();
        let classifier = Classifier::new(&suite, repo, files, read)?;
        let totals = classifier.count(files, read);
        let resolver = Resolver::new(repo, &totals);
        Ok(cell.get_or_init(|| SuiteTree { suite, classifier, totals, resolver }))
    }
}

/// A missing explicit target is an error. Without a default target there
/// is no landing to measure.
fn find(repo: &Path, check: &CheckConfig, head: &git::Head) -> Result<Option<Landing>> {
    let Some((target, from)) = fork(repo, check) else {
        let Some(target) = &check.target else {
            return Ok(None);
        };
        return Err(fault(
            format!(
                "the target {target} (`--target`, or slimfit.toml's [check] target) shares no commit with HEAD (or is not in this repository)"
            ),
            "fetch it (`git fetch`), or name the branch changes land on",
        ));
    };
    // Code from before the rule is not the change: the baseline's
    // `mutants_from`, while HEAD holds it and the target is behind it.
    let from = match crate::ratchet::load(repo)?.mutants_from {
        Some(cut) if git::is_ancestor(repo, &from, &cut) && git::is_ancestor(repo, &cut, "HEAD") => cut,
        _ => from,
    };
    let to = git::write_tree(repo, head)?;
    let patch = git::diff(repo, &from, &to, ".", &[])?;
    Ok(Some(Landing { target, from, to, added: added_lines(&patch, ""), touched: touched(&patch) }))
}

/// The files a unified diff made with `--no-renames` touches: each named
/// on its `diff --git a/<path> b/<path>` line, the two paths being one.
fn touched(patch: &str) -> Vec<String> {
    patch
        .lines()
        .filter_map(|l| l.strip_prefix("diff --git a/"))
        .filter_map(|both| both.get(..both.len().checked_sub(3)? / 2))
        .map(String::from)
        .collect()
}

/// Of `added`, the lines a suite's mutants run must measure, per suite whose
/// tool can be limited to a change (no other runs mutants): its source lines.
pub fn required(cfg: &Config, tree: &Tree, added: &Lines) -> Result<BTreeMap<String, Lines>> {
    let mut out = BTreeMap::new();
    for sc in &cfg.suites {
        let s = tree.suite(cfg, &sc.name)?;
        if !s.suite.mutates() {
            continue;
        }
        let mut lines = Lines::new();
        for (f, added) in added {
            let Some(l) = s.source_lines(f) else { continue };
            let wanted: BTreeMap<u32, String> =
                added.iter().filter(|(n, _)| l.is_source_line(**n)).map(|(n, t)| (*n, t.clone())).collect();
            if !wanted.is_empty() {
                lines.insert(f.clone(), wanted);
            }
        }
        out.insert(sc.name.clone(), lines);
    }
    Ok(out)
}

/// What `check` found of the landing it holds.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Held {
    /// The branch it lands on, as named.
    pub target: String,
    /// [`Landing::from`]: the landing is what was added since.
    pub from: String,
    /// The source lines it adds in suites whose mutants can be picked.
    pub lines: usize,
    /// The records of picked mutants it adds; of a range `mutants_target`
    /// holds, only those made of it (`Record::of_range`).
    pub records: Vec<String>,
    /// Per suite whose mutants can be picked, the tests it removes
    /// (`file:line: name`, where it starts).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub removed_tests: BTreeMap<String, Vec<String>>,
    /// The source lines it adds net, in all suites (ADR 0012).
    pub growth: i64,
    /// The growth records it adds.
    pub growth_records: Vec<String>,
    /// `[check] mutants_target`, when the change is not taken against it:
    /// the record of its mutants is held there, not here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mutants_held_at: Option<String>,
    /// Whether its growth is held: of a landing, not of the range a
    /// `mutants_target` holds (each landing in it held its own). Not printed.
    #[serde(skip)]
    pub growth_held: bool,
    /// Per suite whose source lines it changes, each file's net lines: what `next` names. Not printed.
    #[serde(skip)]
    pub grown: BTreeMap<String, BTreeMap<String, i64>>,
    /// Whether it adds a complete growth record (ADR 0012). Not printed.
    #[serde(skip)]
    pub growth_reviewed: bool,
    /// Every line it adds, by file: what `check` names the change's new
    /// uncovered spans from. Not printed.
    #[serde(skip)]
    pub added: Lines,
    /// Per suite that adds source lines or removes tests with no record
    /// that holds them: what `unrecorded_mutants` measures. Not printed.
    #[serde(skip)]
    pub unrecorded: BTreeMap<String, Unrecorded>,
    /// [`NOTHING_TO_PICK`], when that is why it needs no record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_record_needed: Option<&'static str>,
    /// Why a listing with no candidate does not show there is nothing to
    /// pick. Not printed.
    #[serde(skip)]
    pub unsure: Option<String>,
}

/// Why a change that adds source lines needs no record of its mutants.
pub const NOTHING_TO_PICK: &str =
    "the listing of the change's mutants is empty and it removes no test: nothing to pick";

/// The source lines a suite adds and the tests it removes that no record holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Unrecorded {
    pub lines: usize,
    pub tests: usize,
    /// The first line, as `file:line`; with none, the first test removed.
    pub first: String,
}

impl Held {
    /// Why a growth review is still due, for both `next` and `check`.
    pub fn missing_growth(&self) -> &'static str {
        if self.growth_records.is_empty() {
            "no growth record"
        } else {
            "only invalid growth records (replace them with a complete review using `slimfit record-growth`)"
        }
    }

    /// Whether it owes a growth record (ADR 0012): it adds more than
    /// `allowance` source lines net and no complete growth record.
    pub fn growth_due(&self, allowance: u64) -> bool {
        slimfit_core::growth_due(self.growth_held, self.growth, allowance, self.growth_reviewed)
    }

    /// Holds a change that owes a record to what its tools list of it: with
    /// nothing to pick it needs none (ADR 0008). That is certain only when
    /// it removes no test, and the listing succeeded, has no candidate and
    /// left out no mutant a test could kill; `unsure` says what else kept
    /// an empty one from showing it.
    pub fn weigh(&mut self, listing: &Result<Candidates>) {
        if self.unrecorded.is_empty() || !self.removed_tests.is_empty() {
            return;
        }
        match listing {
            Err(e) => self.unsure = Some(format!("{e:#}")),
            Ok(c) if c.by_suite.values().any(|c| !c.is_empty()) => {}
            Ok(c) if !c.not_alone.is_empty() => self.unsure = Some(c.not_alone.join("; ")),
            Ok(_) => {
                self.unrecorded.clear();
                self.no_record_needed = Some(NOTHING_TO_PICK);
            }
        }
    }
}

/// What a [`Held`] prints, as the command pages name it.
pub const HELD_HELP: &str = "`target` (the branch it lands on), `from` (HEAD's merge base with it, or the baseline's \
     cut point, mutants_from, when that is later), `lines` (the source lines the change adds whose mutants can be \
     picked), `records` (the records of picked mutants it adds, in .slimfit/mutants/; of a range taken against [check] mutants_target, only \
     those made of a tree that holds a landing of it), `removed_tests` (per suite \
     whose mutants can be picked, the tests it removes, each as file:line: name where the change starts; absent when \
     none), `growth` (the source lines it \
     adds net, in all suites: in the files it touches, their lines now less their lines where the change starts), `growth_records` (the \
     growth record files it adds in .slimfit/growth/, including invalid ones) and `mutants_held_at` (the branch [check] mutants_target names, when the \
     change is not taken against it: no record of its mutants is held here; absent otherwise) and `no_record_needed` (why a \
     change that adds source lines and no record passes: its listing is empty; absent otherwise)";

/// Holds the landing to its records: its growth (ADR 0012), and its
/// mutants: per suite that adds source lines or removes tests, it
/// is unrecorded when the landing adds no record that names a picker other
/// than its author, nor did the measurement run picks (`picked`: `ratchet`
/// records them, and refuses a record without such a picker). `None` when
/// there is no branch it lands on.
pub fn hold(repo: &Path, cfg: &Config, tree: &Tree, picked: bool) -> Result<Option<Held>> {
    let Some(l) = tree.landing(repo, &cfg.check)? else {
        eprintln!(
            "slimfit: slimfit.toml sets no [check] target and there is no {DEFAULT_TARGET}: the change is not held \
             to a record of its mutants (`slimfit doctor` says how to fix it)"
        );
        return Ok(None);
    };
    let added_in = |dir: &str| -> Vec<String> {
        l.added.keys().filter(|f| f.starts_with(&format!("{dir}/")) && f.ends_with(".json")).cloned().collect()
    };
    let (mut records, growth_records) = (added_in(DIR), added_in(crate::growth::DIR));
    // A record that does not read names no picker (nor reviewer): the gate does not refuse it, it just does not count.
    let text = |f: &String| crate::records::read(repo, f).unwrap_or_default();
    let named = |f: &String| Record::counts(&text(f));
    let reviewed = |f: &String| crate::growth::Record::read(&text(f)).is_some();
    // A range taken against `mutants_target` spans landings: each held its own growth, and the record of the
    // range before may be among what they add.
    let range = cfg.check.mutants_target.as_ref() == Some(&l.target);
    if range
        && !records.is_empty()
        && let Some(first) = git::first_landing(repo, &l.from)?
    {
        records.retain(|f| Record::of_range(repo, &text(f), &first));
    }
    let held = picked || records.iter().any(named) || !cfg.check.holds_mutants(&l.target);
    let grown = crate::growth::grown(repo, cfg, tree, l)?;
    let removed_tests: BTreeMap<String, Vec<String>> = removed::of(repo, cfg, tree, l)?
        .into_iter()
        .map(|(s, r)| (s, r.iter().map(removed::Removed::id).collect()))
        .collect();
    let (mut lines, mut unrecorded) = (0, BTreeMap::new());
    for (suite, required) in required(cfg, tree, &l.added)? {
        let n: usize = required.values().map(BTreeMap::len).sum();
        lines += n;
        let tests = removed_tests.get(&suite).map_or(&[][..], Vec::as_slice);
        let first = required
            .iter()
            .next()
            .map(|(file, first)| format!("{file}:{}", first.keys().next().expect("a file listed has a line")));
        let Some(first) = first.or_else(|| tests.first().cloned()).filter(|_| !held) else { continue };
        unrecorded.insert(suite, Unrecorded { lines: n, tests: tests.len(), first });
    }
    Ok(Some(Held {
        target: l.target.clone(),
        from: l.from.clone(),
        lines,
        records,
        removed_tests,
        growth: grown.values().flat_map(|f| f.values()).sum(),
        growth_reviewed: growth_records.iter().any(reviewed),
        growth_records,
        mutants_held_at: cfg.check.mutants_target.clone().filter(|t| *t != l.target),
        growth_held: !range,
        grown,
        added: l.added.clone(),
        unrecorded,
        ..Held::default()
    }))
}

/// [`hold`], as the gate asks it: only a change that would owe a record of
/// its mutants, for source lines alone, has them listed ([`Held::weigh`]).
/// The listing builds and tests nothing.
pub fn hold_listed(repo: &Path, cfg: &Config, tree: &Tree, picked: bool) -> Result<Option<Held>> {
    let mut held = hold(repo, cfg, tree, picked)?;
    if let Some(h) = held.as_mut().filter(|h| !h.unrecorded.is_empty() && h.removed_tests.is_empty()) {
        h.weigh(&crate::measure::candidates(repo, cfg, tree));
    }
    Ok(held)
}

/// The lines each file gains in a unified diff (new-side numbers, with
/// their text), keyed by `prefix` + the diff's `b/` path.
pub fn added_lines(patch: &str, prefix: &str) -> Lines {
    let mut out = Lines::new();
    // "" while in a deleted file, which adds no line.
    // Once a hunk's new side is read, what is left of it are removals, which
    // neither a `+++ ` nor an `@@ -` header can start with.
    let (mut file, mut line, mut new_left) = (String::new(), 0u32, 0u32);
    for l in patch.lines() {
        if new_left > 0 {
            match l.as_bytes().first() {
                Some(b' ') => (new_left, line) = (new_left - 1, line + 1),
                Some(b'+') => {
                    out.entry(file.clone()).or_default().insert(line, l[1..].to_string());
                    (new_left, line) = (new_left - 1, line + 1);
                }
                _ => {}
            }
        } else if let Some(p) = l.strip_prefix("+++ ") {
            file = p.strip_prefix("b/").map(|p| format!("{prefix}{p}")).unwrap_or_default();
        } else if let Some(h) = l.strip_prefix("@@ -") {
            let count = |r: &str| -> (u32, u32) {
                let (a, n) = r.split_once(',').unwrap_or((r, "1"));
                (a.parse().unwrap_or(0), n.parse().unwrap_or(0))
            };
            let (start, n) = count(h.split(' ').nth(1).unwrap_or("").trim_start_matches('+'));
            (line, new_left) = (start, n);
        }
    }
    out.remove("");
    out
}

#[cfg(test)]
mod t {
    use super::*;

    /// A pick's first outcome is found by its name, or, once an edit above
    /// it moved its line, by its file and description when one mutant alone
    /// has them; a later run does not replace it.
    #[test]
    fn a_first_outcome_follows_its_mutant_down_the_file() {
        use crate::model::{Mutated, SuiteMeasurement};
        let d = tempfile::tempdir().unwrap();
        let ran = |picks: &[(&str, MutantStatus)]| {
            let picks = picks.iter().map(|(n, s)| Pick { outcome: Some(*s), ..Pick::new(*n, "") }).collect();
            let s = SuiteMeasurement {
                suite: "s".into(),
                metrics: Default::default(),
                tests: vec![],
                uncovered: vec![],
                lines: Default::default(),
                untested: vec![],
                mutants: vec![],
                reach: None,
                scenarios: None,
                mutated: Some(Mutated { picks, ..Default::default() }),
                command_seconds: 0.0,
                startup_seconds: 0.0,
                untimed: false,
            };
            remember_firsts(
                d.path(),
                Some("c"),
                &Measurement { tree: String::new(), with_mutants: true, suites: vec![s] },
            )
            .unwrap();
        };
        use MutantStatus::*;
        let g = |line: u32| format!("a.rs:{line}:9: replace + with - in g");
        ran(&[("a.rs:3:5: replace f -> bool with true", Survived), (&g(7), Survived), (&g(8), Killed)]);
        ran(&[("a.rs:4:5: replace f -> bool with true", Killed)]);
        let firsts = Firsts::load(d.path());
        assert_eq!(
            firsts.of("s", "a.rs:4:5: replace f -> bool with true"),
            Some(("a.rs:3:5: replace f -> bool with true", Survived))
        );
        assert_eq!(firsts.of("s", &g(8)), Some((g(8).as_str(), Killed)));
        // Two mutants of that file and description: neither is known to be the moved one.
        assert_eq!(firsts.of("s", &g(9)), None);
        assert_eq!(firsts.of("other", "a.rs:3:5: replace f -> bool with true"), None);
        forget_firsts(d.path()).unwrap();
        forget_firsts(d.path()).unwrap();
        assert!(Firsts::load(d.path()).0.is_empty());
    }

    /// A pick run since the last record that the record's run left out is
    /// recorded `gone`, by its first run, once the change no longer has its
    /// mutant (its code deleted); one that survived first and is still
    /// listed is left out, as is one run on a commit HEAD no longer holds.
    /// First outcomes kept before the why was are read too.
    #[test]
    fn a_pick_whose_code_is_deleted_is_recorded_gone_by_its_first_run() {
        use MutantStatus::*;
        let first = |outcome| First { outcome, why: "w".into(), head: "c".into() };
        let firsts = Firsts(BTreeMap::from([(
            "s".to_string(),
            BTreeMap::from([
                ("a.rs:3:5: replace f with ()".to_string(), first(Survived)),
                ("a.rs:9:5: replace g with ()".to_string(), first(Survived)),
                ("a.rs:12:5: replace h with ()".to_string(), first(Killed)),
            ]),
        )]));
        // Rerun after an edit above moved `g`: only `f` and `h` are left out.
        let rerun = Pick { outcome: Some(Killed), ..Pick::new("a.rs:10:5: replace g with ()", "w") };
        let record = Record { picks: BTreeMap::from([("s".into(), vec![rerun])]), ..Default::default() };
        let unrun = record.unrun(&firsts, |c| c == "c");
        // Run on a commit HEAD no longer holds: another change's.
        assert!(record.unrun(&firsts, |_| false).is_empty());
        assert_eq!(
            unrun.iter().map(|u| u.1).collect::<Vec<_>>(),
            ["a.rs:12:5: replace h with ()", "a.rs:3:5: replace f with ()"]
        );
        // `f` deleted, `h` still listed: `f` is recorded gone, `h` left out.
        let listed = BTreeMap::from([("s".to_string(), vec!["a.rs:13:5: replace h with ()".to_string()])]);
        let (r, left) = record.clone().with_firsts(&firsts).with_gone(unrun.clone(), &listed);
        assert_eq!(left.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["a.rs:12:5: replace h with ()"]);
        let picks: Vec<_> =
            r.picks["s"].iter().map(|p| (p.name.as_str(), p.outcome, p.first_outcome, p.gone)).collect();
        assert_eq!(
            picks,
            [
                ("a.rs:10:5: replace g with ()", Some(Killed), Some(Survived), false),
                ("a.rs:3:5: replace f with ()", None, Some(Survived), true),
            ]
        );
        assert_eq!(r.picks["s"][1].why, "w");
        // Both still listed: neither is recorded.
        let listed = BTreeMap::from([(
            "s".to_string(),
            vec!["a.rs:4:5: replace f with ()".to_string(), "a.rs:13:5: replace h with ()".to_string()],
        )]);
        assert_eq!(record.clone().with_gone(unrun, &listed).0.picks, record.picks);
        let kept: Firsts = serde_json::from_str(r#"{"s":{"n":"survived"}}"#).unwrap();
        assert_eq!(kept.0["s"]["n"], First { outcome: Survived, why: String::new(), head: String::new() });
    }

    /// moon's mutants end their names in a tag that changes with their line:
    /// one that survives, moves and is run again and killed is recorded once,
    /// as a survivor first; one whose code is deleted is `gone`; and of two
    /// that differ only in line and tag, neither is known to be the moved one.
    #[test]
    fn a_moonbit_pick_is_followed_past_the_tag_that_moves_with_its_line() {
        use MutantStatus::*;
        let first = || First { outcome: Survived, why: "w".into(), head: "c".into() };
        let deleted = "a.mbt:1039:35: replace - with + in g [m-71d96d8784fd2ea8]";
        let moved = "a.mbt:1006:13: replace false with true in f [m-a7eeaec64248a414]";
        let mut firsts = Firsts(BTreeMap::from([(
            "s".to_string(),
            BTreeMap::from([
                ("a.mbt:1008:13: replace false with true in f [m-c4d4e11ce757984e]".to_string(), first()),
                (deleted.to_string(), first()),
            ]),
        )]));
        let rerun = Pick { outcome: Some(Killed), ..Pick::new(moved, "w") };
        let record = Record { picks: BTreeMap::from([("s".into(), vec![rerun])]), ..Default::default() };
        let listed = BTreeMap::from([("s".to_string(), vec![moved.to_string()])]);
        let unrun = record.unrun(&firsts, |_| true);
        let (r, left_out) = record.clone().with_firsts(&firsts).with_gone(unrun, &listed);
        let picks: Vec<_> =
            r.picks["s"].iter().map(|p| (p.name.as_str(), p.outcome, p.first_outcome, p.gone)).collect();
        assert_eq!(picks, [(moved, Some(Killed), Some(Survived), false), (deleted, None, Some(Survived), true)]);
        assert_eq!(left_out, []);

        let twin = "a.mbt:1020:13: replace false with true in f [m-770b0f7e22793d0a]";
        firsts.0.get_mut("s").unwrap().insert(twin.into(), first());
        assert_eq!(firsts.of("s", moved), None);
    }

    /// Two mutants of one file and description, the survivor's code deleted
    /// and the other still listed: the survivor is named as left out, whether
    /// the other was run again or not.
    #[test]
    fn a_deleted_pick_with_a_namesake_still_listed_is_named_as_left_out() {
        use MutantStatus::*;
        let (kept, deleted) = ("a.rs:420:36: replace == with != in walk", "a.rs:421:55: replace == with != in walk");
        let first = |outcome| First { outcome, why: "w".into(), head: "c".into() };
        let listed = BTreeMap::from([("s".to_string(), vec![kept.to_string()])]);
        let left =
            LeftOut { suite: "s".into(), name: deleted.into(), first_outcome: Survived, listed: vec![kept.into()] };
        for rerun in [false, true] {
            let mut seen = BTreeMap::from([(deleted.to_string(), first(Survived))]);
            let mut record = Record::default();
            if rerun {
                seen.insert(kept.into(), first(Killed));
                let pick = Pick { outcome: Some(Killed), ..Pick::new(kept, "w") };
                record.picks.insert("s".into(), vec![pick]);
            }
            let firsts = Firsts(BTreeMap::from([("s".to_string(), seen)]));
            let unrun = record.unrun(&firsts, |_| true);
            let (r, left_out) = record.clone().with_gone(unrun, &listed);
            assert_eq!((r.picks, left_out), (record.picks, vec![left.clone()]));
        }
    }

    /// `ratchet`'s record of a measurement: of its picks, or of a one-line
    /// reason none was worth one, never both; naming a picker and an author
    /// who differ; either name with no record to write is refused.
    #[test]
    fn a_record_names_its_picks_or_why_none_and_a_picker_other_than_its_author() {
        use crate::model::{Mutated, SuiteMeasurement};
        let m = |picked: bool| {
            let pick = Pick::new("n", "w");
            let picks = if picked { vec![pick] } else { vec![] };
            let s = SuiteMeasurement {
                suite: "s".into(),
                metrics: Default::default(),
                tests: vec![],
                uncovered: vec![],
                lines: Default::default(),
                untested: vec![],
                mutants: vec![],
                reach: None,
                scenarios: None,
                mutated: Some(Mutated { picks, ..Default::default() }),
                command_seconds: 0.0,
                startup_seconds: 0.0,
                untimed: false,
            };
            Measurement { tree: "t".into(), with_mutants: picked, suites: vec![s] }
        };
        let of = |picked, none: Option<&str>, picker, author| {
            Record::ran(&m(picked)).signed(none.map(Into::into), picker, author, None, &[])
        };
        let refused = |r: Result<Record>| crate::fault::of(r.unwrap_err()).remove(0).fault;
        assert!(refused(of(true, Some("x"), "p", "a")).contains("ran picked mutants"));
        for blank in [" ", "a\nb"] {
            assert_eq!(refused(of(false, Some(blank), "p", "a")), "--no-mutants without a reason");
        }
        assert!(refused(of(false, None, "p", "a")).contains("no picks to record"));
        for (picked, none) in [(true, None), (false, Some("x"))] {
            for (picker, author) in [("", ""), ("p", ""), ("", "a"), (" ", "a"), ("p\nq", "a")] {
                assert!(refused(of(picked, none, picker, author)).contains("without `--picker` and `--author`"));
            }
            assert!(refused(of(picked, none, "me", " me ")).contains("--picker is the change's author"));
            let r = of(picked, none, " p ", "a").unwrap();
            assert_eq!(
                (r.picker.as_str(), r.author.as_str(), r.none.is_some(), r.picks.len()),
                ("p", "a", !picked, picked as usize)
            );
        }
        // From the landing, the lines it adds; the working copy's records list picks against them, by path.
        let held = Held { lines: 40, ..Default::default() };
        let r = Record::ran(&m(true)).signed(None, "p", "a", Some(held), &[]).unwrap();
        assert_eq!(r.added_lines, Some(40));
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(DIR)).unwrap();
        for (name, text) in [("b", serde_json::to_string(&r).unwrap()), ("a", r#"{"none":"docs"}"#.into())] {
            std::fs::write(d.path().join(DIR).join(format!("{name}.json")), text).unwrap();
        }
        let picked =
            |record: &str, picks, added_lines| Picked { record: format!("{DIR}/{record}.json"), picks, added_lines };
        assert_eq!(records(d.path()).unwrap().picked, [picked("a", 0, None), picked("b", 1, Some(40))]);
        // A record that does not parse is refused by name.
        std::fs::write(d.path().join(DIR).join("x.json"), "{").unwrap();
        let f = crate::fault::of(records(d.path()).unwrap_err());
        assert!(f[0].fault.contains("x.json is not a record of picked mutants"), "{f:?}");
        assert_eq!(f[0].fix, "restore it from git: `git checkout -- .slimfit/mutants`");
    }

    /// A record file counts for the gate only when it reads and names a
    /// picker other than its author: one without a picker (as those written
    /// before picks were named), one picked by its author, or one that does
    /// not read, does not.
    #[test]
    fn a_record_counts_only_when_it_names_a_picker_other_than_its_author() {
        assert!(Record::counts(r#"{"none":"mine","picker":"p","author":"a"}"#));
        for text in [r#"{"none":"mine"}"#, r#"{"none":"mine","picker":"a","author":" a "}"#, "{"] {
            assert!(!Record::counts(text), "{text}");
        }
    }

    /// The lines a unified diff adds, counted through context, removals
    /// that look like headers, and several hunks and files.
    #[test]
    fn added_lines_follow_the_hunks() {
        let patch = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,4 @@\n x\n--- y\n+++ z\n w\n \n\
                     @@ -10 +10,2 @@\n-old\n\\ No newline at end of file\n+new\n+more\n\
                     diff --git a/gone.rs b/gone.rs\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
                     diff --git a/n.rs b/n.rs\n--- /dev/null\n+++ b/n.rs\n@@ -0,0 +1 @@\n+n\n";
        let got = added_lines(patch, "sub/");
        let l = |v: &[(u32, &str)]| v.iter().map(|(n, t)| (*n, t.to_string())).collect::<BTreeMap<_, _>>();
        let want: Lines =
            [("sub/a.rs".into(), l(&[(2, "++ z"), (10, "new"), (11, "more")])), ("sub/n.rs".into(), l(&[(1, "n")]))]
                .into();
        assert_eq!(got, want);
    }

    /// A suite's view of the tree is built once per command: asked again, the
    /// tree answers the same view, though a file changed since. A suite the
    /// config does not name is refused.
    #[test]
    fn a_suites_view_is_built_once() {
        let d = tempfile::tempdir().unwrap();
        crate::workspace::t::write(d.path(), &[("src/a.rs", "fn a() {}\n")]);
        let tree = Tree::at(d.path(), vec!["src/a.rs".into()]);
        let cfg = Config::one("rust", crate::preset::Preset::Rust);
        let first = tree.suite(&cfg, "rust").unwrap();
        assert_eq!((first.kind("src/a.rs"), first.totals.prod), (Some(Kind::Source), 1));
        crate::workspace::t::write(d.path(), &[("src/a.rs", "fn a() {}\nfn b() {}\n")]);
        let again = tree.suite(&cfg, "rust").unwrap();
        assert!(std::ptr::eq(first, again));
        assert_eq!(again.source_lines("src/a.rs").map(|l| l.prod), Some(1));
        assert!(tree.suite(&cfg, "go").is_err());
    }

    /// Lines added to a crate reached only through `[dev-dependencies]` are
    /// test lines: no mutant is owed for them; a prod crate's lines are.
    #[test]
    fn a_test_crate_owes_no_mutants() {
        let d = tempfile::tempdir().unwrap();
        crate::measure::t::git(d.path(), &["init", "-q"]);
        crate::workspace::t::workspace(d.path());
        let added: Lines = ["crates/support/src/lib.rs", "crates/core/src/lib.rs"]
            .map(|f| {
                crate::workspace::t::write(d.path(), &[(f, "fn a() {}\n")]);
                (f.to_string(), [(1, "fn a() {}".to_string())].into())
            })
            .into();
        let cfg: Config = toml::from_str("[[suite]]\nname = \"rust\"\npreset = \"rust\"\n").unwrap();
        let got = required(&cfg, &crate::measure::t::tree(d.path()), &added).unwrap();
        assert_eq!(got["rust"].keys().collect::<Vec<_>>(), ["crates/core/src/lib.rs"]);
    }

    /// A file declared `#[cfg(test)] mod x;` is test code, though the change
    /// leaves the declaring file alone: its lines owe no mutants. Only a
    /// prod file's source lines do, not its blanks or `//` comments.
    #[test]
    fn a_test_module_file_owes_no_mutants() {
        let d = tempfile::tempdir().unwrap();
        crate::measure::t::git(d.path(), &["init", "-q"]);
        crate::workspace::t::write(
            d.path(),
            &[
                ("Cargo.toml", "[package]\nname = \"x\"\n"),
                ("src/main.rs", "mod a;\n#[cfg(test)]\nmod fixtures;\nfn main() {}\n"),
                ("src/fixtures.rs", "fn f() {}\n"),
                ("src/a.rs", "// c\n\nfn a() {}\n"),
            ],
        );
        let line = |n: u32, t: &str| (n, t.to_string());
        let added: Lines = [
            ("src/fixtures.rs".to_string(), [line(1, "fn f() {}")].into()),
            ("src/a.rs".to_string(), [line(1, "// c"), line(2, ""), line(3, "fn a() {}")].into()),
        ]
        .into();
        let cfg: Config = toml::from_str("[[suite]]\nname = \"rust\"\npreset = \"rust\"\n").unwrap();
        let got = required(&cfg, &crate::measure::t::tree(d.path()), &added).unwrap();
        assert_eq!(got["rust"], [("src/a.rs".to_string(), [line(3, "fn a() {}")].into())].into());
    }
}
