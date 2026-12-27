//! `slimfit doctor`: how slimfit is set up in a repository and on this
//! host. It reads `slimfit.toml`, the baseline, gate commands and the
//! host, changes nothing, and answers each finding with its fix.

use crate::config::{self, Suite};
use crate::preset::Preset;
use crate::ratchet;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// What `slimfit doctor` can find, each with the fix it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, agent_help::Help)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The repository has no `slimfit.toml`: slimfit is not set up here. Fix: `slimfit init`, timed first (see [costs](help:costs)).
    NoConfig,
    /// `slimfit.toml` cannot be read: every command refuses until it can. Fix: correct it as the finding says.
    BadConfig,
    /// `slimfit.toml` sets a setting slimfit no longer reads, such as `[check] picks_max` (the picker now sizes its picks to the diff, see [the picker](help:picker)): it is accepted and ignored for one release, then refused. Fix: delete the line the finding names.
    RetiredSetting,
    /// There is no `.slimfit/baseline.json`: `slimfit check` has nothing to hold. Fix: `slimfit init` (it keeps `slimfit.toml`).
    NoBaseline,
    /// A gate runs the project's own tests and also `slimfit check`, which is a test run: the tests run twice. A cargo run of only `--test <binary>` targets that every Rust suite's `test_args` leaves out (`-E 'not binary(<binary>)'`) is a set of tests run apart, such as tests that need a program only some hosts have, and is not counted. Fix: take the project's test command out of that gate.
    TestsRunTwice,
    /// A gate or a recorded step runs mutation testing (`--mutants` or a mutation tool). Remove it. Use `ringmaster start` for a second agent to [pick](help:picker) from `slimfit check --mutants`. Run the picks at background priority, then use `slimfit record-mutants` and commit the record. The [gate](help:gate) runs plain `slimfit check`.
    MutantsInGate,
    /// A command mutates the whole codebase with `--all-mutants` or a mutation tool run without a diff. Take it out and run only a second agent's picks on the change, as for `mutants_in_gate`.
    WholeCodebaseMutants,
    /// There is no branch changes land on: `slimfit.toml` sets no `[check] target` and the repository has no `origin/HEAD`, or HEAD has no merge base with the branch here, as in a shallow checkout (see "In CI" in `slimfit check --help`). `check` then cannot hold a change to a record of its mutants, and `--mutants` refuses (see [what the gate holds](help:mutants-scope)). Fix: set `target` under `[check]` to that branch, or `git remote set-head origin --auto`; in a shallow checkout, first fetch the history (`git fetch --unshallow`).
    NoTarget,
    /// The host is busy, by its 1-minute load (see [host load](help:host-load)): what runs now runs slow, so wall times measured now (a gate's, a mutants run's) are high. `test_seconds` is CPU time and rises less, and bounds nothing. Fix: time costs when the host is quiet.
    HostBusy,
    /// A tool a suite's commands run is not installed on this host, or is another build than they need (a turtles that is not the build of our fork slimfit pins): the command that needs it fails. Fix: install it as the finding says.
    ToolMissing,
    /// A suite's `setup` line fails, or ends the shell, in the suite's root: every command of the suite fails with it, and its tools cannot be looked for. Fix: correct the line, or what it runs, as the finding says.
    SetupFails,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    /// The suite it concerns, when it concerns one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suite: Option<String>,
    /// What was found, and where.
    pub what: String,
    /// What to do about it.
    pub fix: String,
}

fn finding(kind: Kind, suite: Option<&str>, what: String, fix: String) -> Finding {
    Finding { kind, suite: suite.map(String::from), what, fix }
}

/// What doctor reads from the host: its load and where its tools are.
#[derive(Debug, Clone, Serialize)]
pub struct Host {
    /// The 1-minute load average.
    pub load: f64,
    pub cores: usize,
    /// The directories searched for tools: PATH, then cargo's own bin
    /// directory (where `cargo install` puts cargo's subcommands).
    #[serde(skip)]
    pub path: Vec<PathBuf>,
    /// The directories searched after those for a suite of a preset.
    #[serde(skip)]
    pub tool_dirs: fn(Preset) -> Vec<PathBuf>,
    /// Whether a Java development kit is installed (Gradle needs one).
    #[serde(skip)]
    pub jdk: bool,
}

/// The 1-minute load per core above which the host is busy.
pub const BUSY: f64 = 0.5;

/// The host's 1-minute load average, and its core count.
#[cfg(windows)]
fn load() -> (f64, usize) {
    // Windows has no one-minute Unix load average. Skip the busy-host advisory.
    (0.0, std::thread::available_parallelism().map_or(1, |n| n.get()))
}

#[cfg(unix)]
fn load() -> (f64, usize) {
    let mut load = [0f64; 3];
    // SAFETY: `load` has room for the 3 samples asked for.
    let n = unsafe { libc::getloadavg(load.as_mut_ptr(), 3) };
    (if n >= 1 { load[0] } else { 0.0 }, std::thread::available_parallelism().map_or(1, |n| n.get()))
}

impl Host {
    pub fn current() -> Host {
        let (load, cores) = load();
        let path = tool_path();
        let jdk = jdk(&path);
        Host { load, cores, path, tool_dirs: Preset::tool_dirs, jdk }
    }
}

