# 28. sendoff releases slimfit

Supersedes `0013-releases-are-signed-and-notarized-by-the-taps-workflow.md`
and `0022-slimfit-is-released-for-macos-alone.md`.

## Context

A workflow can start even when the caller loses the reply. Removing the
tag then can break a build in progress. The tools that share the tap need
one way to resume a release and decide when to remove an unpublished tag.

## Decision

Only when the owner asks for a release, run `sendoff plan slimfit`.
Review the commits, version and any refusals, then run `sendoff run <plan id>`.
Resume an interrupted release with the same id.

sendoff checks the planned commit, pushes the tag, dispatches the tap's
workflow and waits for it. It verifies the formula, signed archive and
local installation. A published version keeps its tag.

`packaging/release.sh build vX.Y.Z OUT` stamps the tag version without
editing `Cargo.toml` and writes the universal macOS binary and formula.
The gate runs `sendoff check` against that entry point. It also runs the
script's `check` for both macOS targets and `dry` for the development version.

Invariant: **slimfit's repository never holds a signing secret.**
The tap's `release` workflow has the macOS binary signed and notarized, and
publishes it. Who signs, and where the keys are, is in
[the tap's README](https://github.com/sunfmin/homebrew-tap/blob/main/.github/workflows/README.md).
The tap uses [fit.yml](https://github.com/sunfmin/homebrew-tap/blob/main/.github/workflows/fit.yml)
to build Linux and Windows archives from the same tag.
