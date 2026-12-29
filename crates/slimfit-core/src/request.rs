//! Each command as data: the `Request` the command line parses into, and the
//! `Answer` it gets, each read and written as JSON (`agent-cli help handle`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;

/// A command, on the repository `repo` is in (the working directory's, when
/// none): `{"repo": null, "command": "init", "dry_run": true}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub repo: Option<PathBuf>,
    #[serde(flatten)]
    pub command: Command,
}

/// Each command with its flags, as its page of the manual names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Command {
    Doctor,
    Init {
        dry_run: bool,
    },
    Next {
        #[serde(default)]
        more_scenarios: bool,
        #[serde(default)]
        plan: bool,
        all: bool,
        kind: Option<TaskKind>,
        sample: Option<usize>,
        fresh: bool,
    },
    Check {
        /// The picks to run; given empty, the candidates are only listed.
        mutants: Option<Vec<String>>,
        function: Vec<String>,
        why: Vec<String>,
        sample: Option<usize>,
        fresh: bool,
        target: Option<String>,
        /// Only whether the change owes a growth record, read from git.
        growth: bool,
    },
    Ratchet {
        loosen: Vec<Bound>,
        reason: Option<String>,
        fresh: bool,
        dry_run: bool,
        target: Option<String>,
    },
    RecordMutants {
        no_mutants: Option<String>,
        picker: String,
        author: String,
        fresh: bool,
        dry_run: bool,
        target: Option<String>,
    },
    RecordGrowth {
        #[serde(flatten)]
        growth: GrowthArgs,
        dry_run: bool,
    },
    RecordRethink {
        #[serde(flatten)]
        review: RethinkArgs,
        dry_run: bool,
    },
    Keep {
        test: Vec<String>,
        mutant: Option<String>,
        kind: KeepKind,
        reason: Vec<String>,
    },
    Report {
        commits: usize,
        points: usize,
        fresh: bool,
        by: Vec<String>,
        lines_only: bool,
    },
}

/// One of the two submissions by the worker running a rethink task.
#[derive(Debug, Clone, PartialEq, Eq, clap::Args, Serialize, Deserialize)]
pub struct RethinkArgs {
    /// The current task's evidence.facts.
    #[arg(long)]
    pub facts: String,
    /// Your session id.
    #[arg(long)]
    pub initiator: String,
    /// The fresh second agent's session id, the same for both submissions.
    #[arg(long)]
    pub reviewer: String,
    /// Its design before it saw the implementation.
    #[arg(long, required_unless_present = "after", conflicts_with = "after")]
    pub design: Option<String>,
    /// The design's record path returned by the first call.
    #[arg(long, requires = "findings")]
    pub after: Option<String>,
    /// Its comparison as a JSON array (see [rethink](help:rethink)).
    #[arg(long, requires = "after", value_name = "JSON")]
    pub findings: Option<String>,
}

/// The growth record `record-growth` writes, as its flags give it.
#[derive(Debug, Clone, PartialEq, Eq, clap::Args, Serialize, Deserialize)]
pub struct GrowthArgs {
    /// The issue the change's growth serves (one line); kept in the growth record (see [the reviewer](help:reviewer)).
    #[arg(long, value_name = "ISSUE", required = true, verbatim_doc_comment)]
    pub serves: String,
    /// What existing code you weighed reusing or deleting instead of adding (one line); kept in the growth record.
    #[arg(long, value_name = "WHAT", required = true, verbatim_doc_comment)]
    pub considered: String,
    /// The reviewer's verdict that the change cannot be smaller, with its why (one line).
    #[arg(long, value_name = "WHY", required_unless_present = "cut", conflicts_with = "cut", verbatim_doc_comment)]
    pub as_is: Option<String>,
    /// What the reviewer named to cut (one line); needs `--answer`.
    #[arg(long, value_name = "WHAT", requires = "answer", verbatim_doc_comment)]
    pub cut: Option<String>,
    /// What you did about each cut `--cut` names, or why not (one line).
    #[arg(long, value_name = "WHAT", requires = "cut", verbatim_doc_comment)]
    pub answer: Option<String>,
    /// Who judged the growth: the second agent, by an id its caller gives, such as its session id with harness and model; kept in the growth record. It must differ from `--author`.
    #[arg(long, value_name = "ID", required = true, verbatim_doc_comment)]
    pub reviewer: String,
    /// Who made the change, by an id given as `--reviewer`'s is; kept in the growth record.
    #[arg(long, value_name = "ID", required = true, verbatim_doc_comment)]
    pub author: String,
}