/// Whether `exe`'s `--help` prints `text`.
fn helps(exe: &Path, text: &str) -> bool {
    let help = std::process::Command::new(exe).arg("--help").output();
    help.is_ok_and(|o| [o.stdout, o.stderr].iter().any(|b| String::from_utf8_lossy(b).contains(text)))
}

/// Where tools are looked for: PATH, then cargo's own bin directory, where
/// cargo finds its subcommands too.
pub fn tool_path() -> Vec<PathBuf> {
    let mut path: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cargo")));
    path.extend(cargo_home.map(|h| h.join("bin")));
    path
}

/// Where `suite`'s commands find their tools: `path` (PATH, then its
/// preset's `tool_dirs`) as its `setup` leaves it, run with `sh` in `root`.
/// A setup that fails, or ends the shell, is a fault naming it.
pub fn setup_path(suite: &Suite, root: &Path, path: Vec<PathBuf>) -> anyhow::Result<Vec<PathBuf>> {
    if suite.setup.trim().is_empty() {
        return Ok(path);
    }
    // Printed last, after what the setup prints itself.
    const LEFT: &str = "slimfit-setup-left-PATH=";
    #[cfg(unix)]
    let (sh, show) = ("/bin/sh", "\"$PATH\"");
    #[cfg(windows)]
    let (sh, show) = ("sh", "\"$(cygpath -wp \"$PATH\")\"");
    let out = std::process::Command::new(sh)
        .arg("-c")
        .arg(format!("{{ {}\n}} || exit $?\nprintf '\\n{LEFT}%s' {show}", suite.setup))
        .current_dir(root)
        .env("PATH", std::env::join_paths(&path)?)
        // As in the suite's own commands.
        .env_remove(crate::landing::MERGED_ONTO)
        .stdin(std::process::Stdio::null())
        .output()?;
    let said = String::from_utf8_lossy(&out.stdout);
    if let Some((_, left)) = said.rsplit_once(LEFT).filter(|_| out.status.success()) {
        return Ok(std::env::split_paths(left).collect());
    }
    let (name, setup, at, status) = (&suite.name, &suite.setup, root.display(), out.status);
    let printed = [said.as_ref(), &String::from_utf8_lossy(&out.stderr)].concat();
    let fix = format!("fix the suite's `setup` in {} or what it runs, until it exits 0 in its root", config::FILE);
    Err(crate::fault::fault(
        format!("the {name} suite's setup `{setup}` failed in {at} ({status}); it printed:\n{}", printed.trim_end()),
        fix,
    ))
}

#[cfg(windows)]
pub fn find(path: &[PathBuf], exe: &str) -> Option<PathBuf> {
    path.iter()
        .flat_map(|dir| ["", ".exe", ".cmd", ".bat"].map(|ext| dir.join(format!("{exe}{ext}"))))
        .find(|file| file.is_file())
}

