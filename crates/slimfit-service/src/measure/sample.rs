//! An unbiased sample of the mutants of a promotion's range, out of the
//! loop (ADR 0011): the agent that makes a change picks its mutants, so the
//! picks may lean toward what its tests already hold. The sample is drawn at
//! random from the same changes, seeded by the tip it is drawn at, and run
//! as picks run; `report` sets its survival beside the picks'. No bound
//! holds it: `check --sample` runs it, `ratchet` records it.

use super::mutants::{Listed, Stop, list_suite, mutate_picks, stops};
use super::{OUT, Run, Scratch};
use crate::config::Config;
use crate::git;
use crate::landing::{self, Record};
use crate::model::*;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Where the samples are kept, one file per range drawn from.
pub const DIR: &str = ".slimfit/samples";

/// A sample's file in [`DIR`], as the help names it: two ranges may end at
/// one tip, so by where its range starts too. A file of any other name there
/// counts as well: samples were named by their tip alone before.
pub const FILE: &str = ".slimfit/samples/<tip>-<from>.json";

/// How many mutants a sample of N draws, in N: those after the first N
/// replace, in the draw's order, the ones that do not build, all in one run.
pub const DRAWN: usize = 2;

/// What a sample costs, measured on slimfit itself.
pub const COST: &str = "a sample of 5, drawn from 574 mutants of 7 days of changes, took 38.5s wall and 115s CPU (user + sys), its test run included, on a host at load 6-11: one cargo-mutants run of the 10 drawn built 8 (one did not build, 2 more than the sample kept) and skipped 2";

/// A sample: the tip it was drawn at (its seed), the changes it was drawn
/// from, how many mutants they held that no record picked, and each drawn
/// mutant's outcome, per suite.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Sample {
    pub tip: String,
    pub from: String,
    pub pool: usize,
    #[serde(default)]
    pub drawn: BTreeMap<String, Vec<Drawn>>,
    /// Per suite, as [`Mutated::failing_unmutated`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub failing_unmutated: BTreeMap<String, Vec<String>>,
}

/// What a [`Sample`] prints, as the command pages name it.
pub const SAMPLE_HELP: &str = "`tip` (the commit it was drawn at, which seeds the draw), `from` (the commit the \
     changes it was drawn from start at), `pool` (the mutants of those changes no record picked) and `drawn` (per \
     suite, each drawn mutant's `name`, `outcome` and `at`, its `<line>:<column>` counted from its function's first line), and, when there are any, `failing_unmutated` (per suite, as in `mutated`)";

/// A drawn mutant and its outcome (`None`: the run reported none).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Drawn {
    pub name: String,
    pub outcome: Option<MutantStatus>,
    /// Its place in its function ([`super::InFunction::at`]), which a kept
    /// verdict names it by; absent from records before samples kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

impl Sample {
    /// Its path ([`FILE`]) and its text.
    pub fn file(&self) -> Result<(String, String)> {
        Ok((FILE.replace("<tip>", &self.tip).replace("<from>", &self.from), serde_json::to_string_pretty(self)? + "\n"))
    }

    /// The drawn mutants by outcome, a survivor of a suite that is
    /// `equivalent` apart from the rest.
    pub fn counts(&self, equivalent: impl Fn(&str, &Drawn) -> bool) -> MutantCounts {
        let mut c = MutantCounts::default();
        for (suite, d) in self.drawn.iter().flat_map(|(s, ds)| ds.iter().map(move |d| (s.as_str(), d))) {
            match d.outcome {
                Some(MutantStatus::Killed) => c.killed += 1,
                Some(MutantStatus::Survived) if equivalent(suite, d) => c.equivalent += 1,
                Some(MutantStatus::Survived) => c.survived += 1,
                Some(MutantStatus::Unviable) | None => c.unviable += 1,
            }
        }
        c
    }
}

/// A sample, the candidates of the mutants drawn, and those of them the
/// baseline keeps as equivalent (suite, name): what the tasks need.
pub struct Sampled {
    pub sample: Sample,
    pub candidates: Vec<(String, Candidate)>,
    pub equivalent: BTreeSet<(String, String)>,
}

