#!/bin/sh
# One version of slimfit (ADR 0013): this repo builds it; sunfmin/homebrew-tap's
# release workflow signs, notarizes and publishes it. factorium.toml's [cut]
# runs `packaging/release.sh prepare $FACTORIUM_VERSION` as its step and
# `publish` as its wait, off the host's heavy queue, in one worktree at the
# base's tip, then factorium tags what they left at HEAD and `brew upgrade`s
# the formula.
#
#   release.sh build <vX.Y.Z> <outdir>
#                             build aarch64 and x86_64 with the tag's version
#                             stamped (build.rs, SLIMFIT_RELEASE; Cargo.toml is
#                             not edited), check `slimfit --version` says it,
#                             `lipo -create` them: <outdir> holds the universal
#                             `slimfit` and the formula `slimfit.rb`, its url
#                             and sha256 left as @URL@ and @SHA256@ for the tap
#                             to fill in. Signs nothing, needs no secret.
#   release.sh prepare <vX.Y.Z>
#                             the cut's part that uses the host: build into
#                             $DIST, and leave there what publish reads. Tags
#                             and dispatches nothing. Refuses first a host that
#                             lacks a tool the cut needs
#   release.sh publish <vX.Y.Z>
#                             the cut's part that waits, after prepare in the
#                             same tree at the same commit: push the tag to
#                             origin, run the tap's release.yml on it and wait
#                             for that run, bounded (RELEASE_WAIT_LIMIT seconds
#                             from publish's start, default 2400);
#                             a failing `gh run list` / `gh run view` is asked
#                             again until then, a run that failed as GitHub
#                             never gave a job of it a runner, none that ran
#                             having failed, is dispatched again until then,
#                             and a run still unfinished when the cut fails is
#                             cancelled.
#                             Any other red run fails the cut. It exits 75, for
#                             factorium to cut again by itself, when the limit
#                             is up and all it lacked was a runner: the last run
#                             failed so, or still waits for one with every job
#                             that had one green, or goes on with no job failed
#                             or cancelled after a run that lacked one; no
#                             other failure exits so. Then what the tap
#                             published is checked: its formula says the
#                             version, the archive it names is at its sha256,
#                             and `signed` takes the binary in it. On TERM it
#                             leaves the tag and the run both while that run
#                             goes on or is green, else takes the tag away.
#                             Publishes nothing from this host
#   release.sh cut <vX.Y.Z>   prepare, then publish, the limit counted from the
#                             cut's start: a release by hand
#   release.sh signed <file>  exit 0 if the file is universal and its signature
#                             verifies and is Developer ID Application's
#   release.sh check          what the gate runs: the all-in-one build checked
#                             (`cargo check -p slimfit --all-features --locked`,
#                             no link) for each target the release builds, on
#                             the pinned toolchain. Those are macOS's alone
#                             (ADR 0022), which `dry` builds too: no other
#                             platform's check stands between a change and a cut
#   release.sh check-tag <vX.Y.Z>  exit 0 if cut would take the version, 2 if not
#   release.sh dry            what the gate runs: build at the development form
#                             X.Y.Z+<commits>.g<commit>[.dirty], check the
#                             formula, publish nothing
#
# The formula's desc is Cargo.toml's description, its one home; build (so dry
# and cut) refuses one that is empty, over 80 characters, starts with the
# tool's name, says `binary` or `parses a command`, or ends with a period. The
# formula's first lines in its class are `# audience: agent`, then
# `# agent-when: <the skill's description>`, exactly when
# skills/slimfit/SKILL.md is here: the owner's global CLAUDE.md lists the tool.
# A skill description must begin with `Use when` and fit in 150 characters.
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
# EX_TEMPFAIL, how a cut tells factorium its release host had no room
# (`factorium help factorium-toml`, [cut]).
NO_ROOM=75