#[cfg(unix)]
pub fn find(path: &[PathBuf], exe: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    path.iter()
        .map(|d| d.join(exe))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// A JDK: `$JAVA_HOME/bin/java`, one macOS knows of, or a `java` on PATH
/// other than macOS's stub, which only offers to install one.
fn jdk(path: &[PathBuf]) -> bool {
    let mut dirs: Vec<PathBuf> = std::env::var_os("JAVA_HOME").map(|h| Path::new(&h).join("bin")).into_iter().collect();
    dirs.extend_from_slice(path);
    let java_home = Path::new("/usr/libexec/java_home");
    find(&dirs, "java").is_some_and(|j| j != Path::new("/usr/bin/java"))
        || java_home.exists()
            && std::process::Command::new(java_home)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
}

/// A tool a preset's commands run: found by `needle` in a command line.
struct Tool {
    needle: &'static str,
    /// The executable that must be found; `None`: a JDK.
    exe: Option<&'static str>,
    /// What the executable's `--help` must print, where the preset needs
    /// one build of it.
    help: Option<&'static str>,
    install: &'static str,
}

/// A tool any build of which runs what the preset runs.
const fn tool(needle: &'static str, exe: Option<&'static str>, install: &'static str) -> Tool {
    Tool { needle, exe, help: None, install }
}

/// Go, for its tests and the mutator its preset builds (`go.mod`'s version or later).
const GO_INSTALL: &str = "`brew install go`";
/// Swift, for its tests and the mutator its preset compiles.
const SWIFT_INSTALL: &str = "install Xcode, or a Swift toolchain from swift.org";
/// Xcode, for an Xcode project's tests: Command Line Tools have no `xcodebuild`.
const XCODE_INSTALL: &str = "install Xcode from the App Store, then `xcode-select -s /Applications/Xcode.app`";

const TOOLS: &[Tool] = &[
    tool("cargo ", Some("cargo"), "install Rust: `curl https://sh.rustup.rs -sSf | sh`"),
    tool("cargo llvm-cov", Some("cargo-llvm-cov"), "`cargo install cargo-llvm-cov --locked`"),
    tool("nextest", Some("cargo-nextest"), "`cargo install cargo-nextest --locked`"),
    tool("cargo mutants", Some("cargo-mutants"), "`cargo install cargo-mutants --locked`"),
    tool("go test", Some("go"), GO_INSTALL),
    // The Go preset's mutator, built from source (ADR 0018).
    tool("go build", Some("go"), GO_INSTALL),
    tool("swift test", Some("swift"), SWIFT_INSTALL),
    // The Swift preset's mutator, compiled from source (ADR 0020).
    tool("swiftc ", Some("swiftc"), SWIFT_INSTALL),
    tool("xcodebuild ", Some("xcodebuild"), XCODE_INSTALL),
    tool("npx ", Some("npx"), "install Node.js: `brew install node`"),
    tool("uv run", Some("uv"), "`brew install uv`"),
    tool("moon ", Some("moon"), "install MoonBit: `curl -fsSL https://cli.moonbitlang.com/install/unix.sh | bash`"),
    // The MoonBit preset's mutants tool: the pinned build of our fork, as its driver checks (ADR 0023).
    Tool { help: Some(crate::tools::TURTLES_BUILD), ..tool("turtles", Some("turtles"), "`moon install {TURTLES}`") },
    tool("gradlew", None, "`brew install openjdk@21`, then set `JAVA_HOME` to it"),
];

/// Lines of a gate that run a project's tests (other than `slimfit check`).
const TEST_RUNNERS: &[&str] = &[
    "cargo test",
    "cargo nextest",
    "cargo llvm-cov",
    "go test",
    "swift test",
    "gradlew test",
    "gradle test",
    "vitest",
    "jest",
    "npm test",
    "npm run test",
    "pnpm test",
    "yarn test",
    "bun test",
    "pytest",
    "moon test",
];

/// What follows `cargo llvm-cov` on a line that runs no test: it prints the
/// environment, reports or cleans what an earlier run left.
const LLVM_COV_NO_RUN: &[&str] = &["show-env", "report", "clean"];

/// The words of a shell line, its quotes and punctuation left out.
fn words(line: &str) -> Vec<&str> {
    line.split(|c: char| c.is_whitespace() || "\"'`$();|&".contains(c)).filter(|w| !w.is_empty()).collect()
}

/// The test runner `line` runs tests with, if it does: a runner named with
/// `--no-run` only builds, one with `--doc` runs only doctests (which no
/// preset runs), and `cargo llvm-cov show-env` (or `report`, `clean`) runs
/// nothing.
fn runs_tests(line: &str) -> Option<&'static str> {
    let words = words(line);
    if words.contains(&"--no-run") || words.contains(&"--doc") {
        return None;
    }
    let llvm_cov = words.windows(2).position(|w| w == ["cargo", "llvm-cov"]);
    if llvm_cov.and_then(|i| words.get(i + 2)).is_some_and(|w| LLVM_COV_NO_RUN.contains(w)) {
        return None;
    }
    TEST_RUNNERS.iter().find(|r| line.contains(*r)).copied()
}

/// cargo's flags that pick targets other than `--test <binary>`.
const OTHER_TARGETS: &[&str] =
    &["--lib", "--bins", "--bin", "--tests", "--all-targets", "--example", "--examples", "--bench", "--benches"];

/// Whether `line` is a cargo test run of only `--test <binary>` targets that
/// every Rust suite's `test_args` excludes (`not binary(<binary>)`): tests
/// the gate runs apart from `slimfit check`, not a second run of them.
fn run_apart(line: &str, suites: &[Suite]) -> bool {
    let words = words(line);
    let mut binaries = Vec::new();
    for (i, w) in words.iter().enumerate() {
        if *w == "--test" {
            binaries.extend(words.get(i + 1));
        } else if let Some(b) = w.strip_prefix("--test=") {
            binaries.push(b);
        }
    }
    let rust: Vec<&Suite> = suites.iter().filter(|s| s.preset == Preset::Rust).collect();
    let excludes = |s: &Suite, b: &str| {
        let args: String = s.test_args.chars().filter(|c| !c.is_whitespace()).collect();
        args.contains(&format!("notbinary({b})")) || args.contains(&format!("notbinary(={b})"))
    };
    !binaries.is_empty()
        && !rust.is_empty()
        && !words.iter().any(|w| OTHER_TARGETS.contains(w))
        && binaries.iter().all(|b| rust.iter().all(|s| excludes(s, b)))
}

/// What in a gate's line is mutation testing.
const MUTATION: &[&str] = &["--mutants", "cargo mutants", "stryker", "pitest", "gremlins", "muter run"];

/// A line that mutates the whole codebase: `--all-mutants`, or a mutation
/// tool run without slimfit and without a diff to limit it.
fn whole_codebase(line: &str) -> bool {
    line.contains("--all-mutants")
        || (!line.contains("slimfit") && !line.contains("--in-diff") && MUTATION[1..].iter().any(|m| line.contains(m)))
}

