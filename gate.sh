#!/bin/sh
# The director runs the gate once and pushes the default branch when it passes.
set -eu
cd "$(dirname "$0")"
. ./run-tmp.sh
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"

cargo fmt --all --check
# Flux runs first, alone, before anything else is built: verify.sh stops a solver query of one
# function past twenty seconds as an error naming it, times each function, and with --gate fails
# unless every function of every Flux crate (crates/*) is checked, none trusted or ignored.
./verify.sh --gate
cargo clippy --workspace --all-targets --quiet -- -D warnings
cargo build --release --quiet
mkdir -p .slimfit/out
# slimfit checks itself: tests pass and the change carries its mutants record; coverage and test time are answered as trends.
./target/release/slimfit check --fresh > .slimfit/out/gate.json || { cat .slimfit/out/gate.json; exit 1; }
# The documents: each in its one home, within its budget, citing no local tracker (`docfit --help`).
docfit check > .slimfit/out/docfit.json || { cat .slimfit/out/docfit.json; exit 1; }
# Every tie truefit judges without the real systems, in one run (`truefit check --help`): each
# stand-in declared and answering its cases, each promise kept by its test. An older truefit fails
# it less plainly, so the version is checked first, as agent-cli's `help gate` writes it.
truefit_said=$(truefit --version 2>&1) || truefit_said="no truefit: $truefit_said"
truefit_has=$(printf '%s\n' "$truefit_said" | sed -n 's/^truefit \([0-9]*\.[0-9]*\.[0-9]*\).*/\1/p')
if [ "$(printf '%s\n' 0.1.44 "$truefit_has" | sort -t. -k1,1n -k2,2n -k3,3n | sed -n 1p)" != 0.1.44 ]; then
    echo "gate: \`truefit check\` needs truefit 0.1.44 or newer, and this is: $truefit_said. Upgrade it: brew upgrade sunfmin/tap/truefit (or brew install sunfmin/tap/truefit); a CI that installs it from a pinned tap commit (TAP_REV in .github/workflows/gate.yml) moves that commit to one that has it." >&2
    exit 1
fi
truefit check > .slimfit/out/truefit.json || { cat .slimfit/out/truefit.json; exit 1; }
# The release script, as far as it goes without publishing.
sh -n packaging/release.sh
packaging/release.sh check
for good in v0.1.0 v1.22.333; do packaging/release.sh check-tag "$good"; done
for bad in "" v1 v1.2 1.2.3 v1.2.3.4 v1..3 v1.2.x "v1.2.3;x"; do
    if packaging/release.sh check-tag "$bad" 2>/dev/null; then echo "gate: release.sh takes \"$bad\""; exit 1; fi
done
sh packaging/release-test.sh
DIST=.slimfit/out/dist packaging/release.sh dry
# Without tags, a build still stamps the
# development form: Cargo.toml's version + the commit count + the hash.
tagless=$PWD/.slimfit/out/tagless
rm -rf "$tagless"
git clone --quiet --no-tags . "$tagless"
CARGO_TARGET_DIR=$PWD/.slimfit/out/tagless-target cargo build --release --quiet --manifest-path "$tagless/Cargo.toml"
want="slimfit $(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n1)+$(git -C "$tagless" rev-list --count HEAD).g$(git -C "$tagless" rev-parse --short HEAD)"
said=$(.slimfit/out/tagless-target/release/slimfit --version)
[ "$said" = "$want" ] || { echo "gate: a tagless clone says '$said', not '$want'"; exit 1; }
echo "gate: ok"
