//! Where a suite's mutants run. The mutation tool works in a copy of the
//! suite's root, which is enough until its workspace reaches a crate outside
//! that root: then where the copy is decides whether a mutant builds at all.
//! A run of the tool asks this module for one thing: run it where it must.

use super::Run;
use crate::git;
use crate::preset::Preset;
use anyhow::Result;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where one run of the mutation tool runs, and how it is told so.
pub(super) struct Place<'a> {
    /// The suite's run there: its reports are read from it.
    pub(super) run: Run<'a>,
    flags: &'static str,
    env: Vec<(String, OsString)>,
}

impl<'a> Place<'a> {
    /// The place of `run`'s mutants: a [`tree`] of its own, or the suite's
    /// root, copied by the tool [`beside`] it or wherever the tool does.
    pub(super) fn of(run: &Run<'a>) -> Result<Self> {
        let at = |root| Run { suite: run.suite, root, out: run.out.clone() };
        let mut env = vec![(crate::tools::MUTANT_ENV.into(), "1".into())];
        if let Some(root) = tree(run)? {
            // The test run's target directory: the tree's own would build cold.
            if std::env::var_os("CARGO_TARGET_DIR").is_none() {
                env.push(("CARGO_TARGET_DIR".into(), run.root.join("target").into_os_string()));
            }
            return Ok(Self { run: at(root), flags: " --in-place", env });
        }
        env.extend(beside(run).map(|dir| ("TMPDIR".to_string(), dir.into_os_string())));
        Ok(Self { run: at(run.root.clone()), flags: "", env })
    }

    /// Runs the tool's `command` there, with `env` added, as [`Run::shell`] does.
    pub(super) fn shell(&self, command: &str, env: &[(String, OsString)]) -> Result<(PathBuf, bool)> {
        self.run.shell(&format!("{command}{}", self.flags), "mutants", &[env, &self.env].concat())
    }
}

/// Where cargo-mutants makes its copy of a Rust suite whose workspace has a
/// path dependency outside its root (`../modules/x`): the root's parent, as
/// the suite's own directory resolves it, so the copy sits beside the root
/// and every such path reaches the same crate, at the same path, as the
/// test run built (its build stays warm). None for any other suite, and at
/// the repository's root: slimfit writes nothing outside the repository.
fn beside(run: &Run) -> Option<std::path::PathBuf> {
    let suite = run.suite;
    let wanted = suite.preset == Preset::Rust && suite.root != "." && crate::workspace::reaches_outside(&run.root);
    wanted.then(|| Some(run.root.canonicalize().ok()?.parent()?.to_path_buf())).flatten()
}

/// Where a Rust suite's mutants run when its workspace reaches a crate
/// outside its root that reaches back into it ([`crate::workspace::reached_back`]):
/// in a tree slimfit makes, `tree` in the run's directory, that stands for
/// the repository: the root and each such crate copied at their places (the
/// files git lists, untracked ones it does not ignore, and the root's
/// `Cargo.lock`), and every other entry a link to the repository's own
/// (a workspace's manifest, data a test reads by `../`). Every path there
/// reaches the copy, which cargo-mutants mutates in place. Answers the root
/// in the tree. None for any other suite, and when such a crate is outside
/// the repository.
fn tree(run: &Run) -> Result<Option<PathBuf>> {
    if run.suite.preset != Preset::Rust || run.suite.root == "." {
        return Ok(None);
    }
    let root = run.root.canonicalize()?;
    let reached = crate::workspace::reached_back(&root);
    if reached.is_empty() {
        return Ok(None);
    }
    let top = PathBuf::from(git::run(&root, &["rev-parse", "--show-toplevel"])?.trim());
    let inside: Option<Vec<&Path>> = reached.iter().chain([&root]).map(|d| d.strip_prefix(&top).ok()).collect();
    let Some(copied) = inside else { return Ok(None) };
    let tree = run.out.join("tree");
    let _ = std::fs::remove_dir_all(&tree);
    let mut args = vec!["ls-files", "-z", "-co", "--exclude-standard", "--"];
    args.extend(copied.iter().filter_map(|d| d.to_str()));
    let listed = git::run(&top, &args)?;
    let lock = copied.last().map(|r| r.join("Cargo.lock").to_string_lossy().into_owned());
    for f in listed.split('\0').filter(|f| !f.is_empty()).map(String::from).chain(lock) {
        let (from, to) = (top.join(&f), tree.join(&f));
        let Ok(meta) = from.symlink_metadata() else { continue };
        std::fs::create_dir_all(to.parent().unwrap_or(&tree))?;
        if meta.is_symlink() {
            #[cfg(windows)]
            crate::windows::link(&std::fs::read_link(&from)?, &to, from.is_dir())?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to)?;
        } else if !to.exists() {
            std::fs::copy(&from, &to)?;
        }
    }
    link(&top, &tree, Path::new(""), &copied)?;
    eprintln!(
        "slimfit: {}: a crate outside its root reaches back into it: its mutants run in place in {}",
        run.suite.name,
        tree.display()
    );
    Ok(Some(tree.join(copied[copied.len() - 1])))
}