#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum, agent_help::Help,
)]
#[serde(rename_all = "kebab-case")]
pub enum TaskKind {
    /// A test fails. Fix it first; nothing else is measured honestly.
    #[value(verbatim_doc_comment)]
    FailingTest,
    /// The change has mutants to pick or removes tests, and adds no record of its mutants: the gate's `check` fails until it does (see [what the gate holds](help:mutants-scope)). Use `ringmaster start` for a second agent to [pick](help:picker) the listed mutants worth running. Run its picks and use `slimfit record-mutants` to record them or its reason for picking none.
    #[value(verbatim_doc_comment)]
    PickMutants,
    /// The change adds more than `growth_allowance` source lines net and no complete growth record: the gate's `check` fails until it does. Cut what you can, then use `ringmaster start` for a second agent to [review](help:reviewer) the diff. Make or answer its cuts and record its verdict with `slimfit record-growth` if still due.
    #[value(verbatim_doc_comment)]
    JustifyGrowth,
    /// Lines no test runs, in any suite: a line one suite runs is tested for every suite that counts its file, and a span part of which another suite runs is proposed for the rest; lines no suite runs are proposed once, by the first suite (in `slimfit.toml`'s order) that counts them. Each suite's `uncovered_lines` stays its own. No caller: delete them. A user path needs them: test it through its module's interface, with a fast test that asserts what the lines decide; a test that only runs them is no fix. A feature nobody uses: don't delete it, escalate: that is a product decision. Lines that run only against the real host or the real program, where a fast test could only run them: keep them (`slimfit keep <file>:<start>-<end>`). `uncovered_lines` is a trend, not a bound: these tasks, not `check`, are how it falls.
    #[value(verbatim_doc_comment)]
    Uncovered,
    /// Coverage proposes a test whose every source line another test runs too, some past both binaries' shared setup (a test of setup alone, such as one reading a shipped file, gives coverage no evidence), or whose lines mostly overlap another's. Overlap leaves out the lines more than {const:COMMON_LINES} of a test binary's tests run (its shared setup; a package or test file where tests have no binary), so two tests overlap by what they run past it. A task is one test file with every candidate whose test is in it, files with the most CPU seconds to save first: read the file once and decide each candidate as its `class` says: delete it (`asserts-contained`), merge its group into one table-driven test (`same-shape`), or by both tests' assertions delete it, merge the two, or keep it (`slimfit keep`) (`read`). Only where the test run records coverage per test ({const:PER_TEST}); runs no mutant, but a delete or a merge then owes picks over the lines the removed test ran (a `pick-mutants` task).
    #[value(verbatim_doc_comment)]
    RedundantTest,
    /// One test holds a large share of the suite's `test_seconds`, by its CPU time. Make it cheaper without testing less, or merge it into faster ones. A test whose time is what it checks (a real process, a real timeout, a real host program), so that cheaper would test less: keep it (`slimfit keep <test> --kind slow-test`).
    #[value(verbatim_doc_comment)]
    SlowTest,
    /// A trend rose past its noise (first-parent commits that wrote the baseline are its landings): over the suite's last landings (at most {const:TREND_LANDINGS} back, at least {const:TREND_MIN} of them), from the first to the last; or from its reference, the median of the {const:TREND_LANDINGS} landings from {const:TREND_DAYS} days before the last (from the oldest, in a shorter history), to the median of the last ones, so a slow climb no {const:TREND_LANDINGS} landings show is one too. The noise: `uncovered_lines` as measured by more than `coverage_slack`, `test_seconds` by more than {const:TIME_NOISE} (load moves CPU time nearly that far on an unchanged tree). The baseline keeps the lowest, so no `check` sees a run of rises: this task is how it shows, and no bound holds it. `evidence.landings` and `evidence.reference_landings` name them, `evidence.reference` and `evidence.now` the medians; `evidence.spans` the uncovered spans holding a line added since the first landing read, or `evidence.tests` the tests in files changed since, slowest first. Lower it as an `uncovered` or `slow-test` task says, or judge the risen level worth what it bought and accept it (`slimfit keep <suite>:<metric> --kind rising-trend`, `evidence.keep`): the task stays away until the trend rises past that level by its noise.
    #[value(verbatim_doc_comment)]
    RisingTrend,
    /// A mutant no test notices. Assert the behaviour through the interface with a fast test, or simplify the code away. A sampled one that is equivalent (no input tells the mutated code from the original, so no test can kill it): keep it (`slimfit keep --mutant <name>`). Its `evidence.source` says who chose it: `picker`, a second agent's pick of the change, from a `slimfit check --mutants <name>...` of this tree; `sampled`, drawn by `slimfit check --sample` from the specified range (see [the sample](help:sample)).
    #[value(verbatim_doc_comment)]
    SurvivingMutant,
    /// A big file that keeps changing: a proposal from size and churn, not a verdict. Load the codebase-design and improve-codebase-architecture skills and decide: design the deeper interface first, then move to it one passing step at a time; or keep it as it is (`slimfit keep <file>`).
    #[value(verbatim_doc_comment)]
    Deepen,
    /// Reconsider a finished module, feature or repository, even with every measure green. Have a fresh second agent follow [rethink](help:rethink). Record advice only. Never implement it or infer consent.
    #[value(verbatim_doc_comment)]
    Rethink,
}

