# 22. slimfit is released for macOS alone

Superseded by `0028-sendoff-releases-slimfit.md`. The tap also builds Linux and Windows archives.

## Context

`agent-cli help release` has a released tool built for five platforms:
macOS universal, Linux (arm64, x86_64; musl) and Windows (x86_64; msvc),
and its gate run `release.sh check`, which compiles the all-in-one build
for Linux and Windows. slimfit's test seconds are its children's CPU time
from `getrusage(RUSAGE_CHILDREN)` (ADR 0010); it reads the load with
`getloadavg` and makes unix symlinks. Windows has none of these.

## Decision

- slimfit is released for macOS alone, as ADR 0013 builds it; the formula
  `depends_on :macos`.
- `packaging/release.sh check`, which the gate runs, checks the all-in-one
  build (`cargo check -p slimfit --all-features --locked`) for each target
  the release builds: the two macOS ones. No other platform is checked.
- `agent-cli.toml` says so, `release = "macos"`, and declares no departure:
  `agent-cli doctor`'s `release` rule then asks for
  `packaging/release.sh` and its `build`, not for `check` or the gate's run
  of it.

## Consequences

- Unix-only code is no finding. A Linux or Windows release would first
  port the CPU-time measure, then add those targets to `check` and say
  `release = true`.
- `check` adds little to `dry`, which builds the same targets in full, and
  no rule of agent-cli asks for it; slimfit keeps it as a step of its own.
