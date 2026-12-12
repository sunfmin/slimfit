# 26. A write answers no undo: git holds what it replaced

agent-cli's rule `state` (`agent-cli help state`) asks each write that answers `changed` to answer `undo` beside it, command lines of the tool that put the world back, or `"undo": null` with `irreversible`.

## Decision

- **A departure from `state`, declared** in `agent-cli.toml`. slimfit's writes (`init`, `ratchet`, `record-mutants`, `record-growth`, `record-rethink`, `keep`) answer no `undo`.
- **A write is taken back with git.** Each writes only text files in the repository, meant for the next commit: `slimfit.toml`, `.gitignore`, `.slimfit/baseline.json`, and records in files of their own. `git restore <file>` brings back a tracked file as last committed, and a new record is untracked: delete it.
- **What git does not bring back** is made again by the command that made it: a verdict or a ratchet not yet committed, lost with the file's restore, and `.slimfit/out/`, which git ignores. `record-mutants` clears the picks' first outcomes there: run after its record is deleted, it records each pick's last outcome as its first.
- **Preserve uncommitted evidence on retry.** A differing file could be a partial write, a manual edit or another sample of the same tip. Git may have no copy. Publish a complete file with an exclusive rename in its directory. If the name is taken, accept only identical bytes in a regular file reached without symlinks. Leave conflicts in place for the caller to preserve and resolve.

## Options not taken

- **An `undo` of slimfit's own.** It needs a command that removes a record and one that puts an older baseline back, each a write with its own dry run and undo. The second would loosen every bound without a reason, which `ratchet` exists to refuse.
- **`"undo": null` with `irreversible`.** It would be false: nothing is sent out, and git holds what was committed.

## Consequences

- `agent-cli doctor` answers no finding of `state` here: not a later write without an `undo`, nor a tool without `--dry-run`. A write that reaches outside the repository's files answers its `undo`, or is decided here.
- To keep the rule instead: give the writes their `undo`, then delete the `[[departure]]`.