impl TaskKind {
    /// The command that must pass after a task of this kind is done.
    pub fn accept(self) -> &'static str {
        // Every kind's: the change it makes then picks its own mutants, as
        // any change with mutants to pick does (a pick-mutants task).
        "slimfit check"
    }

    /// Every accept command, each once, in the order of the kinds.
    pub fn accepts() -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for k in <TaskKind as clap::ValueEnum>::value_variants() {
            if !out.contains(&k.accept()) {
                out.push(k.accept());
            }
        }
        out
    }
}

/// The metrics `check` holds against the baseline. Line counts are recorded
/// but not bounded: code may grow, as long as no test fails and every
/// picked mutant of it is killed. `test_seconds` and `uncovered_lines` are
/// held as trends, not bounds (ADR 0001, 0009, 0010). Each variant's help
/// is the rule `check` holds it to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum, agent_help::Help)]
#[serde(rename_all = "snake_case")]
#[value(rename_all = "snake_case")]
pub enum Bound {
    /// Failing tests: none, whatever the baseline records (`init` records failing tests as they are); never loosened.
    #[value(verbatim_doc_comment)]
    Failures,
    /// The CPU time (user + sys) the tests' own processes spent, in seconds, build excluded: each test's own process and those it starts where the test command records it (the Rust and Go presets', and the Swift preset's in a package with Swift Testing tests), otherwise the test command's process tree after the suite's `build_command`, less its start-up: the CPU spent outside the tests' reported durations, at the command's mean rate, which the suite's `startup_seconds` in `.slimfit/out/measurement.json` holds apart so no test is charged a process starting. A trend, not a bound: `check` answers it against the baseline and never fails on it, since on a host with fast and slow cores it moves with load (see [host load](help:host-load)); `slimfit ratchet` keeps the lower of the two, `slimfit report` shows it over time and `slow-test` tasks rank by it; never loosened, as there is nothing to loosen. Set the [gate](help:gate)'s time limit in the gate itself.
    #[value(verbatim_doc_comment)]
    TestSeconds,
    /// Lines no test runs. A trend, not a bound: `check` answers it against the baseline and never fails on it, and when it rose names the uncovered spans the change adds (`new_spans`), for its author to judge: a bound would count a test that runs the lines and asserts nothing as a gain, which only a mutant can tell from a real one. `slimfit ratchet` keeps the lower of the two, a drop counting only past `coverage_slack` (by default {const:COVERAGE_SLACK}) so a line whose coverage flaps by timing is not locked in; `slimfit report` shows it over time and `uncovered` tasks list the spans; never loosened, as there is nothing to loosen.
    #[value(verbatim_doc_comment)]
    UncoveredLines,
    /// Picked mutants of the change no test kills: none, checked only with `--mutants <name>...` (see [mutants scope](help:mutants-scope)). No baseline keeps a count.
    #[value(verbatim_doc_comment)]
    SurvivedMutants,
    /// Source lines the change adds and tests it removes, when it has mutants to pick or removes tests and adds no record of its mutants (picks, or a reason none is worth one) that names a picker other than its author: none, checked by every `check`, plain ones too, though no mutant runs there (see [what the gate holds](help:mutants-scope)); never loosened.
    #[value(verbatim_doc_comment)]
    UnrecordedMutants,
    /// Source lines the change adds net, in all suites, past `growth_allowance` under `[check]` (by default {const:GROWTH_ALLOWANCE}), while it adds no complete growth record from a second agent: checked by every `check`, of the change as a whole; never on the number alone, and never loosened (see [the reviewer](help:reviewer)). Its `limit` is the allowance and `suite` names the suites that grew.
    #[value(verbatim_doc_comment)]
    UnrecordedGrowth,
}