impl Sampled {
    /// Whether drawn mutant `d` of `suite` is kept as equivalent.
    pub fn is_equivalent(&self, suite: &str, d: &Drawn) -> bool {
        self.equivalent.contains(&(suite.to_string(), d.name.clone()))
    }

    /// The drawn mutants by outcome, those kept as equivalent apart.
    pub fn counts(&self) -> MutantCounts {
        self.sample.counts(|s, d| self.is_equivalent(s, d))
    }
}

/// The (suite, name) of each of `candidates` that `kept` keeps as
/// equivalent: the same change at the same place in its function (as
/// `within` finds it now), whose text is unchanged since.
pub fn equivalent(
    candidates: &[(String, Candidate)],
    kept: &[crate::keep::KeptMutant],
    within: impl Fn(&str, &Candidate) -> Option<super::InFunction>,
) -> BTreeSet<(String, String)> {
    (candidates.iter())
        .filter(|(s, c)| within(s, c).is_some_and(|now| kept.iter().any(|k| k.holds(s, &c.name, &now))))
        .map(|(s, c)| (s.clone(), c.name.clone()))
        .collect()
}

/// SplitMix64: a small generator whose sequence the seed alone fixes.
struct SplitMix(u64);

impl SplitMix {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// The order mutants are drawn in from `pool` (suite, candidate) at `tip`:
/// those `picked` names (wherever an edit since moved them) left out, the
/// rest shuffled by a generator seeded by the tip alone. The same tip
/// always draws the same; nobody can draw again for a better result.
pub fn draw(pool: &[(String, Candidate)], picked: &BTreeSet<String>, tip: &str) -> Vec<(String, Candidate)> {
    let picked: BTreeSet<String> = picked.iter().map(|n| unplaced(n)).collect();
    let mut order: Vec<(String, Candidate)> =
        pool.iter().filter(|(_, c)| !picked.contains(&unplaced(&c.name))).cloned().collect();
    order.sort_by(|a, b| (&a.0, &a.1.name).cmp(&(&b.0, &b.1.name)));
    order.dedup_by(|a, b| a.0 == b.0 && a.1.name == b.1.name);
    let mut rng = SplitMix(u64::from_str_radix(&crate::test_shape::fnv(tip), 16).expect("a hash is hex"));
    for i in (1..order.len()).rev() {
        order.swap(i, (rng.next() % (i as u64 + 1)) as usize);
    }
    order
}

/// Refuses a sample drawn over anything but a promotion's range: a repo
/// without `[check] mutants_target` has none, and it is taken against it,
/// or against its base once the promotion has moved `mutants_target` past
/// it: any `--target` HEAD holds, as the picks take it.
pub fn refuse_outside_promotion(repo: &Path, check: &crate::config::CheckConfig, target: Option<&str>) -> Result<()> {
    let Some(base) = &check.mutants_target else {
        return Err(crate::fault::fault(
            "--sample in a repo without [check] mutants_target",
            "the sample runs at a promotion, over its range: a repo that wants it sets `mutants_target` under [check] \
             in slimfit.toml (in factorium, `origin/main`); otherwise run `slimfit check` without `--sample`",
        ));
    };
    let fix = format!(
        "draw it over the promotion's range: `slimfit check --sample <N> --target {base}`, or `--target <its base>` \
         once the promotion has moved {base} past it"
    );
    match target {
        None => Err(crate::fault::fault(format!("--sample without `--target {base}`"), fix)),
        Some(t) if t == base || git::is_ancestor(repo, t, "HEAD") => Ok(()),
        Some(t) => Err(crate::fault::fault(
            format!("--sample with `--target {t}`, not an ancestor of HEAD"),
            format!("the sample draws from the range `<target>..HEAD`, so its target is a commit HEAD holds: {fix}"),
        )),
    }
}

/// The names the records added in `from` → `head` picked, and those `m`
/// ran as picks: none of them is drawn.
fn picked(repo: &Path, from: &str, head: &str, m: &Measurement) -> Result<BTreeSet<String>> {
    let added =
        git::run(repo, &["diff", "--name-only", "--diff-filter=A", "--no-renames", from, head, "--", landing::DIR])?;
    let read = |path: &str| git::run(repo, &["show", &format!("{head}:{path}")]).ok();
    let records = added.lines().filter(|p| p.ends_with(".json")).filter_map(read);
    let records = records.filter_map(|t| serde_json::from_str::<Record>(&t).ok());
    let recorded = records.flat_map(|r| r.picks.into_values().flatten().map(|p| p.name));
    let running = super::mutants::picked(m).into_iter().map(String::from);
    Ok(recorded.chain(running).collect())
}

/// The cache of the last sample run, in `.slimfit/out/`: its `n` and the sample.
const CACHE: &str = "sample.json";

/// The sample run at HEAD over the change `tree` is taken against
/// (`--target`), from the cache: what `ratchet` records. `None` when none
/// was run there, or it drew nothing.
pub fn cached(repo: &Path, tree: &landing::Tree, cfg: &Config) -> Result<Option<Sample>> {
    let cached: Option<(usize, Sample)> =
        std::fs::read_to_string(repo.join(OUT).join(CACHE)).ok().and_then(|t| serde_json::from_str(&t).ok());
    let Some((_, s)) = cached.filter(|(_, s)| s.drawn.values().any(|d| !d.is_empty())) else { return Ok(None) };
    let head = git::run(repo, &["rev-parse", "HEAD"])?.trim().to_string();
    // Read only once a sample is cached: a ratchet with no target finds none.
    let Some(l) = tree.landing(repo, &cfg.check)?.filter(|_| s.tip == head) else { return Ok(None) };
    Ok(Some(s).filter(|s| s.from == l.from))
}

/// Draws `n` viable mutants of the change `tree` is taken against (a
/// promotion's range, `--target`), none a record in it picked nor one `m`
/// ran as a pick, and runs them as picks run, each with its function's
/// tests, on `m`, this tree's test run. A drawn mutant that does not build
/// is replaced by the next in the draw, among `n` × [`DRAWN`] run at once.
/// Cached in `.slimfit/out/` per tip, range and `n`. The drawn mutants
/// `kept` keeps as equivalent are marked so.
pub fn sample(
    repo: &Path,
    tree: &landing::Tree,
    cfg: &Config,
    m: &Measurement,
    n: usize,
    kept: &[crate::keep::KeptMutant],
) -> Result<Sampled> {
    let Some(l) = tree.landing(repo, &cfg.check)? else { anyhow::bail!("a sample is drawn over a change: no target") };
    let head = git::run(repo, &["rev-parse", "HEAD"])?.trim().to_string();
    let cache = repo.join(OUT).join(CACHE);
    let scratch = Scratch::new(repo, false)?;
    let from = l.from.clone();
    eprintln!("slimfit: sampling {n} mutant(s) of the changes from {from} to {head}");
    let mut listed: BTreeMap<String, Listed> = BTreeMap::new();
    for (name, lines) in landing::required(cfg, tree, &l.added)? {
        let out = scratch.0.join("sample");
        listed.insert(
            name.clone(),
            list_suite(repo, &tree.suite(cfg, &name)?.suite, (&from, &l.to), lines, Default::default(), &out)?,
        );
    }
    // A mutant that cannot run without a field deletion beside it is not drawn.
    let pool: Vec<(String, Candidate)> =
        listed.iter().flat_map(|(s, l)| l.alone().into_iter().map(move |c| (s.clone(), c))).collect();
    let order = draw(&pool, &picked(repo, &from, &head, m)?, &head);
    let cached: Option<(usize, Sample)> =
        std::fs::read_to_string(&cache).ok().and_then(|t| serde_json::from_str(&t).ok());
    let sample = match cached.filter(|(k, s)| *k == n && s.tip == head && s.from == from) {
        Some((_, s)) => s,
        None => {
            let s = run(
                tree,
                cfg,
                m,
                &listed,
                &order,
                n,
                Sample { tip: head, from, pool: order.len(), ..Default::default() },
            )?;
            std::fs::write(&cache, serde_json::to_string_pretty(&(n, &s))?)?;
            s
        }
    };
    let drawn: BTreeSet<(&str, &str)> =
        sample.drawn.iter().flat_map(|(s, d)| d.iter().map(move |d| (s.as_str(), d.name.as_str()))).collect();
    let candidates: Vec<(String, Candidate)> =
        order.iter().filter(|(s, c)| drawn.contains(&(s.as_str(), c.name.as_str()))).cloned().collect();
    let equivalent = equivalent(&candidates, kept, |s, c| within(tree, cfg, s, c));
    Ok(Sampled { sample, candidates, equivalent })
}

/// Where candidate `c` of `suite` is in its function, in `tree`.
fn within(tree: &landing::Tree, cfg: &Config, suite: &str, c: &Candidate) -> Option<super::InFunction> {
    let st = tree.suite(cfg, suite).ok()?;
    super::in_function(st.suite.preset, &st.resolver.read(&c.file)?, &c.name)
}

/// Whether the last sample taken in `repo` drew mutant `name`, wherever it
/// is now, in `suite`: two suites' tools may each name a file alike.
pub fn drew(repo: &Path, suite: &str, name: &str) -> bool {
    let text = std::fs::read_to_string(repo.join(OUT).join(CACHE)).unwrap_or_default();
    let Ok((_, sample)) = serde_json::from_str::<(usize, Sample)>(&text) else { return false };
    sample.drawn.get(suite).is_some_and(|ds| ds.iter().any(|d| unplaced(&d.name) == unplaced(name)))
}

/// Whether a mutant's outcome says it built.
fn built(outcome: &Option<MutantStatus>) -> bool {
    matches!(outcome, Some(MutantStatus::Killed | MutantStatus::Survived))
}

/// Runs the first `n` × [`DRAWN`] of `order`, one run per suite, as picks
/// run, and keeps the first `n` in the order that built, with those before
/// them that did not. A run that can stop builds none once `n` drawn before
/// it have built; one that cannot (every test runs: no shim) holds only the
/// first `n`, none replaced.
fn run(
    tree: &landing::Tree,
    cfg: &Config,
    m: &Measurement,
    listed: &BTreeMap<String, Listed>,
    order: &[(String, Candidate)],
    n: usize,
    mut sample: Sample,
) -> Result<Sample> {
    let drawn = &order[..order.len().min(n * DRAWN)];
    let suites: BTreeSet<&String> = drawn.iter().map(|(s, _)| s).collect();
    let mut ran: BTreeMap<usize, Option<MutantStatus>> = BTreeMap::new();
    let repo = tree.wt.head.top.as_path();
    for s in suites {
        let st = tree.suite(cfg, s)?;
        let suite = &st.suite;
        let tested = m.suites.iter().find(|x| &x.suite == s).expect("a measured suite");
        let run = Run::new(repo, suite, repo.join(OUT).join("sample").join(s));
        std::fs::create_dir_all(&run.out)?;
        let stop = stops(suite, tested, &run.out);
        let (ranks, picks): (Vec<usize>, Vec<Pick>) = (drawn.iter().enumerate())
            .filter(|(r, (x, _))| x == s && (stop || *r < n))
            .map(|(r, (_, c))| (r, Pick::new(c.name.clone(), "sampled")))
            .unzip();
        let known = ran.iter().filter(|(_, o)| built(o)).map(|(r, _)| *r).collect();
        let stop = stop.then(|| Stop { viable: n, ranks: ranks.clone(), known });
        let mutated = mutate_picks(&run, &st.resolver, &listed[s], &picks, tested, stop.as_ref())?;
        let mutated = mutated.mutated;
        if !mutated.failing_unmutated.is_empty() {
            sample.failing_unmutated.insert(s.clone(), mutated.failing_unmutated);
        }
        ran.extend(ranks.into_iter().zip(mutated.picks.into_iter().map(|p| p.outcome)));
    }
    let mut viable = 0;
    for (r, outcome) in ran {
        if viable == n {
            break;
        }
        let (s, c) = &drawn[r];
        viable += usize::from(built(&outcome));
        let at = within(tree, cfg, s, c).map(|w| w.at);
        sample.drawn.entry(s.clone()).or_default().push(Drawn { name: c.name.clone(), outcome, at });
    }
    Ok(sample)
}

#[cfg(test)]
mod t {
    use super::*;

