//! `slimfit.toml`: which suites a repository has and how each is measured.
//! A suite names a preset; any field the preset sets can be overridden.

use crate::fault::{Fault, Faults, fault};
use crate::formats::{CoverageFormat, MutantsFormat, ReachFormat, TestsFormat};
use crate::preset::Preset;
use crate::tools::{BEFORE_MAKE_ENV, BEFORE_REMOVE_ENV, COPY_VCS_ENV, TEST_ARGS_ENV};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const FILE: &str = "slimfit.toml";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_rethink: bool,
    #[serde(rename = "suite")]
    pub suites: Vec<SuiteConfig>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rethink: Vec<crate::rethink::Scope>,
    #[serde(default)]
    pub check: CheckConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckConfig {
    /// Lines by which `uncovered_lines` may fall and still count as
    /// unchanged, so `ratchet` does not lock in a line whose coverage flaps
    /// by timing (docs/adr/0001). `uncovered_lines` bounds nothing.
    pub coverage_slack: u64,
    /// The branch changes land on: a change's lines are those added since
    /// HEAD's merge base with it (`landing::fork` when unset).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The source lines a change may add net, in all suites, without a
    /// growth record (ADR 0012).
    pub growth_allowance: u64,
    /// The branch the record of mutants is held against instead of the
    /// one a change lands on: set, only a change taken
    /// against it owes one, for all HEAD adds since their merge base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mutants_target: Option<String>,
    /// The shell command that makes the tree a change starts from, when it
    /// removes tests (`$SLIMFIT_BEFORE_MAKE` overrides it; unset, `git
    /// worktree add`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_make: Option<String>,
    /// The shell command that removes it once measured
    /// (`$SLIMFIT_BEFORE_REMOVE` overrides it; unset, `git worktree remove`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_remove: Option<String>,
}

impl Default for CheckConfig {
    fn default() -> Self {
        // 50: of slimfit's first 73 landings, the median added 22 source lines net and 21 added more than 50 (ADR 0012).
        Self {
            coverage_slack: 1,
            target: None,
            growth_allowance: 50,
            mutants_target: None,
            before_make: None,
            before_remove: None,
        }
    }
}

impl CheckConfig {
    /// Whether a change taken against `target` owes a record of its
    /// mutants: against `mutants_target` when set, else against any.
    pub fn holds_mutants(&self, target: &str) -> bool {
        self.mutants_target.as_deref().is_none_or(|t| t == target)
    }

    /// The commands that make and remove the tree a change starts from:
    /// each from its environment variable (looked up by `env`), else
    /// slimfit.toml, else git's worktree.
    pub fn before_tree(&self, env: impl Fn(&str) -> Option<String>) -> (String, String) {
        let pick = |var: &str, set: &Option<String>, git: &str| {
            env(var).filter(|c| !c.trim().is_empty()).or_else(|| set.clone()).unwrap_or_else(|| git.to_string())
        };
        (
            pick(BEFORE_MAKE_ENV, &self.before_make, GIT_BEFORE_MAKE),
            pick(BEFORE_REMOVE_ENV, &self.before_remove, GIT_BEFORE_REMOVE),
        )
    }
}

/// Where unset, the tree a change starts from is a worktree of git's own.
const GIT_BEFORE_MAKE: &str = "git worktree prune && git worktree add -q --detach \"$SLIMFIT_TREE\" \"$SLIMFIT_REV\"";
const GIT_BEFORE_REMOVE: &str = "git worktree remove --force \"$SLIMFIT_TREE\"";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuiteConfig {
    pub name: String,
    pub preset: Preset,
    /// Directory of the suite, relative to the repository root.
    #[serde(default = "dot")]
    pub root: String,
    #[serde(flatten)]
    pub overrides: Overrides,
}