/// The kinds of task a test's keep answers.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum KeepKind {
    #[default]
    RedundantTest,
    SlowTest,
    RisingTrend,
}

impl KeepKind {
    /// Whether it is the kind a verdict has when it names none.
    pub fn is_redundant(&self) -> bool {
        *self == KeepKind::RedundantTest
    }
}

/// The answer to print and the source of the command's exit code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Answer {
    /// The command could not finish: every fault found, each with its fix.
    Refused { error: Vec<Fault> },
    /// `check`'s: the verdict on the bounds, beside what it measured.
    Checked {
        verdict: Verdict,
        #[serde(flatten)]
        measured: Map<String, Value>,
    },
    /// `next --plan` prints this text verbatim, including an empty plan.
    Plan(String),
    /// Any other command's.
    Done(Value),
}

/// Whether every bound holds, beside the bounds that do not and the trends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub ok: bool,
    #[serde(flatten)]
    pub bounds: Map<String, Value>,
}

/// What stopped a command, and the command or edit that fixes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fault {
    pub fault: String,
    pub fix: String,
}

/// What an answer exits with, nothing left to do included.
pub const EXIT_OK: u8 = 0;
/// What a command that cannot finish exits with.
pub const EXIT_ERROR: u8 = 2;
/// What `check` exits with when a bound is violated.
pub const EXIT_VIOLATION: u8 = 1;

impl Answer {
    /// The refusal of one fault.
    pub fn refused(fault: impl Into<String>, fix: impl Into<String>) -> Answer {
        Answer::Refused { error: vec![Fault { fault: fault.into(), fix: fix.into() }] }
    }

    /// What the command exits with.
    pub fn exit(&self) -> u8 {
        match self {
            Answer::Refused { .. } => EXIT_ERROR,
            Answer::Checked { verdict, .. } if !verdict.ok => EXIT_VIOLATION,
            Answer::Checked { .. } | Answer::Plan(_) | Answer::Done(_) => EXIT_OK,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A request is one object, its command's flags beside its tag.
    #[test]
    fn a_request_reads_back_from_one_object() {
        let growth = json!({
            "repo": "r", "command": "record_growth", "dry_run": true, "serves": "i", "considered": "c",
            "as_is": "w", "cut": null, "answer": null, "reviewer": "r", "author": "a",
        });
        let check = json!({
            "repo": null, "command": "check", "mutants": [], "function": ["f"], "why": [], "sample": 5,
            "fresh": false, "target": "base", "growth": false,
        });
        let mut next = json!({
            "repo": null, "command": "next", "all": true, "kind": "uncovered", "sample": null,
            "fresh": false, "more_scenarios": false,
        });
        let old: Request = serde_json::from_value(next.clone()).unwrap();
        assert!(matches!(old.command, Command::Next { plan: false, .. }));
        next["plan"] = json!(true);
        for text in [growth, check, next, json!({ "repo": null, "command": "doctor" })] {
            let request: Request = serde_json::from_value(text.clone()).unwrap();
            assert_eq!(serde_json::to_value(request).unwrap(), text);
        }
    }

    /// An answer read back from its JSON exits as it did where it was made.
    #[test]
    fn an_answers_json_holds_its_exit_code() {
        for (text, code) in [
            (json!({ "error": [{ "fault": "f", "fix": "x" }] }), EXIT_ERROR),
            (json!({ "verdict": { "ok": false, "violations": [1] }, "next": "n" }), EXIT_VIOLATION),
            (json!({ "verdict": { "ok": true, "violations": [] }, "next": "n" }), EXIT_OK),
            (json!({ "findings": [], "next": "n" }), EXIT_OK),
            (json!("=== slimfit-uncovered-1\n\nTest the boundary.\n"), EXIT_OK),
            (json!(""), EXIT_OK),
        ] {
            let answer: Answer = serde_json::from_value(text.clone()).unwrap();
            assert_eq!((answer.exit(), serde_json::to_value(answer).unwrap()), (code, text));
        }
    }
}
