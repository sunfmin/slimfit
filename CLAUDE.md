# slimfit

A CLI that keeps a codebase small and its tests few, fast and strong, used by AI agents. `slimfit --help` is their manual, written in `src/cli.rs`, `src/help/` and the types it lists (`crates/slimfit-core/src/request.rs`): keep it true whenever behaviour changes. `README.md` says how to build and run it; `docs/adr/` holds the decisions.

## Invariants

- Rust, Go, Python and MoonBit syntax each have one reader in `crates/slimfit-service/src/`: rust_source.rs, go_source.rs, python_source.rs, moonbit_source.rs.
- `src/` only parses the command line and prints: a command is a `Request` of `crates/slimfit-core/`, answered by `handle` in `crates/slimfit-service/`.
- `Baseline::next` is the one place a baseline is built from the one before it.
- A preset change updates `examples/standin/` in the same commit.
- A new report format or preset change needs real output from the real tool in `testdata/<language>/reports/`, never a hand-written one, with absolute paths as `/REPO`.
- Leave `Cargo.toml`'s version alone. Release builds use the tag.
- Only when the owner asks for a release, run `sendoff plan slimfit`. Review the plan, then run `sendoff run <plan id>` (ADR 0028).
- `examples/treecount/` is a measurement, not part of slimfit.

## Checks

- The director uses `ringmaster` in one directory on one branch, runs `./gate.sh` once and pushes the default branch on green. File leftover work as GitHub issues. `./e2e.sh` exercises the real toolchains (`E2E_MUTANTS=1`).
- Outside the gate (ADR 0006, 0008), list each source change's mutants with `slimfit check --mutants`. The director uses `ringmaster start` for a second agent to pick them (`slimfit help picker`). Run its picks with `nice -n 19 slimfit check --mutants <name>... --why <why>...`. Kill survivors or loosen with a reason.
- Follow `slimfit help gate` to record the picks and ratchet. Commit the records and changed baseline. If `slimfit check --growth` requires a review, use `ringmaster start` for a second agent (`slimfit help reviewer`).