    fn pool(n: usize) -> Vec<(String, Candidate)> {
        (0..n)
            .map(|i| {
                let name = format!("src/a.rs:{i}:5: replace f -> u8 with {i}");
                let c = Candidate {
                    name,
                    file: "src/a.rs".into(),
                    line: i as u32,
                    function: "f".into(),
                    replacement: i.to_string(),
                    ..Candidate::default()
                };
                ("rust".to_string(), c)
            })
            .collect()
    }

    fn names(order: &[(String, Candidate)], n: usize) -> Vec<String> {
        order.iter().take(n).map(|(_, c)| c.name.clone()).collect()
    }

    /// The draw is the tip's: the same tip draws the same mutants, whatever
    /// order they were listed in; another tip draws another set. A name a
    /// record picked is never drawn, though an edit above it has since moved it.
    #[test]
    fn the_tip_seeds_the_draw_and_picked_names_are_never_drawn() {
        let p = pool(40);
        let none = BTreeSet::new();
        let a = names(&draw(&p, &none, "aaaa"), 5);
        let mut reversed = p.clone();
        reversed.reverse();
        assert_eq!(names(&draw(&reversed, &none, "aaaa"), 5), a);
        let b = names(&draw(&p, &none, "bbbb"), 5);
        assert_ne!(a.iter().collect::<BTreeSet<_>>(), b.iter().collect::<BTreeSet<_>>(), "{a:?} {b:?}");
        // Every name drawn at "aaaa", picked: none of them is drawn, moved or not.
        let picked: BTreeSet<String> = a
            .iter()
            .enumerate()
            .map(|(i, n)| if i % 2 == 0 { n.clone() } else { n.replacen(":5:", ":9:", 1) })
            .collect();
        let order = draw(&p, &picked, "aaaa");
        assert_eq!(order.len(), 35);
        assert!(order.iter().all(|(_, c)| !a.contains(&c.name)), "{order:?}");
        // Listed twice in a suite, a mutant is drawn once; of the same name in another suite, it is that suite's own.
        let other = p.iter().map(|(_, c)| ("other".to_string(), c.clone()));
        let twice: Vec<_> = p.iter().chain(&p).cloned().chain(other).collect();
        assert_eq!(draw(&twice, &none, "aaaa").len(), 80);
    }

