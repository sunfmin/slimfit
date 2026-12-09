//! Which crates of a Cargo workspace are test code: a library that other
//! members reach only through `[dev-dependencies]`; a program (a server
//! its tests start) is the code they run, never test code. Cargo's
//! manifests already say so; slimfit reads them rather than ask for a
//! second declaration in `slimfit.toml`.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use toml::{Table, Value};

/// The directories (relative to `root`, `/`-separated) of the workspace
/// members at `root` that some member lists in `[dev-dependencies]` and none
/// in `[dependencies]` or `[build-dependencies]`, and that build no program
/// (no `[[bin]]`, `src/main.rs` or `src/bin/`). Empty when `root/Cargo.toml`
/// is not a workspace, or cannot be read.
pub fn test_crates(root: &Path) -> Vec<String> {
    let Some(manifest) = read(&root.join("Cargo.toml")) else { return vec![] };
    let Some(ws) = manifest.get("workspace").and_then(Value::as_table) else { return vec![] };
    let shared = ws.get("dependencies").and_then(Value::as_table);
    let mut members = members(root, ws);
    if manifest.contains_key("package") {
        members.insert(PathBuf::new());
    }
    let (mut prod, mut dev) = (BTreeSet::new(), BTreeSet::new());
    for m in &members {
        let Some(t) = read(&root.join(m).join("Cargo.toml")) else { continue };
        if is_program(&root.join(m), &t) {
            prod.insert(m.clone());
        }
        for (kind, deps) in dep_tables(&t) {
            for (name, dep) in deps {
                let Some(path) = dep_path(m, name, dep, shared) else { continue };
                if members.contains(&path) {
                    if kind == "dev" { &mut dev } else { &mut prod }.insert(path);
                }
            }
        }
    }
    dev.difference(&prod)
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"))
        .collect()
}

/// Whether a manifest of the workspace at `root`, the root's or a
/// member's, names a path dependency outside `root`: in a dependency table
/// (`[target.<cfg>.*]` ones too), `[workspace.dependencies]`, `[patch.*]`
/// or `[replace]`. cargo-mutants 27 copies `root` and rewrites only the
/// root manifest's own `[dependencies]`, `[patch]` and `[replace]`, so any
/// other such path is missing in its copy unless the copy sits beside
/// `root`. False when `root/Cargo.toml` cannot be read.
pub fn reaches_outside(root: &Path) -> bool {
    !outside(root).is_empty()
}

/// The crates outside `root` (absolute, as is `root`) that its workspace
/// reaches by path, and those they reach in turn, when one of them reaches
/// back into `root`: a copy of `root` alone, beside it or not, would hold a
/// second crate of `root`'s, which those still reach, and cargo refuses the
/// two. Empty when none reaches back.
pub fn reached_back(root: &Path) -> Vec<PathBuf> {
    let mut todo: Vec<PathBuf> = outside(root).iter().map(|p| fold(&root.join(p))).collect();
    let (mut seen, mut back) = (BTreeSet::new(), false);
    while let Some(dir) = todo.pop() {
        if dir.starts_with(root) {
            back = true;
        } else if seen.insert(dir.clone()) {
            let Some(t) = read(&dir.join("Cargo.toml")) else { continue };
            let ws = workspace_of(&dir);
            let shared = ws.as_ref().and_then(|(_, w)| w.get("workspace")?.get("dependencies")?.as_table());
            for (name, dep) in dep_tables(&t).into_iter().flat_map(|(_, deps)| deps) {
                let inherited = || Some(ws.as_ref()?.0.join(shared?.get(name)?.get("path")?.as_str()?));
                let path = match dep.get("path").and_then(Value::as_str) {
                    Some(p) => Some(dir.join(p)),
                    None if dep.get("workspace").and_then(Value::as_bool) == Some(true) => inherited(),
                    None => None,
                };
                todo.extend(path.map(|p| fold(&p)));
            }
        }
    }
    if back { seen.into_iter().collect() } else { Vec::new() }
}

/// The workspace the crate at `dir` is a member of, as cargo looks for
/// it: the nearest directory, `dir` or above, whose manifest has
/// `[workspace]`, and that manifest. A crate's `edition.workspace = true`
/// or `{ workspace = true }` reads it. None for a crate of no workspace.
pub fn workspace_of(dir: &Path) -> Option<(PathBuf, Table)> {
    dir.ancestors()
        .find_map(|d| Some((d.to_path_buf(), read(&d.join("Cargo.toml")).filter(|t| t.contains_key("workspace"))?)))
}