usage() {
    echo "usage: release.sh build <vX.Y.Z> <outdir> | prepare <vX.Y.Z> | publish <vX.Y.Z> | cut <vX.Y.Z> | signed <file> | check | dry | check-tag <vX.Y.Z>" >&2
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

# desc: Cargo.toml's description, refused unless it is a desc the tap takes.
desc() {
    desc=$(sed -n 's/^description = "\(.*\)"$/\1/p' Cargo.toml | head -n1)
    lower=$(printf '%s' "$desc" | tr '[:upper:]' '[:lower:]')
    why=
    case "$lower" in
    "") why="is empty" ;;
    slimfit*) why="starts with the tool's name" ;;
    *binary* | *"parses a command"*) why="says how it is built, 'binary' or 'parses a command', not what it does" ;;
    *.) why="ends with a period" ;;
    esac
    [ -n "$why" ] || [ ${#desc} -le 80 ] || why="is ${#desc} characters, over 80"
    [ -z "$why" ] || {
        echo "release: Cargo.toml's description '$desc' $why" >&2
        exit 1
    }
}

SKILL=skills/slimfit/SKILL.md

# when: the skill's description, on one line (in $when), refused unless it
# begins with `Use when`: when an agent should reach for slimfit. The
# frontmatter's description is on its line, quoted or not, or folded (`>` or
# `|`) over the indented lines after it, joined by spaces.
when() {
    when=$(awk '
        NR == 1 && $0 == "---" { front = 1; next }
        front && $0 == "---" { exit }
        front && folded && /^[ \t]/ { sub(/^[ \t]+/, ""); text = text (text == "" ? "" : " ") $0; next }
        front && folded { exit }
        front && /^description:/ {
            v = $0; sub(/^description:[ \t]*/, "", v)
            if (v ~ /^[>|][-+]?$/) { folded = 1; next }
            if (v ~ /^".*"$/ || v ~ /^\047.*\047$/) v = substr(v, 2, length(v) - 2)
            text = v; exit
        }
        END { print text }
    ' "$SKILL")
    case "$when" in
    "Use when"*) ;;
    *)
        echo "release: $SKILL's description does not begin with \`Use when\`, saying when an agent should reach for slimfit: $when" >&2
        exit 1
        ;;
    esac
    chars=$(printf '%s' "$when" | wc -m | tr -d ' ')
    [ "$chars" -le 150 ] || {
        echo "release: $SKILL's description is $chars characters, over 150" >&2
        exit 1
    }
}

# build <release or empty> <outdir>: the universal binary and the formula in
# <outdir>; answers (in $version) the version the binary says. An empty
# release builds the development form.
build() {
    desc
    audience=
    [ ! -f "$SKILL" ] || {
        when
        audience="
  # audience: agent
  # agent-when: $when"
    }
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
class Slimfit < Formula$audience
  desc "$desc"
  homepage "$REPO"
  version "$version"

  on_macos do
    url "@URL@"
    sha256 "@SHA256@"
  end

  on_linux do
    on_arm do
      url "https://github.com/sunfmin/homebrew-tap/releases/download/slimfit-v$version/slimfit-$version-linux-arm64.tar.gz"
      sha256 "@FIT_ARM64_SHA256@"
    end
    on_intel do
      url "https://github.com/sunfmin/homebrew-tap/releases/download/slimfit-v$version/slimfit-$version-linux-x86_64.tar.gz"
      sha256 "@FIT_X86_64_SHA256@"
    end
  end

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

# tools: refuses a host that lacks a tool the cut needs and macOS does not
# bring, naming the line that installs each.
tools() {
    lacks=
    while read -r tool install; do
        command -v "$tool" >/dev/null && continue
        printf 'release: %s is not installed:\n    %s\n' "$tool" "$install" >&2
        lacks=yes
    done <<'TOOLS'
cargo curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
lipo xcode-select --install
gh brew install gh
TOOLS
    [ -z "$lacks" ] || exit 1
}

# signed <file>: fails, saying why, unless the file is universal, its signature
# verifies, and codesign names Developer ID Application as its signer.
signed() {
    archs=$(lipo -archs "$1" 2>&1) || true
    said=$(codesign -dv --verbose=4 "$1" 2>&1) || true
    if [ "$archs" = "x86_64 arm64" ] && codesign --verify --strict "$1" 2>/dev/null &&
        echo "$said" | grep -q '^Authority=Developer ID Application: '; then
        return 0
    fi
    echo "release: $1 is not a universal binary signed with Developer ID Application: lipo -archs says '$archs', codesign says:" >&2
    echo "$said" >&2
    return 1
}

# published: what Homebrew installs now is $version: the tap's formula says it,
# and the archive it names is at its sha256 and holds a binary `signed` takes.
published() {
    out=$DIST/published
    mkdir -p "$out"
    gh api "repos/$TAP/contents/Formula/slimfit.rb" -H 'Accept: application/vnd.github.raw' >"$out/slimfit.rb"
    grep -qF "version \"$version\"" "$out/slimfit.rb" || {
        echo "release: $TAP's Formula/slimfit.rb is not slimfit $version" >&2
        exit 1
    }
    # The signed macOS archive is first. Linux follows in its own block.
    url=$(sed -n 's/^ *url "\(.*\)"$/\1/p' "$out/slimfit.rb" | head -n1)
    want=$(sed -n 's/^ *sha256 "\(.*\)"$/\1/p' "$out/slimfit.rb" | head -n1)
    curl -fsSL --retry 3 -o "$out/slimfit.tar.gz" "$url"
    [ "$(shasum -a 256 "$out/slimfit.tar.gz" | cut -d' ' -f1)" = "$want" ] || {
        echo "release: $url is not the sha256 $want the formula names" >&2
        exit 1
    }
    tar -xzf "$out/slimfit.tar.gz" -C "$out" slimfit
    signed "$out/slimfit" || exit 1
}

# finish: what the cut leaves when it ends, but on a TERM that leaves its run
# (stopped). A run it asked for and did not see finish is cancelled first, so it
# does not go on to fail on a tag taken away, and is looked for first where
# dispatch did not find it; then a tag this cut pushed is taken away.
finish() {
    trap '' TERM
    case "$state_of_run" in
    asked | going)
        [ -n "$run" ] || run=$(latest_run "$tag") || run=
        if [ -n "$run" ] && [ "$run" != "$before" ]; then
            echo "release: cancelling run $run" >&2
            gh run cancel "$run" -R "$TAP" >&2 || true
        fi
        ;;
    esac
    [ -z "$pushed" ] || git push --quiet origin ":refs/tags/$tag"
}