/// Every finding, in the order to fix them: setup first, then gates, the
/// baseline, the host and its tools.
pub fn diagnose(repo: &Path, host: &Host) -> Vec<Finding> {
    let mut out = Vec::new();
    let suites: Vec<Suite> = if !repo.join(config::FILE).exists() {
        out.push(finding(
            Kind::NoConfig,
            None,
            format!("no {}: slimfit is not set up in this repository", config::FILE),
            "time it first (`slimfit help costs`), then `slimfit init`".into(),
        ));
        let files = crate::git::open(repo).and_then(|h| crate::git::worktree(&h)).map(|w| w.files).unwrap_or_default();
        config::detect(&files).iter().map(|s| s.resolve()).collect()
    } else {
        match config::load(repo) {
            Ok(c) => {
                out.extend(retired(repo));
                out.extend(no_target(repo, &c));
                c.suites.iter().map(|s| s.resolve()).collect()
            }
            Err(e) => {
                out.push(finding(
                    Kind::BadConfig,
                    None,
                    format!("{e:#}"),
                    format!("correct {} as the error says; `slimfit help config` shows its fields", config::FILE),
                ));
                Vec::new()
            }
        }
    };
    out.extend(gates(repo, &suites));
    if repo.join(config::FILE).exists() {
        match ratchet::load(repo) {
            Ok(_) if repo.join(ratchet::FILE).exists() => {}
            Ok(_) => out.push(finding(
                Kind::NoBaseline,
                None,
                format!("no {}: `slimfit check` holds nothing", ratchet::FILE),
                format!("`slimfit init` (it keeps {}), then commit the baseline", config::FILE),
            )),
            Err(e) => out.push(finding(
                Kind::NoBaseline,
                None,
                format!("{e:#}"),
                format!("restore {} from git, or `slimfit init` to write it again", ratchet::FILE),
            )),
        }
    }
    let busy = host.cores as f64 * BUSY;
    if host.load > busy {
        out.push(finding(
            Kind::HostBusy,
            None,
            format!("the 1-minute load is {:.1} on {} cores: anything run now runs slow", host.load, host.cores),
            format!("time a gate or a mutants run when `uptime`'s load is below {busy}"),
        ));
    }
    out.extend(tools(repo, &suites, host));
    out
}

/// Check the repository's gate script even without a legacy command list.
/// A recorded entry can name a script of its own, one level deep.
fn gates(repo: &Path, suites: &[Suite]) -> Vec<Finding> {
    let t = std::fs::read_to_string(repo.join("factorium.toml"))
        .ok()
        .and_then(|text| toml::from_str::<toml::Table>(&text).ok())
        .unwrap_or_default();
    let mut out = Vec::new();
    let steps = t.get("idle").and_then(|i| i.get("steps")).and_then(|s| s.as_array()).cloned().unwrap_or_default();
    for (i, step) in steps.iter().filter_map(|s| s.as_str()).enumerate() {
        let lines = run_by(repo, &format!("factorium.toml [idle] steps[{i}]"), step);
        out.extend(mutation(&lines, "in a legacy step outside the change"));
    }
    let mut gates = Vec::new();
    if let Some(toml::Value::Table(gate)) = t.get("gate") {
        for (key, entry) in gate {
            if let Some(entry) = entry.as_str() {
                gates.push((key.as_str(), format!("factorium.toml [gate] {key}"), entry));
            }
        }
    }
    if repo.join("gate.sh").is_file()
        && !gates.iter().any(|(_, _, cmd)| cmd.split_whitespace().any(|w| w.trim_start_matches("./") == "gate.sh"))
    {
        gates.push(("gate.sh", "gate.sh".into(), "./gate.sh"));
    }
    for (key, at, entry) in gates {
        let lines = run_by(repo, &at, entry);
        out.extend(mutation(&lines, &format!("in the `{key}` gate, holding up every landing")));
        let checks = lines.iter().any(|(_, l)| l.contains("slimfit check"));
        for (place, line) in lines.iter().filter(|(_, l)| !l.contains("slimfit")) {
            if checks
                && !run_apart(line, suites)
                && let Some(r) = runs_tests(line)
            {
                out.push(finding(
                    Kind::TestsRunTwice,
                    None,
                    format!(
                        "the `{key}` gate ({at}) runs `slimfit check` and also `{r}` at {place}: the tests run twice"
                    ),
                    format!("take `{line}` out of {place}: `slimfit check` is that test run"),
                ));
            }
        }
    }
    out
}

/// The lines `entry` (written at `at`) runs, each with where it is written:
/// itself, and the lines of each repository script it names (not the
/// scripts those name), comments left out.
fn run_by(repo: &Path, at: &str, entry: &str) -> Vec<(String, String)> {
    let mut lines = vec![(at.to_string(), entry.to_string())];
    for word in entry.split_whitespace() {
        let p = repo.join(word.trim_start_matches("./"));
        if word.contains(['/', '.']) && p.is_file() {
            let script = std::fs::read_to_string(&p).unwrap_or_default();
            let name = word.trim_start_matches("./");
            lines.extend(
                script
                    .lines()
                    .enumerate()
                    .filter(|(_, l)| !l.trim_start().starts_with('#'))
                    .map(|(i, l)| (format!("{name}:{}", i + 1), l.trim().to_string())),
            );
        }
    }
    lines
}

/// A finding for each of `lines` (run `how`, in a gate or a recorded step) that
/// runs mutants: one that mutates the whole codebase is named as that.
fn mutation(lines: &[(String, String)], how: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    for (place, line) in lines {
        let fix = format!("take `{line}` out of {place}. Then {}", ratchet::PICK_THE_MUTANTS);
        if whole_codebase(line) {
            let what = format!("{place} mutates the whole codebase: `{line}`");
            out.push(finding(Kind::WholeCodebaseMutants, None, what, fix));
        } else if MUTATION.iter().any(|m| line.contains(m)) {
            let what = format!("{place} runs mutation testing {how}: `{line}`");
            out.push(finding(Kind::MutantsInGate, None, what, fix));
        }
    }
    out
}

