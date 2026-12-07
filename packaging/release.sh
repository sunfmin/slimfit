#!/bin/sh
# One version of slimfit (ADR 0013): this repo builds it; sunfmin/homebrew-tap's
# release workflow signs, notarizes and publishes it. factorium.toml's cut step
# runs `packaging/release.sh cut $FACTORIUM_VERSION` in a worktree at the base's
# tip, then factorium tags what it left at HEAD and `brew upgrade`s the formula.
#
#   release.sh build <vX.Y.Z> <outdir>
#                             build aarch64 and x86_64 with the tag's version
#                             stamped (build.rs, SLIMFIT_RELEASE; Cargo.toml is
#                             not edited), check `slimfit --version` says it,
#                             `lipo -create` them: <outdir> holds the universal
#                             `slimfit` and the formula `slimfit.rb`, its url
#                             and sha256 left as @URL@ and @SHA256@ for the tap
#                             to fill in. Signs nothing, needs no secret.
#   release.sh cut <vX.Y.Z>   build, push the tag to origin, run the tap's
#                             release.yml on it and wait for that run, bounded
#                             (RELEASE_WAIT_LIMIT seconds from its start, default 2400);
#                             a failing `gh run list` / `gh run view` is asked
#                             again until then, and a run still unfinished when
#                             the cut fails is cancelled. Publishes nothing from
#                             this host
#   release.sh check          what the gate runs: the all-in-one build checked
#                             (`cargo check -p slimfit --all-features --locked`,
#                             no link) for each target the release builds, on
#                             the pinned toolchain. Those are macOS's alone
#                             (ADR 0013), which `dry` builds too: no other
#                             platform's check stands between a change and a cut
#   release.sh check-tag <vX.Y.Z>  exit 0 if cut would take the version, 2 if not
#   release.sh dry            what the gate runs: build at the development form
#                             X.Y.Z+<commits>.g<commit>[.dirty], check the
#                             formula, publish nothing
#
# DIST names another directory than dist/.
set -eu
cd "$(dirname "$0")/.."
PATH="$PATH:$HOME/.cargo/bin"
export PATH

REPO=https://github.com/sunfmin/slimfit
TAP=sunfmin/homebrew-tap
TARGETS="aarch64-apple-darwin x86_64-apple-darwin"
DIST=${DIST:-dist}

usage() {
    echo "usage: release.sh build <vX.Y.Z> <outdir> | cut <vX.Y.Z> | check | dry | check-tag <vX.Y.Z>" >&2
    exit 2
}

# check_tag <tag>: a version tag vX.Y.Z, or usage.
check_tag() {
    case "$1" in
    v*[!0-9.]* | v*..* | v.* | v*.) usage ;;
    v[0-9]*.[0-9]*.[0-9]*) ;;
    *) usage ;;
    esac
    case "$1" in v*.*.*.*) usage ;; esac
}

# build <release or empty> <outdir>: the universal binary and the formula in
# <outdir>; answers (in $version) the version the binary says. An empty
# release builds the development form.
build() {
    rustup target add $TARGETS >/dev/null 2>&1 || true
    # build.rs takes a set SLIMFIT_RELEASE, even an empty one, as the version.
    if [ -n "$1" ]; then export SLIMFIT_RELEASE="$1"; else unset SLIMFIT_RELEASE; fi
    slices=
    for target in $TARGETS; do
        cargo build --release --locked --quiet -p slimfit --target "$target"
        slices="$slices target/$target/release/slimfit"
    done
    rm -rf "$2"
    mkdir -p "$2"
    # shellcheck disable=SC2086 # the slices are paths without spaces
    lipo -create -output "$2/slimfit" $slices
    archs=$(lipo -archs "$2/slimfit")
    [ "$archs" = "x86_64 arm64" ] || {
        echo "release: $2/slimfit holds '$archs', not 'x86_64 arm64'" >&2
        exit 1
    }
    version=$("$2/slimfit" --version | sed 's/^slimfit //')
    [ -z "$1" ] || [ "$version" = "$1" ] || {
        echo "release: $2/slimfit --version says 'slimfit $version', not 'slimfit $1'" >&2
        exit 1
    }
    cat >"$2/slimfit.rb" <<FORMULA
class Slimfit < Formula
  desc "Keep a codebase small and its tests few, fast and strong"
  homepage "$REPO"
  url "@URL@"
  sha256 "@SHA256@"
  version "$version"

  depends_on :macos

  def install
    bin.install "slimfit"
  end

  test do
    assert_equal "slimfit #{version}", shell_output("#{bin}/slimfit --version").strip
  end
end
FORMULA
    ruby -c "$2/slimfit.rb" >/dev/null
}