#[cfg(test)]
impl Config {
    /// One suite `name` of `preset`, at the repository root.
    pub fn one(name: &str, preset: Preset) -> Config {
        let s = SuiteConfig { name: name.into(), preset, root: dot(), overrides: Overrides::default() };
        Config { suites: vec![s], ..Default::default() }
    }
}

fn dot() -> String {
    ".".into()
}

/// The fields of a suite `slimfit.toml` may set over its preset's, from one
/// list: [`Overrides`] holds those it sets.
macro_rules! overrides {
    ($($field:ident: $type:ty,)*) => {
        #[derive(Debug, Clone, Default, Serialize, Deserialize)]
        pub struct Overrides {
            $(#[serde(skip_serializing_if = "Option::is_none")]
            pub $field: Option<$type>,)*
        }

        impl Overrides {
            /// Sets in `suite` each field it holds.
            fn apply(self, suite: &mut Suite) {
                $(if let Some(v) = self.$field {
                    suite.$field = v;
                })*
            }
        }
    };
}

overrides! {
    setup: String,
    sources: Vec<String>,
    tests: Vec<String>,
    excludes: Vec<String>,
    build_command: String,
    test_command: String,
    test_args: String,
    tests_report: Report<TestsFormat>,
    coverage_report: Report<CoverageFormat>,
    reach_report: Report<ReachFormat>,
    mutants_command: String,
    mutants_report: Report<MutantsFormat>,
    mutants_diff_flag: String,
    mutants_pick_flag: String,
    mutants_tests: MutantTests,
    mutants_memory: u64,
    mutants_copy_vcs: bool,
}

/// Which tests a mutant runs.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MutantTests {
    /// Every test, as the mutation tool runs them.
    All,
    /// Only the tests the test run saw run the mutant's function, each under
    /// a timeout from its own duration (ADR 0007). cargo-mutants under
    /// nextest only, with a `reach_report`; otherwise every test runs.
    Reached,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Report<F> {
    pub format: F,
    /// A path or glob relative to the suite root; `$SLIMFIT_OUT` expands to
    /// the suite's scratch directory.
    pub path: String,
}

/// A suite with its preset applied: everything needed to measure it.
#[derive(Debug, Clone, Serialize)]
pub struct Suite {
    pub name: String,
    pub preset: Preset,
    pub root: String,
    /// A shell line each of its commands runs first, in the same shell (a
    /// repo's own toolchain put on PATH); empty: none. Its tools are looked
    /// for on the PATH it leaves (`doctor::setup_path`).
    pub setup: String,
    pub sources: Vec<String>,
    pub tests: Vec<String>,
    /// Files neither source nor test: vendored, generated, fixtures.
    pub excludes: Vec<String>,
    /// Rust keeps unit tests in `#[cfg(test)] mod` blocks inside source
    /// files, MoonBit in `test` blocks.
    pub inline_tests: bool,
    /// Builds what `test_command` runs, before it, so the test command's CPU
    /// time is the tests' (ADR 0010). Empty: the test command builds, or
    /// records each test's CPU time itself (the Rust preset).
    pub build_command: String,
    pub test_command: String,
    /// Arguments to the test runner, in the shell's syntax, expanded when
    /// a command runs (`tools::TEST_ARGS_ENV`): the Rust preset appends
    /// them to nextest's test run, and to every mutant's; the MoonBit
    /// preset to `moon test` (`--target native`).
    pub test_args: String,
    pub tests_report: Report<TestsFormat>,
    pub coverage_report: Report<CoverageFormat>,
    /// Which tests ran each function, one profile per test; an empty path:
    /// the test run does not record it.
    pub reach_report: Report<ReachFormat>,
    pub mutants_command: String,
    pub mutants_report: Report<MutantsFormat>,
    /// The flag that limits `mutants_command` to the lines a unified diff
    /// adds, given the diff's path (paths in it relative to the suite root):
    /// how `--mutants` runs only the change's mutants (ADR 0006).
    pub mutants_diff_flag: String,
    /// The flag that runs one mutant by name, given once per pick with the
    /// name as an anchored regular expression: how `--mutants <name>...`
    /// runs only the picks (ADR 0008).
    pub mutants_pick_flag: String,
    pub mutants_tests: MutantTests,
    /// The MiB a mutant's tests may hold together before they are ended
    /// (ADR 0025), where a shim runs them.
    pub mutants_memory: u64,
    /// Whether the copy its mutants run in is a git checkout of its files
    /// (`tools::COPY_VCS_ENV`), for tests that read the repo through git:
    /// cargo-mutants' `--copy-vcs`. The MoonBit preset's alone reads it.
    pub mutants_copy_vcs: bool,
}