/// The path dependencies of [`reaches_outside`] that leave `root`, each
/// relative to `root`.
fn outside(root: &Path) -> Vec<PathBuf> {
    let Some(manifest) = read(&root.join("Cargo.toml")) else { return Vec::new() };
    let ws = manifest.get("workspace").and_then(Value::as_table);
    let shared = ws.and_then(|ws| ws.get("dependencies")).and_then(Value::as_table);
    let patches = manifest.get("patch").and_then(Value::as_table).into_iter().flat_map(|p| p.values());
    let overrides = patches.chain(manifest.get("replace")).filter_map(Value::as_table).chain(shared);
    let mut paths: Vec<PathBuf> = overrides.flat_map(paths_in).collect();
    let mut members = ws.map(|ws| members(root, ws)).unwrap_or_default();
    members.remove(Path::new(""));
    let manifests = members.into_iter().filter_map(|m| Some((read(&root.join(&m).join("Cargo.toml"))?, m)));
    for (t, m) in std::iter::once((manifest.clone(), PathBuf::new())).chain(manifests) {
        paths.extend(dep_tables(&t).into_iter().flat_map(|(_, deps)| paths_in(deps)).map(|p| m.join(p)));
    }
    paths.retain(|p| leaves(p));
    paths
}

/// `path` with each `x/..` and `.` folded away, as cargo reads a dependency's path:
/// by its text, not by the links it passes.
pub fn fold(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// The `path` of each entry of a dependency table that has one.
fn paths_in(deps: &Table) -> Vec<PathBuf> {
    deps.values().filter_map(|d| d.as_table()?.get("path")?.as_str()).map(PathBuf::from).collect()
}

/// Whether `path`, relative to a directory, is absolute or climbs out of
/// it on the way: `../x` and `a/../../x` do, `a/../x` does not.
pub fn leaves(path: &Path) -> bool {
    let mut depth = 0u32;
    for c in path.components() {
        match c {
            Component::ParentDir if depth == 0 => return true,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => return true,
        }
    }
    false
}

/// Whether the crate at `dir`, its manifest `t`, builds a program.
fn is_program(dir: &Path, t: &Table) -> bool {
    t.get("bin").and_then(Value::as_array).is_some_and(|b| !b.is_empty())
        || dir.join("src/main.rs").is_file()
        || dir.join("src/bin").is_dir()
}

fn read(path: &Path) -> Option<Table> {
    std::fs::read_to_string(path).ok()?.parse().ok()
}

/// `[workspace] members`, globs expanded, less `exclude`: directories with a
/// `Cargo.toml`, relative to `root`.
fn members(root: &Path, ws: &Table) -> BTreeSet<PathBuf> {
    let list = |key: &str| -> Vec<String> {
        ws.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(normal).collect()
    };
    let exclude = list("exclude");
    let mut out = BTreeSet::new();
    for pattern in list("members") {
        let mut dirs = vec![PathBuf::new()];
        for part in pattern.split('/').filter(|p| !p.is_empty()) {
            let Ok(glob) = globset::Glob::new(part) else { return out };
            let glob = glob.compile_matcher();
            dirs = dirs
                .iter()
                .flat_map(|d| {
                    let entries = std::fs::read_dir(root.join(d)).into_iter().flatten().flatten();
                    entries
                        .filter(|e| e.path().is_dir() && glob.is_match(e.file_name()))
                        .map(|e| d.join(e.file_name()))
                        .collect::<Vec<_>>()
                })
                .collect();
        }
        out.extend(dirs.into_iter().filter(|d| root.join(d).join("Cargo.toml").is_file()));
    }
    out.retain(|d| !exclude.iter().any(|e| Path::new(e) == d));
    out
}

/// Each dependency table of a manifest, `[target.<cfg>.*]` ones too, with
/// its kind: "dev", or "prod" for `[dependencies]` and `[build-dependencies]`.
fn dep_tables(t: &Table) -> Vec<(&'static str, &Table)> {
    fn of(t: &Table) -> Vec<(&'static str, &Table)> {
        [
            ("dependencies", "prod"),
            ("build-dependencies", "prod"),
            ("build_dependencies", "prod"),
            ("dev-dependencies", "dev"),
            ("dev_dependencies", "dev"),
        ]
        .iter()
        .filter_map(|(key, kind)| Some((*kind, t.get(*key)?.as_table()?)))
        .collect()
    }
    let mut out = of(t);
    let targets = t.get("target").and_then(Value::as_table);
    for target in targets.into_iter().flat_map(|ts| ts.values()).filter_map(Value::as_table) {
        out.extend(of(target));
    }
    out
}

/// The directory (relative to the workspace root) a dependency of `member`
/// points at with `path`, directly or through `workspace = true`.
fn dep_path(member: &Path, name: &str, dep: &Value, shared: Option<&Table>) -> Option<PathBuf> {
    let dep = dep.as_table()?;
    if let Some(p) = dep.get("path").and_then(Value::as_str) {
        return Some(PathBuf::from(normal(&member.join(p).to_string_lossy())));
    }
    if dep.get("workspace").and_then(Value::as_bool) == Some(true) {
        let p = shared?.get(name)?.as_table()?.get("path")?.as_str()?;
        return Some(PathBuf::from(normal(p)));
    }
    None
}

/// `path` without `.` and with each `x/..` folded away.
pub fn normal(path: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in Path::new(path).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(s) => out.push(s.to_string_lossy().into()),
            _ => {}
        }
    }
    out.join("/")
}

