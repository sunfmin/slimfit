# 13. Releases are signed and notarized by the tap's workflow

Superseded by `0028-sendoff-releases-slimfit.md`. The tap still signs and notarizes the macOS binary.

## Context

A cut built and published on the cutting host, for aarch64 only and ad hoc signed: Intel Macs could not run it, and Gatekeeper rejected a copy downloaded in a browser (`spctl`: "rejected").

The owner, 2026-11-22: 「用我的 developer ID 签上是不是更好？把所有的工具都变成 universal。」「把公开的工具全部在 GitHub CI 上签。」「这个密钥的环境变量可以统一配置到账号上面吗？让所有仓库都能看到。」 A personal account has no account-wide secrets.

## Decision

Invariant: **the Developer ID identity and the notary key live in one repo, sunfmin/homebrew-tap, and only its `release` workflow signs.** slimfit holds no signing secret and no release workflow.

- **slimfit builds.** `packaging/release.sh build <vX.Y.Z> <outdir>` leaves the universal `slimfit` and its formula, whose `url` and `sha256` the tap fills in: the release's and the archive's names live only in the tap. The gate's `dry` and the cut run the same `build`.
- **The tap signs and publishes.** Its workflow checks out slimfit at the tag, runs `build`, signs, notarizes, verifies, and publishes the release and the formula. A bare binary cannot be stapled: Gatekeeper checks its ticket online.
- **The cut waits, then checks.** `prepare` builds here first, in the host's heavy queue; `publish`, outside it, pushes the tag, dispatches the tap's workflow and waits for that run, bounded. A run that failed because GitHub never gave one of its jobs a runner, with no job that ran failing, is dispatched again within that bound; any other failed run fails the cut. So does a published formula that is not the version, an archive not at its sha256, or a binary in it not universal and Developer ID signed. How is in `packaging/release.sh`'s header.
- **Exit 75 means no runner.** A cut that gives up for want of a runner alone exits 75, on which factorium cuts again by itself; no other failure does, since 75 hides it.
- **factorium's tag.** factorium pushes its own tag of HEAD after the cut's steps, which fails on a tag origin already holds. So the cut takes away the tag it pushed when it ends, unless it is terminated while its run goes on or is green: then both stay, and factorium waits for the version the tag names. A tag already on origin at HEAD is left alone, and one on another commit fails the cut.

## Consequences

- One copy of the secrets serves every tool that follows the contract, each adding only a `build`.
- Anyone who can change the tap's workflow on `main` can use the identity: the tap's push access, who can already publish every formula.
- The gate builds two more release targets (`dry`), and a cut takes the CI run's minutes: `[cut] limit` bounds the host's build and the wait each.
- A cut needs no tap token or deploy key on the host: only `gh` logged in as a user who may push slimfit and dispatch the tap's workflow.
