//! Review a user problem independently of the change that last touched it.
//! Only a comparison linked to a saved blind design can retire a task.

use crate::config::Config;
use crate::fault::fault;
use crate::landing::{Tree, by_another, file_in};
use crate::model::Measurement;
use crate::session::Session;
use crate::tasks::{Task, TaskKind};
use crate::test_shape::fnv;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use slimfit_core::RethinkArgs;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;

mod discover;
pub(crate) use discover::has_scenario;

const DIR: &str = ".slimfit/rethink";
const FIX: &str = "follow `slimfit help rethink` on the current `slimfit next --kind rethink` task";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Module,
    Feature,
    Repository,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scope {
    scope: Level,
    name: String,
    interface: String,
    files: Vec<String>,
    #[serde(flatten)]
    brief: Brief,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Brief {
    problem: String,
    constraints: String,
    preserve: String,
}

fn local(tree: &Tree, file: &str) -> Option<String> {
    let repo = &tree.wt.head.top;
    let path = repo.join(file);
    if file.starts_with(".slimfit/") || path.is_symlink() || !path.canonicalize().ok()?.starts_with(repo) {
        return None;
    }
    fs::read_to_string(path).ok()
}

impl Scope {
    fn task(&self, tree: &Tree, cfg: &Config, discovery: Option<Value>) -> Result<Task> {
        let Brief { problem, constraints, preserve } = &self.brief;
        let invalid = || {
            fault(
                format!("incomplete or non-local rethink scope {:?}", self.name),
                "give each [[rethink]] a name, interface, problem, constraints, preserve and repository files (see `slimfit help config`)",
            )
        };
        if [&self.name, &self.interface, problem, constraints, preserve].iter().any(|s| s.trim().is_empty()) {
            return Err(invalid());
        }
        if self.files.iter().any(|p| !tree.wt.files.contains(p)) {
            return Err(invalid());
        }
        let mut paths: BTreeSet<_> = self.files.iter().collect();
        if matches!(self.scope, Level::Repository) {
            for suite in &cfg.suites {
                paths.extend(tree.suite(cfg, &suite.name)?.totals.files.keys().filter(|p| !p.starts_with(".slimfit/")));
            }
        }
        let mut files = BTreeMap::new();
        for file in paths {
            files.insert(file, fnv(&local(tree, file).ok_or_else(invalid)?));
        }
        if files.is_empty() {
            return Err(invalid());
        }
        let mut evidence =
            json!({"scope": self.scope, "name": self.name, "interface": self.interface, "brief": self.brief});
        if let Some(why) = discovery {
            evidence["discovery"] = why;
        }
        evidence["facts"] = json!(fnv(&serde_json::to_string(&(&evidence, &files))?));
        let kind = TaskKind::Rethink;
        Ok(Task {
            kind,
            suite: "repository".into(),
            summary: format!("Rethink {} {} through {}", evidence["scope"].as_str().unwrap(), self.name, self.interface),
            files: files.into_keys().cloned().collect(),
            evidence,
            steps: "Follow `slimfit help rethink`. Give a fresh second agent only the blind prompt and evidence.brief. Record its design before revealing this task. Commit only the two review records. Advice only, never implement it or assume user approval.".into(),
            accept: kind.accept().into(),
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Design {
    evidence: Value,
    initiator: String,
    reviewer: String,
    design: String,
}

#[derive(Serialize, Deserialize)]
struct Comparison {
    after: String,
    reviewer: String,
    findings: Vec<Finding>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Verdict {
    Keep,
    AskUser,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    verdict: Verdict,
    reference: String,
    cost: String,
    value: String,
    alternative: String,
    impact: String,
    verify: String,
    counterexample: String,
}

impl Comparison {
    fn complete(&self, d: &Design) -> bool {
        by_another(&d.reviewer, &d.initiator)
            && !d.design.trim().is_empty()
            && self.reviewer == d.reviewer
            && !self.findings.is_empty()
            && self.findings.iter().all(|f| {
                [&f.reference, &f.cost, &f.value, &f.alternative, &f.impact, &f.verify, &f.counterexample]
                    .iter()
                    .all(|s| !s.trim().is_empty())
            })
    }
}

// Read only files git lists under our directory, checking their content names.
// A broken or missing link leaves the task open.
fn records(tree: &Tree) -> BTreeMap<&str, String> {
    tree.wt
        .files
        .iter()
        .filter_map(|file| {
            let name = file.strip_prefix(DIR)?.strip_prefix('/')?.strip_suffix(".json")?;
            let text = crate::records::read(&tree.wt.head.top, file).ok()?;
            (fnv(&text) == name).then_some((file.as_str(), text))
        })
        .collect()
}

pub fn tasks(
    tree: &Tree,
    cfg: &Config,
    measurement: Option<&Measurement>,
    notes: &mut Vec<String>,
) -> Result<Vec<Task>> {
    Ok(scopes(tree, cfg, measurement, notes, &records(tree))?.filter_map(|(open, task)| open.then_some(task)).collect())
}

fn scopes(
    tree: &Tree,
    cfg: &Config,
    measurement: Option<&Measurement>,
    notes: &mut Vec<String>,
    records: &BTreeMap<&str, String>,
) -> Result<impl Iterator<Item = (bool, Task)>> {
    let reviewed: Vec<_> = records
        .values()
        .filter_map(|text| {
            let c: Comparison = serde_json::from_str(text).ok()?;
            let d: Design = serde_json::from_str(records.get(c.after.as_str())?).ok()?;
            c.complete(&d).then_some(d.evidence)
        })
        .collect();
    let mut tasks = Vec::new();
    let mut names = BTreeSet::new();
    for scope in &cfg.rethink {
        if !names.insert(scope.name.trim()) {
            return Err(fault(
                format!("duplicate rethink scope {:?}", scope.name),
                "give each [[rethink]] its own name",
            ));
        }
        tasks.push(scope.task(tree, cfg, None)?);
    }
    if cfg.auto_rethink
        && let Some(m) = measurement
    {
        tasks.extend(discover::tasks(tree, cfg, m, notes));
    }
    Ok(tasks.into_iter().map(move |task| (!reviewed.contains(&task.evidence), task)))
}

pub fn record(s: &Session, args: RethinkArgs, dry_run: bool) -> Result<Value> {
    let RethinkArgs { facts, initiator, reviewer, design, after, findings } = args;
    if !by_another(&reviewer, &initiator) {
        return Err(fault("rethink needs distinct initiator and reviewer ids", FIX));
    }
    let cached = s.cfg.auto_rethink.then(|| crate::measure::cached(&s.repo, &s.tree, &s.cfg)).flatten();
    let records = records(&s.tree);
    let (open, task) = scopes(&s.tree, &s.cfg, cached.as_ref(), &mut Vec::new(), &records)?
        .find(|(_, t)| t.evidence["facts"] == facts)
        .ok_or_else(|| fault("no open rethink task with those facts", FIX))?;
    let (file, next) = match (design, after, findings) {
        (Some(design), None, None) if !design.trim().is_empty() => {
            let d = Design { evidence: task.evidence, initiator, reviewer, design };
            (
                file_in(DIR, &d)?,
                "now give the same reviewer the implementation and callers (see `slimfit help rethink`)",
            )
        }
        (None, Some(after), Some(json)) => {
            let d: Design = records
                .get(after.as_str())
                .and_then(|text| serde_json::from_str(text).ok())
                .ok_or_else(|| fault(format!("{after}: missing or changed blind design"), "preserve any original outside the repo, restore the saved design from git or repeat the original --design command, then retry the comparison"))?;
            let findings = serde_json::from_str(&json).map_err(|e| fault(format!("invalid findings: {e}"), FIX))?;
            let c = Comparison { after, reviewer, findings };
            if d.evidence != task.evidence || d.initiator != initiator || !c.complete(&d) {
                return Err(fault("incomplete comparison or mismatched design, scope or agents", FIX));
            }
            (file_in(DIR, &c)?, "commit the design and comparison only. Leave all proposals for the user to decide.")
        }
        _ => return Err(fault("give a design first, then --after and --findings together", FIX)),
    };
    // A completed scope accepts an exact retry, never a new submission.
    if !open && !records.contains_key(file.0.as_str()) {
        return Err(fault("no open rethink task with those facts", FIX));
    }
    crate::record(&s.repo, dry_run, &file.0, &file.1, next)
}

#[cfg(test)]
mod t {
    use super::*;

    /// Two `[[rethink]]` of one name, spaces aside, are refused: each scope's
    /// task is told apart by its name.
    #[test]
    fn a_scope_name_given_twice_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.rs"), "fn a() {}").unwrap();
        let tree = Tree::at(&dir.path().canonicalize().unwrap(), vec!["a.rs".into()]);
        let scope = |name: &str| Scope {
            scope: Level::Module,
            name: name.into(),
            interface: "a".into(),
            files: vec!["a.rs".into()],
            brief: Brief { problem: "p".into(), constraints: "c".into(), preserve: "k".into() },
        };
        let tasks = |names: &[&str]| {
            let cfg = Config { rethink: names.iter().map(|n| scope(n)).collect(), ..Default::default() };
            tasks(&tree, &cfg, None, &mut Vec::new())
        };
        assert_eq!(tasks(&["a", "b"]).unwrap().len(), 2);
        let faults = crate::fault::of(tasks(&["a", " a "]).unwrap_err());
        assert_eq!(faults[0].fault, r#"duplicate rethink scope " a ""#);
        assert_eq!(faults[0].fix, "give each [[rethink]] its own name");
    }
}
