How to place slimfit in a repo's gate.

1. Run `slimfit doctor` and [time](help:costs) `slimfit init` on a quiet host. It detects suites and measures them once. Commit `slimfit.toml`, `.slimfit/baseline.json` and the change to `.gitignore`.
2. In the gate script replace the project's test command (for example, `cargo test`) with `slimfit check`. It runs those tests with coverage. Keep the other checks. Use `slimfit check --fresh` when the gate must measure again even on an unchanged tree.
3. Make sure the checkout has the remote's default branch and its history. slimfit uses `origin/HEAD` by default. For a different base, set `target` under `[check]` in `slimfit.toml`. Leave `mutants_target` unset to require a record on each change. See [what the gate holds](help:mutants-scope).
4. Set any time limit in the gate itself. `test_seconds` tracks a trend and never fails the check.

For CI checkout instructions see “In CI” in `slimfit check --help`.

## Before the gate

Keep mutation testing out of the gate. The director uses `ringmaster` to coordinate work in one directory on one branch.

- When a change adds source lines or removes tests, list candidates with `slimfit check --mutants`. Use `ringmaster start` to give a second agent only [the picker's goal](help:picker), the diff and the candidates. Run its picks with `nice -n 19 slimfit check --mutants <name>... --why <why>...`. Resolve survivors, then run `slimfit record-mutants --picker <its id> --author <yours>`. If the picker found none worth running, add `--no-mutants "<its why>"` to the record command. Commit `.slimfit/mutants/` with the change. When the listing is empty and its `next` says no record is owed, there is nothing to pick or record.
- Use `slimfit check --growth` to see whether a change exceeds `growth_allowance` (default {const:GROWTH_ALLOWANCE} net source lines). If it does, cut what you can and use `ringmaster start` to give a second agent only [the reviewer's goal](help:reviewer) and the diff. Make or answer its cuts, run `slimfit record-growth` if still due, and commit `.slimfit/growth/` with the change.

For a `redundant-test` task, record all KEEP decisions in one `slimfit keep <test>... --reason "<why>"...` while the measurement is cached. Then change the tests, run the changed file's tests with the project's own test command, run the picks, run `slimfit ratchet` and `slimfit record-mutants`, and commit before the gate. The gate's `slimfit check` verdict is the task's acceptance test. Verify that no test fails, there are no `new_spans`, and `test_seconds` falls when tests were merged. Skip a separate `slimfit check` before the gate.

Workers use `ringmaster ask` for a decision they need and `ringmaster done` to report. The director reads `ringmaster log`, runs the gate once and pushes the default branch when it passes. File any remaining work as a GitHub issue.