# stopped, on TERM, which factorium sends as the wait's limit is up or its
# daemon stops, KILL 2s later: too short to cancel a run and take its tag away.
# So a run that goes on, or is green, is left with its tag, and factorium waits
# for the version the tag names. With no such run, or one asked for that GitHub
# has not answered, which 2s cannot look for, the tag alone is taken away
# (finish).
stopped() {
    trap '' TERM
    case "$state_of_run" in
    going | green)
        trap - EXIT
        echo "release: stopped: slimfit $tag is left to its run, with its tag: https://github.com/$TAP/actions${run:+/runs/$run}" >&2
        ;;
    *) state_of_run='' ;;
    esac
    exit 143
}

# push_tag <tag>: origin has <tag> on HEAD. factorium's own tag step tags
# HEAD after the cut and fails on a tag origin already holds, so a tag this
# cut pushed is taken away again when the cut ends (finish). $pushed is set
# before the push, as TERM may come as it ends.
push_tag() {
    head=$(git rev-parse HEAD)
    # An annotated tag's peeled line (^{}) comes after it: the last line is the commit.
    there=$(git ls-remote origin "refs/tags/$1" "refs/tags/$1^{}" | tail -n1 | cut -f1)
    if [ -z "$there" ]; then
        pushed=yes
        git push --quiet origin "$head:refs/tags/$1" || {
            pushed=
            exit 1
        }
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

# run_jobs <run>: the run's jobs, a line each: its id and how it went: `skipped`,
# `unstarted` (GitHub gave it no runner, and it ran no step), else the
# conclusion of a job that ran, `null` while it goes on. Nothing when they
# cannot be read in 5 tries: a read that fails prints the error's body on
# stdout, --jq not applied, so only one that succeeded is printed.
run_jobs() {
    for _ in 1 2 3 4 5; do
        jobs=$(gh api "repos/$TAP/actions/runs/$1/jobs" \
            --jq '.jobs[] | "\(.id) \(if .conclusion != "skipped" and (.runner_id // 0) == 0 and .steps == []
                then "unstarted" else .conclusion end)"') && echo "$jobs" && return
        sleep 5
    done
}

# annotations <jobs>: what GitHub says of each job, a line each: the only
# reason there is for a job that never ran, which has no log.
annotations() {
    echo "$1" | while read -r job _; do
        [ -z "$job" ] || gh api "repos/$TAP/check-runs/$job/annotations" \
            --jq '.[] | "release: " + .annotation_level + ": " + .message' </dev/null || true
    done
}

# lacked_runner <jobs>: exit 0 if a job was never given a runner and none that
# ran failed: one that ran is green, or was cancelled with its run's others.
lacked_runner() {
    echo "$1" | grep -q ' unstarted$' &&
        ! echo "$1" | grep -Eqv ' (unstarted|skipped|success|cancelled)$'
}

# awaits_runner <jobs>: exit 0 if a job waits for a runner and each that had one
# is green.
awaits_runner() {
    echo "$1" | grep -q ' unstarted$' &&
        ! echo "$1" | grep -Eqv ' (unstarted|skipped|success)$'
}

# none_failed <jobs>: exit 0 if each job is green, goes on or waits for a runner.
none_failed() {
    ! echo "$1" | grep -Eqv ' (unstarted|skipped|success|null)$'
}

# in_time: the limit is not up.
in_time() {
    [ $(($(date +%s) - started)) -lt "$limit" ]
}

# dispatch: runs the tap's release.yml on $tag; $run is its run, the newest
# that is not $before. A call that fails may have made the run all the same,
# so it is asked before the call, and finish looks for it.
dispatch() {
    state_of_run=asked run=
    gh workflow run release.yml -R "$TAP" -f repo=slimfit -f "tag=$tag"
    state_of_run=going
    while :; do
        # A failing gh (seen: HTTP 500) is asked again, within the limit.
        found=$(latest_run "$tag") || found=
        [ -n "$found" ] && [ "$found" != "$before" ] && break
        in_time || {
            echo "release: no release.yml run of slimfit $tag in $TAP after ${limit}s$lost" >&2
            exit 1
        }
        sleep 5
    done
    run=$found
    echo "release: waiting for https://github.com/$TAP/actions/runs/$run"
}

# prepare: $tag built here, as the tap's runner will: a tag goes out only on a
# commit that builds at its version. $DIST/prepared says which tag and commit.
prepare() {
    tools
    build "${tag#v}" "$DIST"
    echo "$tag $(git rev-parse HEAD)" >"$DIST/prepared"
    echo "release: slimfit $tag is prepared: packaging/release.sh publish $tag tags and publishes it"
}

# publish: the tag, the tap's run on it, and what that published. It exits
# NO_ROOM when the limit is up and all that was missing is a runner: factorium
# then cuts again by itself and tells nobody until its `cut_room_bound`. So
# nothing that someone must mend, or that someone did, may exit so.
publish() {
    [ "$(cat "$DIST/prepared" 2>/dev/null)" = "$tag $(git rev-parse HEAD)" ] || {
        echo "release: slimfit $tag is not prepared at this commit: packaging/release.sh prepare $tag" >&2
        exit 1
    }
    version=${tag#v}
    # What finish and stopped undo or leave. state_of_run: how the run last
    # dispatched stands: asked of GitHub, going, green or red, or empty with
    # none dispatched.
    pushed='' state_of_run='' run=''
    # What a cut that fails adds to its reason: the runs with a job never
    # given a runner.
    lost=
    before=$(latest_run "$tag")
    trap finish EXIT
    trap stopped TERM
    push_tag "$tag"
    dispatch
    while :; do
        state=$(gh run view "$run" -R "$TAP" --json status,conclusion --jq '.status + " " + .conclusion') ||
            state="unknown (gh run view failed)"
        case "$state" in
        "completed success")
            state_of_run=green
            break
            ;;
        completed*)
            state_of_run=red
            code=1
            jobs=$(run_jobs "$run")
            annotations "$jobs" >&2
            # A run that lacked a runner ends in failure; one cancelled in the
            # queue was stopped by someone, and is not run again.
            if [ "$state" = "completed failure" ] && lacked_runner "$jobs"; then
                lost="${lost:-; GitHub gave no runner to run} $run"
                if in_time; then
                    echo "release: run $run of slimfit $tag had a job never given a runner: running it again" >&2
                    sleep 15
                    before=$run
                    dispatch
                    continue
                fi
                code=$NO_ROOM
            fi
            echo "release: run $run of slimfit $tag ended '$state'$lost" >&2
            gh run view "$run" -R "$TAP" --log-failed >&2 || true
            exit "$code"
            ;;
        esac
        in_time || {
            echo "release: run $run of slimfit $tag still '$state' after ${limit}s: gh run view $run -R $TAP$lost" >&2
            # Only `queued` and `in_progress` wait for a runner: `waiting` is for
            # someone's approval, `pending` for another run.
            case "$state" in
            queued* | in_progress*)
                jobs=$(run_jobs "$run")
                if awaits_runner "$jobs"; then
                    echo "release: GitHub gave a job of run $run no runner" >&2
                    exit "$NO_ROOM"
                fi
                # The runs lost before it took the time it needed.
                if [ -n "$lost" ] && none_failed "$jobs"; then
                    echo "release: run $run had too little of the limit left after the runs GitHub gave no runner" >&2
                    exit "$NO_ROOM"
                fi
                ;;
            esac
            exit 1
        }
        sleep 15
    done
    published
    echo "release: slimfit $tag is published ($(($(date +%s) - started))s)"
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
signed)
    [ $# -eq 2 ] || usage
    signed "$2" || exit 1
    echo "release: $2 is universal and signed with Developer ID Application"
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
prepare | publish | cut) [ $# -eq 2 ] || usage ;;
*) usage ;;
esac
check_tag "$2"
tag=$2
# The limit's start: publish's own, or the whole cut's.
started=$(date +%s)
# Room for two runs that lack a runner (about 900s each, when it gives up)
# and a green one (about 200s), and in `cut` the build (up to about 200s).
limit=${RELEASE_WAIT_LIMIT:-2400}
case "$1" in
prepare) prepare ;;
publish) publish ;;
cut)
    prepare
    publish
    ;;
esac
