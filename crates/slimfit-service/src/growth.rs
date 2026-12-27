//! The change's growth (ADR 0012): the source lines a landing adds net,
//! and the record that justifies growth past `[check] growth_allowance`,
//! judged by a second agent. Each record is a file of its own in
//! `.slimfit/growth/`, named by its contents, as a mutants record is.

use crate::config::Config;
use crate::git;
use crate::landing::{Landing, Tree, by_another, json_files};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use slimfit_core::GrowthArgs;
use std::collections::BTreeMap;
use std::path::Path;

/// Where the growth records are kept, one file each.
pub const DIR: &str = ".slimfit/growth";

/// A record of why a change's growth could not be smaller: the issue it
/// serves, what existing code was weighed for reuse or deletion, and the
/// verdict of a second agent given only the diff: `as_is` with its why, or
/// `cut`, what to cut, and the author's `answer` to it. Who reviewed and who
/// made the change are the caller's word. Their ids must differ.
#[derive(Serialize, Deserialize)]
pub struct Record {
    /// The working tree it was made of: two branches' records differ.
    tree: String,
    /// The source lines the change added net when it was written.
    lines: i64,
    serves: String,
    considered: String,
    reviewer: String,
    author: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    as_is: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<String>,
}

impl Record {
    /// A complete review, whether supplied by the caller or read from disk.
    fn checked(mut self) -> Result<Self, &'static str> {
        for field in [&mut self.tree, &mut self.serves, &mut self.considered, &mut self.reviewer, &mut self.author]
            .into_iter()
            .chain(&mut self.as_is)
            .chain(&mut self.cut)
            .chain(&mut self.answer)
        {
            if field.trim().is_empty() || field.contains(['\r', '\n']) {
                return Err("a growth record with a field that is not one line of nonblank text");
            }
            *field = field.trim().to_owned();
        }
        if !by_another(&self.reviewer, &self.author) {
            return Err("--reviewer is the change's author: a growth record's reviewer is a second agent");
        }
        match (&self.as_is, &self.cut, &self.answer) {
            (Some(_), None, None) | (None, Some(_), Some(_)) => Ok(self),
            _ => Err("a growth record needs either --as-is alone or --cut with --answer"),
        }
    }

    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str::<Self>(text).ok()?.checked().ok()
    }

    pub fn of(args: GrowthArgs, tree: &str, lines: i64) -> Result<Self> {
        let GrowthArgs { serves, considered, reviewer, author, as_is, cut, answer } = args;
        Self { tree: tree.into(), lines, serves, considered, reviewer, author, as_is, cut, answer }
            .checked()
            .map_err(|why| crate::fault::fault(why, JUSTIFY_GROWTH))
    }
}

/// How many growth records there are, by verdict.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct Records {
    pub as_is: usize,
    pub cut: usize,
}

/// What [`Records`] prints, as the command pages name it.
pub const RECORDS_HELP: &str =
    "`as_is` (the reviewer found nothing to cut) and `cut` (it named cuts, which the author did or answered)";

impl Records {
    /// Counts each complete record among `files` (path, text) under [`DIR`]; `None`
    /// when there is none. One that does not read is left out.
    pub fn of<'a>(files: impl Iterator<Item = (&'a str, &'a str)>) -> Option<Records> {
        let mut n: Option<Records> = None;
        for (_, text) in files.filter(|(p, _)| p.starts_with(&format!("{DIR}/")) && p.ends_with(".json")) {
            let Some(r) = Record::read(text) else { continue };
            let n = n.get_or_insert_default();
            if r.cut.is_some() { n.cut += 1 } else { n.as_is += 1 }
        }
        n
    }

    /// The records in the working copy's [`DIR`].
    pub fn read(repo: &Path) -> Result<Records> {
        let files = json_files(repo, DIR)?;
        Ok(Records::of(files.iter().map(|(p, t)| (p.as_str(), t.as_str()))).unwrap_or_default())
    }
}