/// Links into `tree` each entry of directory `at` of the repository at
/// `top` that holds nothing `copied` and not the tree itself; a directory
/// above something copied is made, and its entries linked in turn.
fn link(top: &Path, tree: &Path, at: &Path, copied: &[&Path]) -> Result<()> {
    for e in std::fs::read_dir(top.join(at))?.flatten() {
        let rel = at.join(e.file_name());
        if copied.iter().any(|c| rel.starts_with(c)) || tree.starts_with(top.join(&rel)) {
            continue;
        }
        if copied.iter().any(|c| c.starts_with(&rel)) {
            std::fs::create_dir_all(tree.join(&rel))?;
            link(top, tree, &rel, copied)?;
        } else {
            #[cfg(windows)]
            crate::windows::link(&top.join(&rel), &tree.join(&rel), e.path().is_dir())?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(top.join(&rel), tree.join(&rel))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod t {
    use super::*;
    use crate::config::Suite;

    /// cargo-mutants copies a Rust suite beside its root only when its
    /// workspace reaches outside that root, and never out of the repository.
    #[test]
    fn a_rust_suite_reaching_outside_its_root_is_copied_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().canonicalize().unwrap();
        let ws = "[workspace]\nmembers = [\"core\"]\n";
        crate::workspace::t::write(
            &repo,
            &[
                ("Cargo.toml", "[package]\nname = \"top\"\n[dependencies]\nx = { path = \"../x\" }\n"),
                ("cli/Cargo.toml", ws),
                ("cli/core/Cargo.toml", "[package]\nname = \"core\"\n[dependencies]\nb = { path = \"../../b\" }\n"),
                ("inner/Cargo.toml", ws),
                ("inner/core/Cargo.toml", "[package]\nname = \"core\"\n[dependencies]\nb = { path = \"../b\" }\n"),
            ],
        );
        let at = |root: &str, preset: Preset| {
            let suite = Suite { root: root.into(), ..preset.suite() };
            beside(&Run::new(&repo, &suite, repo.join("out")))
        };
        assert_eq!(at("cli", Preset::Rust), Some(repo.clone()));
        assert_eq!(at(".", Preset::Rust), None, "the repository's root: its parent is outside");
        assert_eq!(at("inner", Preset::Rust), None, "inner/b is inside inner");
        assert_eq!(at("cli", Preset::Go), None);
    }

    /// A Rust suite whose outside crate reaches back into its root runs in
    /// a tree that stands for the repository: the root and that crate
    /// copied (what git lists there, and the root's lockfile), the rest
    /// linked; any other suite runs in none.
    #[test]
    fn a_suite_reached_back_into_runs_in_a_tree_of_its_root_and_what_reaches_back() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().canonicalize().unwrap();
        let pkg = |name: &str, dep: &str| format!("[package]\nname = \"{name}\"\n[dependencies]\n{dep}\n");
        crate::workspace::t::write(
            &repo,
            &[
                (".gitignore", "target/\nCargo.lock\nout/\n"),
                ("cli/Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
                ("cli/Cargo.lock", "# lock\n"),
                ("cli/target/x", ""),
                ("cli/crates/abi/Cargo.toml", &pkg("abi", "")),
                ("cli/crates/worker/Cargo.toml", &pkg("worker", "m = { path = \"../../../modules/m\" }")),
                (
                    "modules/Cargo.toml",
                    "[workspace]\n[workspace.dependencies]\nabi = { path = \"../cli/crates/abi\" }\n",
                ),
                ("modules/m/Cargo.toml", &pkg("m", "abi = { workspace = true }")),
                ("modules/m/src/lib.rs", ""),
                ("modules/other/Cargo.toml", &pkg("other", "")),
                ("domain/data.json", "{}"),
            ],
        );
        crate::measure::t::git(&repo, &["init", "-q"]);
        let at = |root: &str, preset: Preset| {
            let suite = Suite { root: root.into(), ..preset.suite() };
            tree(&Run::new(&repo, &suite, repo.join("out"))).unwrap()
        };
        assert_eq!(at("cli", Preset::Go), None);
        let tree = repo.join("out/tree");
        assert_eq!(at("cli", Preset::Rust), Some(tree.join("cli")));
        let (mut copied, mut linked) = (Vec::new(), Vec::new());
        let mut todo = vec![tree.clone()];
        while let Some(dir) = todo.pop() {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let (p, kind) = (e.path(), e.file_type().unwrap());
                let rel = p.strip_prefix(&tree).unwrap().to_string_lossy().into_owned();
                if kind.is_symlink() {
                    assert_eq!(std::fs::read_link(&p).unwrap(), repo.join(&rel));
                    linked.push(rel);
                } else if kind.is_dir() {
                    todo.push(p);
                } else {
                    copied.push(rel);
                }
            }
        }
        copied.sort();
        linked.sort();
        let want = [
            "cli/Cargo.lock",
            "cli/Cargo.toml",
            "cli/crates/abi/Cargo.toml",
            "cli/crates/worker/Cargo.toml",
            "modules/m/Cargo.toml",
            "modules/m/src/lib.rs",
        ];
        assert_eq!(copied, want);
        assert_eq!(linked, [".git", ".gitignore", "domain", "modules/Cargo.toml", "modules/other"]);
        // Its mutants run there in place, built in the test run's target directory.
        let suite = Suite { root: "cli".into(), ..Preset::Rust.suite() };
        let place = Place::of(&Run::new(&repo, &suite, repo.join("out"))).unwrap();
        place.shell("f() { echo \"$PWD $CARGO_TARGET_DIR $SLIMFIT_MUTANT $*\"; }; f", &[]).unwrap();
        let target = std::env::var("CARGO_TARGET_DIR").unwrap_or(repo.join("cli/target").display().to_string());
        let ran = std::fs::read_to_string(repo.join("out/mutants.log")).unwrap();
        assert_eq!(ran, format!("{} {target} 1 --in-place\n", tree.join("cli").display()));
        crate::workspace::t::write(&repo, &[("modules/m/Cargo.toml", &pkg("m", ""))]);
        assert_eq!(at("cli", Preset::Rust), None, "m no longer reaches back");
    }
}