impl Suite {
    /// Whether its mutation tool lists a change's mutants (`--list --json`
    /// with the diff flag) and runs them by name: no other runs mutants
    /// (ADR 0006, 0008).
    pub fn mutates(&self) -> bool {
        !self.mutants_diff_flag.is_empty() && !self.mutants_pick_flag.is_empty()
    }

    /// Its root as a prefix of repository paths: empty at the root.
    pub fn prefix(&self) -> String {
        if self.root == "." { String::new() } else { format!("{}/", self.root.trim_end_matches('/')) }
    }

    /// The path in the repository of the file its mutation tool calls
    /// `named`, in a mutant's name or beside it: from the suite's root, and
    /// through a `..` where a crate's `[lib] path` climbs out of it.
    pub fn mutated_file(&self, named: &str) -> String {
        format!("{}{}", self.prefix(), crate::workspace::normal(named))
    }

    /// Whether its commands read `test_args` (`tools::TEST_ARGS_ENV`).
    pub fn reads_test_args(&self) -> bool {
        [&self.build_command, &self.test_command, &self.mutants_command].iter().any(|c| c.contains(TEST_ARGS_ENV))
    }
}

impl SuiteConfig {
    pub fn resolve(&self) -> Suite {
        let mut s = Suite { name: self.name.clone(), root: self.root.clone(), ..self.preset.suite() };
        self.overrides.clone().apply(&mut s);
        s
    }
}

/// One suite per project root found among `files`: the shallowest marker of
/// each language wins, nothing nested under a found root of the same
/// language starts a second suite, and a Swift package's root starts no
/// Xcode suite (its tests are the package's).
pub fn detect(files: &[String]) -> Vec<SuiteConfig> {
    let mut found: Vec<(String, Preset)> = Vec::new();
    let marked: Vec<(&str, Preset)> = files.iter().filter_map(|f| Preset::marked_by(f)).collect();
    let mut candidates: Vec<(&str, Preset)> = marked
        .iter()
        .copied()
        .filter(|(dir, p)| *p != Preset::Xcode || !marked.contains(&(dir, Preset::Swift)))
        .filter(|(dir, _)| !dir.split('/').any(|c| c == "node_modules" || c == "testdata"))
        .collect();
    candidates.sort_by_key(|(dir, _)| (dir.matches('/').count() + usize::from(!dir.is_empty()), dir.to_string()));
    for (dir, p) in candidates {
        let nested = found
            .iter()
            .any(|(root, q)| *q == p && (root.is_empty() || dir == root || dir.starts_with(&format!("{root}/"))));
        if !nested {
            found.push((dir.to_string(), p));
        }
    }
    found
        .into_iter()
        .map(|(dir, p)| {
            let lang = toml::Value::try_from(p).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            SuiteConfig {
                name: if dir.is_empty() { lang } else { dir.replace('/', "-") },
                preset: p,
                root: if dir.is_empty() { ".".into() } else { dir },
                overrides: Overrides::default(),
            }
        })
        .collect()
}

/// `slimfit.toml`, or every fault found in it.
pub fn load(repo: &Path) -> Result<Config> {
    let path = repo.join(FILE);
    let text = std::fs::read_to_string(&path).map_err(|e| {
        fault(
            format!("cannot read {} ({e})", path.display()),
            "`slimfit init` writes it (or restore it from git: `git checkout -- slimfit.toml`)",
        )
    })?;
    parse(repo, &text)
}