# finish: what the cut leaves when it ends, however it ends. A run it
# dispatched and did not see finish is cancelled first, so it does not go on
# to fail on a tag taken away; then a tag this cut pushed is taken away.
pending=
pushed=
finish() {
    if [ -n "$pending" ]; then
        echo "release: cancelling run $pending" >&2
        gh run cancel "$pending" -R "$TAP" >&2 || true
    fi
    [ -z "$pushed" ] || git push --quiet origin ":refs/tags/$tag"
}

# push_tag <tag>: origin has <tag> on HEAD. factorium's own tag step tags
# HEAD after the cut and fails on a tag origin already holds, so a tag this
# cut pushed is taken away again when the cut ends (finish).
push_tag() {
    head=$(git rev-parse HEAD)
    # An annotated tag's peeled line (^{}) comes after it: the last line is the commit.
    there=$(git ls-remote origin "refs/tags/$1" "refs/tags/$1^{}" | tail -n1 | cut -f1)
    if [ -z "$there" ]; then
        git push --quiet origin "$head:refs/tags/$1"
        pushed=yes
    elif [ "$there" != "$head" ]; then
        echo "release: origin's $1 is on $there, not HEAD ($head)" >&2
        exit 1
    fi
}

# latest_run <tag>: the id of the newest run of the tap's release.yml on
# slimfit <tag>, or nothing.
latest_run() {
    gh run list -R "$TAP" --workflow release.yml --event workflow_dispatch --limit 50 \
        --json databaseId,displayTitle \
        --jq "[.[] | select(.displayTitle == \"slimfit $1\") | .databaseId] | max // empty"
}

case "${1:-}" in
check)
    [ $# -eq 1 ] || usage
    rustup target add $TARGETS >/dev/null 2>&1 || true
    for target in $TARGETS; do
        cargo check -p slimfit --all-features --locked --quiet --target "$target"
    done
    echo "release: slimfit compiles for $TARGETS"
    exit 0
    ;;
check-tag)
    [ $# -eq 2 ] || usage
    check_tag "$2"
    exit 0
    ;;
build)
    [ $# -eq 3 ] || usage
    check_tag "$2"
    build "${2#v}" "$3"
    echo "release: built slimfit $version, universal, in $3"
    exit 0
    ;;
dry)
    [ $# -eq 1 ] || usage
    build "" "$DIST"
    case "$version" in
    *[!0-9a-z.+]* | *+*+*) dev=no ;;
    [0-9]*.[0-9]*.[0-9]*+[0-9]*.g[0-9a-f]*) dev=yes ;;
    *) dev=no ;;
    esac
    [ "$dev" = yes ] || {
        echo "release: $DIST/slimfit --version says '$version', not X.Y.Z+<commits>.g<commit>[.dirty]" >&2
        exit 1
    }
    echo "release: dry ok (slimfit $version, universal, $DIST)"
    exit 0
    ;;
cut) [ $# -eq 2 ] || usage ;;
*) usage ;;
esac
check_tag "$2"
tag=$2
started=$(date +%s)
limit=${RELEASE_WAIT_LIMIT:-2400}

# Built here first: a tag goes out only on a commit that builds at its version.
build "${tag#v}" "$DIST"
before=$(latest_run "$tag")
trap finish EXIT
push_tag "$tag"
gh workflow run release.yml -R "$TAP" -f repo=slimfit -f "tag=$tag"

run=
while :; do
    # A failing gh (seen: HTTP 500) is asked again, within the limit.
    run=$(latest_run "$tag") || run=
    [ -n "$run" ] && [ "$run" != "$before" ] && break
    [ $(($(date +%s) - started)) -lt "$limit" ] || {
        echo "release: no release.yml run of slimfit $tag in $TAP after ${limit}s" >&2
        exit 1
    }
    sleep 5
done
pending=$run
echo "release: waiting for https://github.com/$TAP/actions/runs/$run"
while :; do
    state=$(gh run view "$run" -R "$TAP" --json status,conclusion --jq '.status + " " + .conclusion') ||
        state="unknown (gh run view failed)"
    case "$state" in
    "completed success")
        pending=
        break
        ;;
    completed*)
        pending=
        echo "release: run $run of slimfit $tag ended '$state'" >&2
        gh run view "$run" -R "$TAP" --log-failed >&2 || true
        exit 1
        ;;
    esac
    [ $(($(date +%s) - started)) -lt "$limit" ] || {
        echo "release: run $run of slimfit $tag still '$state' after ${limit}s: gh run view $run -R $TAP" >&2
        exit 1
    }
    sleep 15
done
echo "release: slimfit $tag is published ($(($(date +%s) - started))s)"
