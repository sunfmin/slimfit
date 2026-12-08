//! slimfit's command line: parsed into a `Request`, which
//! `slimfit_service::handle` answers, and its `Answer` printed.

mod cli;
// build.rs runs it to stamp the version; compiled here too, for its tests and mutants.
#[cfg_attr(not(test), allow(dead_code))]
mod version;

pub use cli::{help, read};

use std::io::Write;
use std::process::ExitCode;

agent_help::binary!("slimfit");

/// Prints the answer to the command line `args`, and exits as it says (help
/// and the version print and exit in [`read`], as clap does).
pub fn main(args: impl IntoIterator<Item = std::ffi::OsString>) -> ExitCode {
    let args: Vec<_> = args.into_iter().collect();
    slimfit_service::shim(&args);
    let answer = read(args).map_or_else(|refused| refused, slimfit_service::handle);
    let json = serde_json::to_value(&answer).expect("json");
    // A reader that closed early is a quiet end.
    let _ = writeln!(std::io::stdout().lock(), "{json:#}");
    answer.exit().into()
}