#[cfg(test)]
pub mod t {
    use super::*;

    pub fn write(dir: &Path, files: &[(&str, &str)]) {
        for (f, text) in files {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    /// A workspace with a prod crate, a dev-only test-support crate, and a
    /// crate that is both a dev- and a build-dependency.
    pub fn workspace(dir: &Path) {
        write(
            dir,
            &[
                (
                    "Cargo.toml",
                    "[workspace]\nmembers = [\"crates/*\", \"app\"]\nexclude = [\"crates/old\"]\n\
                     [workspace.dependencies]\nsupport = { path = \"crates/support\" }\n\
                     both = { path = \"crates/both\" }\n",
                ),
                (
                    "app/Cargo.toml",
                    "[package]\nname = \"app\"\n[dependencies]\ncore = { path = \"../crates/core\" }\n\
                     serde = \"1\"\ntokio = { version = \"1\" }\next = { path = \"./../vendor/ext\" }\n[dev-dependencies]\nsupport = { workspace = true }\n\
                     [target.'cfg(unix)'.dev-dependencies]\nboth = { workspace = true }\n",
                ),
                // `both` is a dev-dependency of app and, through `../`, a build-dependency of core: prod.
                (
                    "crates/core/Cargo.toml",
                    "[package]\nname = \"core\"\n[build-dependencies]\nboth = { path = \"../both\" }\n",
                ),
                (
                    "crates/support/Cargo.toml",
                    "[package]\nname = \"support\"\n[dependencies]\ncore = { path = \"../core\" }\n",
                ),
                ("crates/both/Cargo.toml", "[package]\nname = \"both\"\n"),
                // Excluded: its dependency on support counts for nothing.
                (
                    "crates/old/Cargo.toml",
                    "[package]\nname = \"old\"\n[dependencies]\nsupport = { path = \"../support\" }\n",
                ),
            ],
        );
    }

    #[test]
    fn a_member_reached_only_through_dev_dependencies_is_a_test_crate() {
        let d = tempfile::tempdir().unwrap();
        workspace(d.path());
        assert_eq!(test_crates(d.path()), ["crates/support"]);
    }

    /// A program (a `[[bin]]`, `src/main.rs` or `src/bin/`) is the code a
    /// test runs, not test code, though members reach it only through
    /// `[dev-dependencies]`: a server the tests start.
    #[test]
    fn a_program_reached_only_through_dev_dependencies_is_no_test_crate() {
        let d = tempfile::tempdir().unwrap();
        workspace(d.path());
        let probe = "[package]\nname = \"probe\"\n[dev-dependencies]\nserver = { path = \"../server\" }\n\
                     tool = { path = \"../tool\" }\nrunner = { path = \"../runner\" }\n";
        let runner = "[package]\nname = \"runner\"\n[[bin]]\nname = \"r\"\npath = \"run.rs\"\n";
        write(
            d.path(),
            &[
                ("crates/probe/Cargo.toml", probe),
                ("crates/server/Cargo.toml", "[package]\nname = \"server\"\n"),
                ("crates/server/src/main.rs", "fn main() {}\n"),
                ("crates/tool/Cargo.toml", "[package]\nname = \"tool\"\n"),
                ("crates/tool/src/bin/t.rs", "fn main() {}\n"),
                ("crates/runner/Cargo.toml", runner),
            ],
        );
        assert_eq!(test_crates(d.path()), ["crates/support"]);
    }

    /// A path that leaves the workspace's root, in a member's manifest or
    /// the root's `[workspace.dependencies]`, `[patch]` or a target's table;
    /// paths that stay inside, however they climb, do not.
    #[test]
    fn a_path_dependency_outside_the_root_is_found() {
        let d = tempfile::tempdir().unwrap();
        workspace(d.path());
        assert!(!reaches_outside(d.path()), "app's ./../vendor/ext stays inside");
        let outside = [
            ("app/Cargo.toml", "[package]\nname = \"app\"\n[dev-dependencies]\nx = { path = \"../../x\" }\n"),
            ("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n[workspace.dependencies]\nx = { path = \"../x\" }\n"),
            ("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n[patch.crates-io]\nx = { path = \"../x\" }\n"),
            ("Cargo.toml", "[package]\nname = \"a\"\n[target.'cfg(unix)'.dependencies]\nx = { path = \"../x\" }\n"),
            // A path that starts at `.` and climbs, and an absolute one.
            ("Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nx = { path = \"./../x\" }\n"),
            ("Cargo.toml", "[package]\nname = \"a\"\n[dependencies]\nx = { path = \"/x\" }\n"),
        ];
        for (f, text) in outside {
            let d = tempfile::tempdir().unwrap();
            write(
                d.path(),
                &[
                    ("Cargo.toml", "[workspace]\nmembers = [\"app\"]\n"),
                    ("app/Cargo.toml", "[package]\nname = \"app\"\n"),
                ],
            );
            assert!(!reaches_outside(d.path()));
            write(d.path(), &[(f, text)]);
            assert!(reaches_outside(d.path()), "{f}: {text}");
        }
        assert!(!reaches_outside(&d.path().join("missing")));
    }

    /// The crates outside the root are named, each once, only when one of
    /// them, however far along, reaches back into the root.
    #[test]
    fn crates_outside_the_root_are_named_when_one_reaches_back() {
        let d = tempfile::tempdir().unwrap();
        let top = d.path().canonicalize().unwrap();
        let pkg = |name: &str, dep: &str| format!("[package]\nname = \"{name}\"\n[dependencies]\n{dep}\n");
        write(
            &top,
            &[
                ("cli/Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n"),
                ("cli/crates/abi/Cargo.toml", &pkg("abi", "")),
                ("cli/crates/worker/Cargo.toml", &pkg("worker", "m = { path = \"../../../modules/m\" }")),
                ("cli/crates/tool/Cargo.toml", &pkg("tool", "m = { path = \"../../../modules/./m\" }")),
                ("modules/m/Cargo.toml", &pkg("m", "n = { path = \"../n\" }")),
                ("modules/n/Cargo.toml", &pkg("n", "")),
            ],
        );
        let root = top.join("cli");
        assert!(reached_back(&root).is_empty(), "nothing outside reaches cli");
        write(&top, &[("modules/n/Cargo.toml", &pkg("n", "abi = { path = \"../../cli/crates/abi\" }"))]);
        assert_eq!(reached_back(&root), [top.join("modules/m"), top.join("modules/n")]);
        // Back through n's workspace's `[workspace.dependencies]`.
        write(
            &top,
            &[
                (
                    "modules/Cargo.toml",
                    "[workspace]\n[workspace.dependencies]\nabi = { path = \"../cli/crates/abi\" }\n",
                ),
                ("modules/n/Cargo.toml", &pkg("n", "abi = { workspace = true }")),
            ],
        );
        assert_eq!(reached_back(&root), [top.join("modules/m"), top.join("modules/n")]);
        assert_eq!(workspace_of(&top.join("modules/n")).unwrap().0, top.join("modules"));
        // A dependency of that name from a registry is not the workspace's.
        write(&top, &[("modules/n/Cargo.toml", &pkg("n", "abi = { version = \"1\" }"))]);
        assert!(reached_back(&root).is_empty(), "n's abi is a registry's");
        assert!(reached_back(&top.join("missing")).is_empty());
    }

    #[test]
    fn a_single_crate_has_no_test_crates() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), &[("Cargo.toml", "[package]\nname = \"a\"\n[dev-dependencies]\nb = { path = \"b\" }\n")]);
        assert!(test_crates(d.path()).is_empty());
        assert!(test_crates(&d.path().join("missing")).is_empty());
    }
}