/// The presets' names as `slimfit.toml` writes them, in a list of prose.
fn presets<'a>(all: impl Iterator<Item = &'a Preset>, conjunction: &str) -> String {
    let names = all.filter_map(|p| toml::Value::try_from(p).ok()?.as_str().map(String::from));
    crate::prose_list(names, conjunction)
}

/// `slimfit.toml`'s text, or every fault found in it; a suite's root is
/// looked for in `repo`.
pub fn parse(repo: &Path, text: &str) -> Result<Config> {
    let cfg: Config = toml::from_str(text).map_err(|e| {
        fault(
            format!("{FILE} is not valid: {}", e.to_string().trim()),
            format!(
                "edit {FILE} where the fault points; each [[suite]] needs name and preset ({}), and may set root",
                presets(Preset::all().iter(), "or")
            ),
        )
    })?;
    let mut faults = Vec::new();
    if cfg.suites.is_empty() {
        faults.push(Fault {
            fault: format!("{FILE} names no [[suite]]"),
            fix: format!("add one: `[[suite]]` with name, preset and root, or delete {FILE} and run `slimfit init`"),
        });
    }
    for (i, s) in cfg.suites.iter().enumerate() {
        // Once per name: at its second suite.
        if cfg.suites[..i].iter().filter(|t| t.name == s.name).count() == 1 {
            faults.push(Fault {
                fault: format!("{FILE}: more than one [[suite]] is named {:?}", s.name),
                fix: format!("rename all but one of the suites named {:?}: each needs its own name", s.name),
            });
        }
        if s.overrides.test_args.is_some() && !s.preset.suite().reads_test_args() {
            let readers = Preset::all().iter().filter(|p| p.suite().reads_test_args());
            faults.push(Fault {
                fault: format!(
                    "{FILE}: suite {:?} sets test_args, which only the {} presets' commands read",
                    s.name,
                    presets(readers, "and")
                ),
                fix: format!(
                    "remove test_args from suite {:?}, or put the arguments in its test_command (which may read \
                     them as ${TEST_ARGS_ENV})",
                    s.name
                ),
            });
        }
        if s.overrides.mutants_copy_vcs == Some(true) && !s.preset.suite().mutants_command.contains(COPY_VCS_ENV) {
            let readers = Preset::all().iter().filter(|p| p.suite().mutants_command.contains(COPY_VCS_ENV));
            faults.push(Fault {
                fault: format!(
                    "{FILE}: suite {:?} sets mutants_copy_vcs, which only the {} preset's mutants read",
                    s.name,
                    presets(readers, "and")
                ),
                fix: format!(
                    "remove mutants_copy_vcs from suite {:?}: its mutants run in a copy that has no git",
                    s.name
                ),
            });
        }
        if !repo.join(&s.root).is_dir() {
            faults.push(Fault {
                fault: format!("{FILE}: suite {:?} has root {:?}, which is no directory", s.name, s.root),
                fix: format!("set root of suite {:?} to its directory, relative to the repository", s.name),
            });
        }
    }
    if faults.is_empty() { Ok(cfg) } else { Err(Faults(faults).into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn detects_one_suite_per_language_root() {
        let found = detect(&files(&[
            "Cargo.toml",
            "crates/a/Cargo.toml",
            "web/tsconfig.json",
            "web/node_modules/x/tsconfig.json",
            "svc/go.mod",
            "testdata/go/go.mod",
        ]));
        let got: Vec<(&str, &str, Preset)> =
            found.iter().map(|s| (s.name.as_str(), s.root.as_str(), s.preset)).collect();
        assert_eq!(
            got,
            vec![("rust", ".", Preset::Rust), ("svc", "svc", Preset::Go), ("web", "web", Preset::Typescript)]
        );
    }

    /// XcodeGen's spec or a project marks an Xcode suite at the directory
    /// holding it, one per root; a Swift package's root is the Swift
    /// preset's alone.
    #[test]
    fn detects_an_xcode_project_beside_no_package() {
        let found = detect(&files(&[
            "project.yml",
            "Calc.xcodeproj/project.pbxproj",
            "tools/Tool.xcodeproj/project.pbxproj",
            "pkg/Package.swift",
            "pkg/Pkg.xcodeproj/project.pbxproj",
            "misc/project.pbxproj",
        ]));
        let got: Vec<(&str, Preset)> = found.iter().map(|s| (s.root.as_str(), s.preset)).collect();
        assert_eq!(got, vec![(".", Preset::Xcode), ("pkg", Preset::Swift)]);
    }

    /// Every fault of slimfit.toml at once, each with its fix.
    #[test]
    fn load_names_every_fault_with_its_fix() {
        let dir = tempfile::tempdir().unwrap();
        let faults = |text: Option<&str>| {
            if let Some(t) = text {
                std::fs::write(dir.path().join(FILE), t).unwrap();
            }
            crate::fault::of(load(dir.path()).unwrap_err())
        };
        let f = faults(None);
        assert!(f[0].fault.starts_with("cannot read") && f[0].fix.starts_with("`slimfit init` writes it"), "{f:?}");
        let f = faults(Some("[[suite]]\nname = \"a\"\npreset = \"cobol\"\n"));
        assert!(f[0].fault.starts_with("slimfit.toml is not valid") && f[0].fault.contains("cobol"), "{f:?}");
        assert!(f[0].fix.contains("preset (rust, go, swift, xcode, kotlin, typescript, python or moonbit)"), "{f:?}");
        let f = faults(Some("suite = []\n"));
        assert!(f[0].fix.starts_with("add one: `[[suite]]`"), "{f:?}");
        let s = |name: &str, root: &str| format!("[[suite]]\nname = \"{name}\"\npreset = \"go\"\nroot = \"{root}\"\n");
        let args = "test_args = \"-v\"\n";
        let vcs = "mutants_copy_vcs = true\n";
        let moon = "[[suite]]\nname = \"m\"\npreset = \"moonbit\"\n";
        let f = faults(Some(
            &[
                s("a", "."),
                s("a", "."),
                s("a", "."),
                s("b", "gone"),
                s("c", ".") + args,
                s("d", ".") + vcs,
                moon.to_owned() + vcs,
            ]
            .concat(),
        ));
        let fixes: Vec<&str> = f.iter().map(|f| f.fix.as_str()).collect();
        assert_eq!(
            fixes,
            [
                "rename all but one of the suites named \"a\": each needs its own name",
                "set root of suite \"b\" to its directory, relative to the repository",
                "remove test_args from suite \"c\", or put the arguments in its test_command (which may read them \
                 as $SLIMFIT_TEST_ARGS)",
                "remove mutants_copy_vcs from suite \"d\": its mutants run in a copy that has no git"
            ]
        );
        std::fs::write(dir.path().join(FILE), s("a", ".")).unwrap();
        assert_eq!(load(dir.path()).unwrap().suites.len(), 1);
    }

    #[test]
    fn overrides_replace_preset_fields() {
        let s: Config = toml::from_str(
            r#"
            [[suite]]
            name = "core"
            preset = "go"
            root = "core"
            test_command = "make test"
            reach_report = { format = "lcov", path = "reach.txt" }
            mutants_tests = "all"
            "#,
        )
        .unwrap();
        let r = s.suites[0].resolve();
        assert_eq!(r.test_command, "make test");
        assert_eq!((r.reach_report.path.as_str(), r.mutants_tests), ("reach.txt", MutantTests::All));
        assert_eq!(r.tests_report.format, TestsFormat::GoTestJson);
        assert_eq!(r.root, "core");
    }
}
