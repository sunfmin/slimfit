//! slimfit's command line: parsed into a `Request`, which
//! `slimfit_service::handle` answers, and its `Answer` printed.

mod cli;
// build.rs runs it to stamp the version; compiled here too, for its tests and mutants.
#[cfg_attr(not(test), allow(dead_code))]
mod version;

pub use cli::{help, read};

use slimfit_core::Answer;
use std::io::Write;
use std::process::ExitCode;

agent_help::binary!("slimfit");

/// Prints the answer to the command line `args`, and exits as it says (help
/// and the version print and exit in [`read`], as clap does).
pub fn main(args: impl IntoIterator<Item = std::ffi::OsString>) -> ExitCode {
    let args: Vec<_> = args.into_iter().collect();
    slimfit_service::shim(&args);
    // Keep faults out of a plan pipe, including when parsing itself fails.
    let plan = args.get(1).is_some_and(|a| a == "next") && args.iter().any(|a| a == "--plan");
    let answer = read(args).map_or_else(|refused| refused, slimfit_service::handle);
    // A reader that closed early is a quiet end.
    let _ = match &answer {
        Answer::Plan(text) => write!(std::io::stdout().lock(), "{text}"),
        Answer::Refused { .. } if plan => writeln!(std::io::stderr().lock(), "{:#}", serde_json::json!(answer)),
        _ => writeln!(std::io::stdout().lock(), "{:#}", serde_json::json!(answer)),
    };
    answer.exit().into()
}