/// A finding when a suite runs mutants but no branch to land on is found.
/// Settings slimfit no longer reads, by table and key, each with why.
const RETIRED: &[(&str, &str, &str)] =
    &[("check", "picks_max", "picks have no cap: the picker sizes them to the diff (`slimfit help picker`)")];

/// A finding per retired setting `slimfit.toml` still sets, naming its line.
fn retired(repo: &Path) -> Vec<Finding> {
    let text = std::fs::read_to_string(repo.join(config::FILE)).unwrap_or_default();
    let Ok(toml) = text.parse::<toml::Table>() else { return vec![] };
    let set = |table: &str, key: &str| toml.get(table).and_then(|t| t.get(key)).is_some();
    let line = |key: &str| text.lines().position(|l| l.trim_start().starts_with(key)).map_or(0, |i| i + 1);
    RETIRED
        .iter()
        .filter(|(table, key, _)| set(table, key))
        .map(|(table, key, why)| {
            finding(
                Kind::RetiredSetting,
                None,
                format!("{}:{}: [{table}] {key} is no longer read: {why}", config::FILE, line(key)),
                format!("delete that line from {}", config::FILE),
            )
        })
        .collect()
}

fn no_target(repo: &Path, cfg: &config::Config) -> Vec<Finding> {
    let mutates = cfg.suites.iter().any(|s| s.resolve().mutates());
    let target = crate::landing::DEFAULT_TARGET;
    // Outside git (a bare directory) there is no branch to ask about.
    if !mutates || !repo.join(".git").exists() || crate::landing::fork(repo, &cfg.check).is_some() {
        return vec![];
    }
    let what = match &cfg.check.target {
        Some(t) => format!("slimfit.toml's [check] target {t} shares no commit with HEAD"),
        None => format!("slimfit.toml sets no [check] target and there is no {target}"),
    };
    vec![finding(
        Kind::NoTarget,
        None,
        format!("{what}: `check` cannot hold the change to a record of its mutants, and `--mutants` refuses"),
        "set `target` under [check] in slimfit.toml to the branch changes land on (e.g. \"origin/main\"), or \
         `git remote set-head origin --auto`"
            .into(),
    )]
}