    /// A sample counts what built apart from what did not, or said nothing.
    #[test]
    fn a_sample_counts_its_outcomes() {
        let d = |outcome| Drawn { name: String::new(), outcome, at: None };
        use MutantStatus::*;
        let drawn = vec![d(Some(Killed)), d(Some(Survived)), d(Some(Unviable)), d(None), d(Some(Killed))];
        let s = Sample { drawn: [("rust".to_string(), drawn)].into(), ..Default::default() };
        assert_eq!(s.counts(|_, _| false), MutantCounts { killed: 2, survived: 1, unviable: 2, equivalent: 0 });
        let kept = MutantCounts { killed: 2, survived: 0, unviable: 2, equivalent: 1 };
        assert_eq!(s.counts(|s, d| s == "rust" && d.outcome == Some(Survived)), kept);
    }

    /// A name without its place keeps its file and the change it makes;
    /// its place is its file and line.
    #[test]
    fn a_name_unplaced_keeps_its_file_and_change() {
        assert_eq!(unplaced("src/x:y.rs:12:9: replace >= with < in f"), "src/x:y.rs: replace >= with < in f");
        assert_eq!(unplaced("odd"), "odd");
        assert_eq!(placed("src/x:y.rs:12:9: replace >= with < in f"), Some(("src/x:y.rs", 12, 9)));
        assert_eq!((placed("odd"), placed("a.rs:x:9: f")), (None, None));
    }
}