/// Per suite, the source lines `l` adds net in each touched file whose
/// count changed: its source lines now, less those at `l.from`, both read by
/// today's classifier. One `cat-file`, of the touched files a suite counts.
pub fn grown(repo: &Path, cfg: &Config, tree: &Tree, l: &Landing) -> Result<BTreeMap<String, BTreeMap<String, i64>>> {
    let suites = cfg.suites.iter().map(|s| tree.suite(cfg, &s.name)).collect::<Result<Vec<_>>>()?;
    let counted: Vec<String> =
        l.touched.iter().filter(|f| suites.iter().any(|s| s.kind(f).is_some())).cloned().collect();
    let old = git::files_at(repo, &l.from, &counted)?;
    let mut out = BTreeMap::new();
    for (sc, s) in cfg.suites.iter().zip(&suites) {
        let files: BTreeMap<String, i64> = counted
            .iter()
            .zip(&old)
            .map(|(f, before)| {
                let now = s.source_lines(f).map_or(0, |l| l.prod) as i64;
                (f.clone(), now - before.as_deref().map_or(0, |t| s.prod(f, t)) as i64)
            })
            .filter(|(_, n)| *n != 0)
            .collect();
        if !files.is_empty() {
            out.insert(sc.name.clone(), files);
        }
    }
    Ok(out)
}

/// What clears `unrecorded_growth`: the rule of every change past the allowance.
pub const JUSTIFY_GROWTH: &str = "Cut what you can. Have the director use `ringmaster start` for a second agent, \
     giving it only the goal (`slimfit help reviewer`) and the change's diff (`git diff <landing.from>`); when it \
     answers as-is, `slimfit record-growth --serves \"<the issue>\" --considered \"<the code you weighed reusing or \
     deleting>\" --as-is \"<its why>\" --reviewer <its id> --author <yours>`; when it names cuts, make them (if the \
     change then grows no more than the allowance, no record is due) or answer each, then `slimfit record-growth \
     --serves ... --considered ... --cut \"<what it named>\" --answer \"<what you did, or why not>\" --reviewer <its \
     id> --author <yours>`; then commit .slimfit/growth/ with the change";

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_complete_growth_records_count() {
        let count = |text: &str| Records::of([(".slimfit/growth/r.json", text)].into_iter());
        assert_eq!(count("{"), None);
        let mut record =
            json!({"tree":"t", "lines":0, "serves":"s", "considered":"c", "reviewer":"r", "author":"a", "as_is":"why"});
        let text = record.to_string();
        let paths = [".slimfit/growth/r.json", ".slimfit/growth/r.txt", ".slimfit/mutants/r.json"];
        let records = Records::of(paths.into_iter().map(|p| (p, text.as_str())));
        assert_eq!(records, Some(Records { as_is: 1, cut: 0 }));
        for field in ["tree", "lines", "serves", "considered", "reviewer", "author", "as_is"] {
            let mut bad = record.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert_eq!(count(&bad.to_string()), None, "{bad}");
            for value in [" \t", "a\nb", "a\rb"] {
                bad[field] = json!(value);
                assert_eq!(count(&bad.to_string()), None, "{bad}");
            }
        }
        for extra in [
            json!({"reviewer":" a "}),
            json!({"answer":"done"}),
            json!({"cut":"x"}),
            json!({"cut":"x","answer":"done"}),
        ] {
            let mut bad = record.clone();
            bad.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            assert_eq!(count(&bad.to_string()), None, "{bad}");
        }
        record.as_object_mut().unwrap().remove("as_is");
        for (cut, answer) in
            [(None, Some("done")), (Some("x"), None), (Some(" "), Some("done")), (Some("x"), Some("a\nb"))]
        {
            record["cut"] = json!(cut);
            record["answer"] = json!(answer);
            assert_eq!(count(&record.to_string()), None, "{record}");
        }
    }
}
