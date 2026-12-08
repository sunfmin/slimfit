//! The stand-ins' state: one JSON file, named by `ENV`, shared by every
//! stand-in of one test. The test writes the reports to copy and the
//! faults to inject; each stand-in appends the call it got.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The environment variable that names the state file.
pub const ENV: &str = "SLIMFIT_STANDIN_STATE";

/// The setup script of the real report `setup-script.junit.xml`, as it names it.
pub const SETUP_SCRIPT: &str = "@setup-script:workers";

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct State {
    /// The real reports a stand-in copies, as `testdata/<language>/reports`
    /// holds them (`/REPO` for the project root).
    pub reports: PathBuf,
    /// Faults to inject, by step (`cargo llvm-cov`, `gradlew pitest`, ...).
    #[serde(default)]
    pub faults: BTreeMap<String, Fault>,
    /// Tests that fail where cargo-mutants, turtles or Go's mutator runs
    /// mutants, each while the source there (`src/lib.rs`, `calc/calc.mbt`,
    /// `calc.go`) holds its text (the empty text: always). With any, a mutant's outcome is its
    /// test phase's, not the real report's. One named [`SETUP_SCRIPT`] is
    /// no test but nextest's setup script, before every test.
    #[serde(default)]
    pub copy_fails: BTreeMap<String, String>,
    #[serde(default)]
    pub calls: Vec<Call>,
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize)]
pub struct Fault {
    /// Exit with this status, after writing the report unless `no_report`.
    #[serde(default)]
    pub exit: i32,
    /// Write no report.
    #[serde(default)]
    pub no_report: bool,
    /// nextest: the first test it runs fails.
    #[serde(default)]
    pub first_test_fails: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Call {
    /// The tool and its subcommand, as faults are keyed.
    pub step: String,
    pub args: Vec<String>,
    /// The directory it ran in.
    pub dir: PathBuf,
    /// `CARGO_TARGET_DIR`, when set: where cargo would build.
    #[serde(default)]
    pub target_dir: Option<PathBuf>,
}

impl State {
    pub fn load(path: &Path) -> State {
        let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("standin state {}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("standin state {}: {e}", path.display()))
    }

    pub fn save(&self, path: &Path) {
        std::fs::write(path, serde_json::to_string_pretty(self).unwrap()).unwrap();
    }
}