fn tools(repo: &Path, suites: &[Suite], host: &Host) -> Vec<Finding> {
    let mut out = Vec::new();
    for s in suites {
        let mut seen = Vec::new();
        let path = [host.path.clone(), (host.tool_dirs)(s.preset)].concat();
        let path = match setup_path(s, &repo.join(&s.root), path) {
            Ok(p) => p,
            Err(e) => {
                let f = crate::fault::of(e).remove(0);
                out.push(finding(Kind::SetupFails, Some(&s.name), f.fault, f.fix));
                continue;
            }
        };
        let commands = [
            (&s.build_command, "build command"),
            (&s.test_command, "test command"),
            (&s.mutants_command, "mutants command"),
        ];
        for (command, what) in commands {
            for t in TOOLS.iter().filter(|t| command.contains(t.needle)) {
                let name = t.exe.unwrap_or("a JDK");
                if seen.contains(&name) {
                    continue;
                }
                let exe = t.exe.and_then(|e| find(&path, e));
                let lacks = match (&exe, t.help) {
                    (None, _) if t.exe.is_some() || !host.jdk => "is not installed",
                    (Some(e), Some(build)) if !helps(e, build) => {
                        &format!("is another build (no `{build}` in its `--help`)")
                    }
                    _ => continue,
                };
                seen.push(name);
                out.push(finding(
                    Kind::ToolMissing,
                    Some(&s.name),
                    format!("{name} {lacks}: the {} suite's {what} runs it", s.name),
                    t.install.replace("{TURTLES}", crate::tools::TURTLES),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::t::git;
    use crate::model::Metrics;
    use crate::ratchet::Baseline;

    /// A directory with a Rust suite, a baseline and `files` as written.
    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let empty = ratchet::render(&Baseline::default()).unwrap();
        let mut all = vec![(config::FILE, "[[suite]]\nname = \"rust\"\npreset = \"rust\"\n")];
        if !files.iter().any(|(f, _)| *f == ratchet::FILE) {
            all.push((ratchet::FILE, &empty));
        }
        all.extend_from_slice(files);
        for (f, text) in all {
            let p = dir.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    /// A directory holding every tool.
    fn every_tool() -> tempfile::TempDir {
        let bin = tempfile::tempdir().unwrap();
        for t in TOOLS.iter().filter_map(|t| t.exe) {
            install(bin.path(), t);
        }
        // The pinned build of our fork of turtles, which its help names.
        let turtles = bin.path().join("turtles");
        std::fs::write(&turtles, format!("#!/bin/sh\necho '{}'\n", crate::tools::TURTLES_BUILD)).unwrap();
        bin
    }

    /// An idle host with a JDK and the tools in `bin`.
    fn host(bin: &tempfile::TempDir) -> Host {
        Host { load: 0.5, cores: 8, path: vec![bin.path().into()], tool_dirs: |_| vec![], jdk: true }
    }

    fn install(bin: &Path, exe: &str) {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        let p = bin.join(exe);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn kinds(f: &[Finding]) -> Vec<Kind> {
        f.iter().map(|f| f.kind).collect()
    }

    fn measured() -> String {
        let b = Baseline { suites: [("rust".to_string(), Metrics::default())].into(), ..Baseline::default() };
        serde_json::to_string(&b).unwrap()
    }

    /// A set-up repository on an idle host with its tools: nothing to fix.
    /// slimfit's own setup is one such.
    #[test]
    fn a_sound_setup_has_no_findings() {
        let r = repo(&[(ratchet::FILE, &measured())]);
        assert_eq!(diagnose(r.path(), &host(&every_tool())), vec![]);
        let own = &Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let found = diagnose(own, &host(&every_tool()));
        assert!(!found.iter().any(|f| matches!(f.kind, Kind::TestsRunTwice | Kind::MutantsInGate)), "{found:#?}");
    }

    /// With no `slimfit.toml`, the tools are those of the suites `init` would detect.
    #[test]
    fn no_config_says_init_and_names_the_detected_suites_tools() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("go.mod"), "module x\n").unwrap();
        crate::git::run(dir.path(), &["init", "-q"]).unwrap();
        let bin = every_tool();
        std::fs::remove_file(bin.path().join("go")).unwrap();
        let f = diagnose(dir.path(), &host(&bin));
        assert_eq!(kinds(&f), vec![Kind::NoConfig, Kind::ToolMissing], "{f:#?}");
        assert!(f[0].fix.contains("slimfit init") && f[1].what.starts_with("go is not"), "{f:#?}");
    }

    #[test]
    fn a_bad_config_or_no_baseline_is_named() {
        let r = repo(&[(config::FILE, "[[suite]]\nname = 1\n")]);
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::BadConfig]);
        let r = repo(&[]);
        std::fs::remove_file(r.path().join(ratchet::FILE)).unwrap();
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::NoBaseline]);
        assert!(f[0].fix.contains("slimfit init"), "{f:#?}");
        let r = repo(&[(ratchet::FILE, "not json")]);
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::NoBaseline]);
        assert!(f[0].what.contains(ratchet::FILE) && f[0].fix.contains("restore"), "{f:#?}");
    }

    #[test]
    fn a_gate_script_needs_no_command_list() {
        let r = repo(&[("gate.sh", "slimfit check\n")]);
        let tools = every_tool();
        let host = host(&tools);
        assert_eq!(diagnose(r.path(), &host), vec![]);
        std::fs::write(r.path().join("gate.sh"), "cargo test\nslimfit check --mutants\n").unwrap();
        let f = diagnose(r.path(), &host);
        assert_eq!(kinds(&f), [Kind::MutantsInGate, Kind::TestsRunTwice]);
        assert!(f[0].what.contains("gate.sh:2") && f[1].what.contains("gate.sh:1"), "{f:#?}");
    }

    /// The gate's script runs `cargo test` and `slimfit check`: the fix
    /// names that line of the script. Comments and other gates don't count.
    #[test]
    fn a_gate_running_tests_and_check_runs_them_twice() {
        let r = repo(&[
            ("factorium.toml", "[gate]\nfast = \"./gate.sh\"\nfast_limit = 600\nslow = \"cargo test\"\n"),
            (
                "gate.sh",
                "#!/bin/sh\n# cargo test is slimfit check's\ncargo fmt --check\ncargo test --workspace\nslimfit check\n",
            ),
        ]);
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::TestsRunTwice], "{f:#?}");
        assert!(f[0].fix.contains("`cargo test --workspace` out of gate.sh:4"), "{f:#?}");
    }

    /// A line that only builds the tests (`--no-run`), only prints
    /// llvm-cov's environment or runs only doctests (`--doc`, which the
    /// Rust preset's nextest never runs) runs no test twice, beside
    /// `slimfit check`; a `cargo llvm-cov nextest` still does.
    #[test]
    fn a_gate_building_tests_beside_check_runs_them_once() {
        let script = "#!/bin/sh\neval \"$(cargo llvm-cov show-env --sh)\"\ncargo nextest run --workspace --no-run\ncargo test --no-run\ncargo test -p x --doc --quiet\nslimfit check\n";
        let r = repo(&[("factorium.toml", "[gate]\nfast = \"./gate.sh\"\n"), ("gate.sh", script)]);
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![], "{f:#?}");
        let r = repo(&[
            ("factorium.toml", "[gate]\nfast = \"./gate.sh\"\n"),
            ("gate.sh", &format!("{script}cargo llvm-cov nextest --workspace\n")),
        ]);
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::TestsRunTwice], "{f:#?}");
        assert!(f[0].what.contains("`cargo llvm-cov`"), "{f:#?}");
    }

    /// A cargo run of only the `--test` binary every Rust suite's
    /// `test_args` excludes runs tests apart from `slimfit check`, not
    /// twice; one that also runs other targets, or a binary the filter
    /// keeps, still runs tests twice.
    #[test]
    fn a_gate_running_only_the_excluded_binary_runs_tests_apart() {
        let cfg = "[[suite]]\nname = \"rust\"\npreset = \"rust\"\ntest_args = \"-E 'not binary(render_pages)'\"\n";
        let gate = |line: &str| {
            let script = format!("#!/bin/sh\nslimfit check\nif true; then {line}; fi\n");
            let r = repo(&[
                (config::FILE, cfg),
                ("factorium.toml", "[gate]\nfast = \"./gate.sh\"\n"),
                ("gate.sh", &script),
            ]);
            kinds(&diagnose(r.path(), &host(&every_tool())))
        };
        assert_eq!(gate("cargo nextest run -p crochet --test render_pages --no-fail-fast"), vec![]);
        assert_eq!(gate("cargo nextest run -p crochet --test=render_pages"), vec![]);
        assert_eq!(gate("cargo nextest run -p crochet --test render_pages --lib"), vec![Kind::TestsRunTwice]);
        assert_eq!(gate("cargo nextest run -p crochet --test render_pages --test cli"), vec![Kind::TestsRunTwice]);
        assert_eq!(gate("cargo nextest run -p crochet"), vec![Kind::TestsRunTwice]);
    }

    /// Mutants in a gate, written in its entry or its script, or in an
    /// `[idle]` step: each goes to the agent's own change. `--all-mutants`,
    /// or a mutation tool run on its own without a diff, mutates the whole
    /// codebase; with `--in-diff` it runs mutants only.
    #[test]
    fn mutants_in_a_gate_or_idle_work_go_to_the_change() {
        let r = repo(&[
            (
                "factorium.toml",
                "[gate]\nfast = \"slimfit check --mutants\"\nslow = \"sh slow.sh\"\n[idle]\nsteps = [\"slimfit next --all-mutants\", \"slimfit check --mutants\"]\n",
            ),
            ("slow.sh", "cargo mutants --in-diff d\ncargo mutants --workspace\n"),
        ]);
        let f = diagnose(r.path(), &host(&every_tool()));
        use Kind::{MutantsInGate as Gate, WholeCodebaseMutants as Whole};
        assert_eq!(kinds(&f), vec![Whole, Gate, Gate, Gate, Whole], "{f:#?}");
        assert!(f[0].what.starts_with("factorium.toml [idle] steps[0] mutates the whole codebase"), "{f:#?}");
        assert!(
            f[1].what.starts_with("factorium.toml [idle] steps[1] runs mutation testing in a legacy step"),
            "{f:#?}"
        );
        assert!(f[2].what.contains("[gate] fast") && f[3].what.contains("slow.sh:1"), "{f:#?}");
        assert!(f[4].what.starts_with("slow.sh:2") && f[4].fix.contains("`slimfit check --mutants`"), "{f:#?}");
        let fix = "nice -n 19 slimfit check --mutants <name>... --why <why>...`, then `slimfit ratchet`";
        assert!(f.iter().all(|f| f.fix.contains(fix) && f.fix.contains("ringmaster start")), "{f:#?}");
    }

    /// No branch to land on: no change's lines are held to a measurement.
    /// A target set in slimfit.toml is the one looked for.
    #[test]
    fn a_repository_with_no_target_is_found() {
        let r = repo(&[(ratchet::FILE, &measured())]);
        for args in [&["init", "-q"][..], &["add", "-A"], &["commit", "-qm", "setup"]] {
            git(r.path(), args);
        }
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::NoTarget], "{f:#?}");
        assert!(f[0].what.contains("no [check] target and there is no origin/HEAD"), "{f:#?}");
        assert!(f[0].fix.starts_with("set `target` under [check]"), "{f:#?}");
        git(r.path(), &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(r.path(), &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        assert_eq!(diagnose(r.path(), &host(&every_tool())), vec![]);
        let toml = "[[suite]]\nname = \"rust\"\npreset = \"rust\"\n[check]\ntarget = \"HEAD\"\n";
        std::fs::write(r.path().join(config::FILE), toml).unwrap();
        assert_eq!(diagnose(r.path(), &host(&every_tool())), vec![]);
        std::fs::write(r.path().join(config::FILE), toml.replace("HEAD", "nope")).unwrap();
        let f = diagnose(r.path(), &host(&every_tool()));
        assert!(f[0].what.starts_with("slimfit.toml's [check] target nope shares no commit"), "{f:#?}");
    }

    /// A retired setting, `[check] picks_max`, is accepted (the config
    /// loads and `check --mutants` runs any number of picks) and named by
    /// its line, to delete.
    #[test]
    fn a_retired_setting_is_accepted_and_named_by_its_line() {
        let toml = "[[suite]]\nname = \"rust\"\npreset = \"rust\"\n[check]\ntarget = \"HEAD\"\npicks_max = 5\n";
        let r = repo(&[(ratchet::FILE, &measured()), (config::FILE, toml)]);
        assert!(config::load(r.path()).is_ok());
        let f = diagnose(r.path(), &host(&every_tool()));
        assert_eq!(kinds(&f), vec![Kind::RetiredSetting], "{f:#?}");
        assert!(f[0].what.starts_with("slimfit.toml:6: [check] picks_max is no longer read"), "{f:#?}");
        assert_eq!(f[0].fix, "delete that line from slimfit.toml");
    }

    /// This host: its cores, PATH and cargo's bin directory searched; a
    /// `java` on the path is a JDK.
    #[test]
    fn the_host_is_read_from_the_environment() {
        let h = Host::current();
        assert!(h.cores >= 1 && h.load >= 0.0, "{h:?}");
        assert!(h.path.last().is_some_and(|d| d.ends_with("bin")), "{h:?}");
        let bin = tempfile::tempdir().unwrap();
        install(bin.path(), "java");
        assert!(jdk(&[bin.path().into()]));
    }

    /// A load above half the core count is busy; at it, not yet.
    #[test]
    fn a_load_above_half_the_cores_is_a_busy_host() {
        let r = repo(&[]);
        let bin = every_tool();
        let at = |load| kinds(&diagnose(r.path(), &Host { load, ..host(&bin) }));
        assert_eq!(at(4.0), vec![]);
        assert_eq!(at(4.5), vec![Kind::HostBusy]);
    }

    /// Each tool a suite's commands run, once, by the command that needs it;
    /// Kotlin's Gradle needs a JDK.
    #[test]
    fn a_missing_tool_is_named_with_its_install() {
        let r = repo(&[]);
        let bin = tempfile::tempdir().unwrap();
        install(bin.path(), "cargo");
        let h = host(&bin);
        let f = diagnose(r.path(), &h);
        let named: Vec<&str> = f.iter().map(|f| f.what.split(' ').next().unwrap()).collect();
        assert_eq!(named, ["cargo-llvm-cov", "cargo-nextest", "cargo-mutants"], "{f:#?}");
        assert!(f[0].what.contains("test command") && f[2].what.contains("mutants command"), "{f:#?}");
        assert!(f[0].fix.contains("cargo install cargo-llvm-cov"), "{f:#?}");
        let presets = [
            ("go", "go"),
            ("swift", "swiftc"),
            ("xcode", "xcodebuild"),
            ("kotlin", "a JDK"),
            ("moonbit", "moon"),
            ("moonbit", "turtles"),
        ];
        for (preset, missing) in presets {
            let r = repo(&[(config::FILE, &format!("[[suite]]\nname = \"s\"\npreset = \"{preset}\"\n"))]);
            let bin = every_tool();
            let mut h = host(&bin);
            h.jdk = preset != "kotlin";
            if preset != "kotlin" {
                std::fs::remove_file(h.path[0].join(missing)).unwrap();
            }
            let f = diagnose(r.path(), &h);
            assert_eq!(kinds(&f), vec![Kind::ToolMissing], "{preset}: {f:#?}");
            assert!(f[0].what.starts_with(missing), "{preset}: {f:#?}");
            // turtles' fix installs the version the MoonBit preset pins.
            if missing == "turtles" {
                assert_eq!(f[0].fix, format!("`moon install {}`", crate::tools::TURTLES));
            }
        }
    }

    /// A suite's tools are looked for where its `setup` puts them: a moon
    /// only the setup's directory has is found. A setup that fails is named
    /// with its fix, in place of its tools.
    #[test]
    fn a_suites_tools_are_looked_for_after_its_setup() {
        let suite = |setup: &str| format!("[[suite]]\nname = \"s\"\npreset = \"moonbit\"\nsetup = '{setup}'\n");
        let r = repo(&[(config::FILE, &suite("PATH=\"$PWD/toolchain:$PATH\""))]);
        std::fs::create_dir(r.path().join("toolchain")).unwrap();
        install(&r.path().join("toolchain"), "moon");
        let bin = every_tool();
        std::fs::remove_file(bin.path().join("moon")).unwrap();
        let h = host(&bin);
        assert_eq!(kinds(&diagnose(r.path(), &h)), vec![], "moon on the setup's PATH");
        // One that ends the shell, one that exits non-zero, one whose shell exits non-zero after.
        for setup in [". ./no-such-script", "false", "trap \"exit 3\" EXIT"] {
            std::fs::write(r.path().join(config::FILE), suite(setup)).unwrap();
            let f = diagnose(r.path(), &h);
            assert_eq!(kinds(&f), vec![Kind::SetupFails], "{f:#?}");
            assert!(f[0].what.contains(&format!("the s suite's setup `{setup}` failed")), "{f:#?}");
        }
        std::fs::write(r.path().join(config::FILE), suite("")).unwrap();
        assert_eq!(kinds(&diagnose(r.path(), &h)), vec![Kind::ToolMissing], "no setup: the host's PATH alone");
    }

    /// mooncakes' turtles and the fork's earlier build, which has `--only`,
    /// have the pinned build's version: each is named, with the pinned
    /// build's install as the fix.
    #[test]
    #[cfg(unix)]
    fn a_turtles_of_another_build_is_named() {
        let r = repo(&[(config::FILE, "[[suite]]\nname = \"s\"\npreset = \"moonbit\"\n")]);
        let bin = every_tool();
        let h = host(&bin);
        assert_eq!(kinds(&diagnose(r.path(), &h)), vec![], "the pinned build");
        for help in ["--list", "--list --only <IDS>"] {
            std::fs::write(bin.path().join("turtles"), format!("#!/bin/sh\necho '{help}'\n")).unwrap();
            let f = diagnose(r.path(), &h);
            assert_eq!(kinds(&f), vec![Kind::ToolMissing], "{help}: {f:#?}");
            assert!(f[0].what.starts_with("turtles is another build"), "{f:#?}");
            assert_eq!(f[0].fix, format!("`moon install {}`", crate::tools::TURTLES));
        }
        // A file that cannot be run is no tool.
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.path().join("turtles"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let f = diagnose(r.path(), &h);
        assert!(f[0].what.starts_with("turtles is not installed"), "{f:#?}");
    }
}
