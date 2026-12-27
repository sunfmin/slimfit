//! What every measuring command opens first: the repository, its
//! `slimfit.toml` and baseline, and HEAD's working tree, read once; then
//! the tree's measurement, from the cache when it holds one.

use crate::config::Config;
use crate::model::Measurement;
use crate::ratchet::Baseline;
use crate::{config, fault, git, landing, measure, ratchet};
use anyhow::Result;
use std::path::PathBuf;

pub struct Session {
    pub repo: PathBuf,
    pub cfg: Config,
    pub base: Baseline,
    pub tree: landing::Tree,
}

impl Session {
    /// `head`'s repository, with its `slimfit.toml` and baseline, or the
    /// faults of both.
    pub fn open(head: &git::Head) -> Result<Session> {
        Session::of(head, config::load(&head.top))
    }

    /// `head`'s repository with `cfg`, which `init` gives before it is
    /// written; the tree is read now, after any write before it.
    pub fn of(head: &git::Head, cfg: Result<Config>) -> Result<Session> {
        let (cfg, base) = match (cfg, ratchet::load(&head.top)) {
            (Ok(c), Ok(b)) => (c, b),
            (c, b) => {
                return Err(fault::Faults(c.err().into_iter().chain(b.err()).flat_map(fault::of).collect()).into());
            }
        };
        Ok(Session { repo: head.top.clone(), cfg, base, tree: landing::Tree::read(head)? })
    }

    /// `--target` overrides `[check] target`. A ref at or behind
    /// `mutants_target` selects the range held as one mutants record,
    /// with no growth of its own. Naming the usual landing branch explicitly
    /// still checks growth, even if the two refs share a commit.
    pub fn against(mut self, target: Option<String>) -> Session {
        let Some(t) = target else { return self };
        let check = &mut self.cfg.check;
        if check.mutants_target.as_deref().is_some_and(|m| git::is_ancestor(&self.repo, &t, m))
            && landing::fork(&self.repo, check).is_none_or(|(landing, _)| landing != t)
        {
            check.mutants_target = Some(t.clone());
        }
        check.target = Some(t);
        self
    }

    /// The tree's measurement, as `opts` asks for it.
    pub fn measure(&self, opts: measure::Options) -> Result<Measurement> {
        measure::current(&self.repo, &self.tree, &self.cfg, &opts)
    }
}
