#!/bin/sh
# sendoff and the tap call build with a version tag and an output directory.
# The gate also checks both macOS targets and builds the development version
# with dry in ${DIST:-dist}. The tap fills the formula and signs the binary.
set -eu
cd "$(dirname "$0")/.."
PATH="$PATH:$HOME/.cargo/bin"
export PATH

REPO=https://github.com/sunfmin/slimfit
TARGETS="aarch64-apple-darwin x86_64-apple-darwin"

usage() {
    echo "usage: release.sh build <vX.Y.Z> <outdir> | check | dry" >&2
    exit 2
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

case "${1:-}" in
check)
    [ $# -eq 1 ] || usage
    rustup target add $TARGETS >/dev/null 2>&1 || true
    for target in $TARGETS; do
        cargo check -p slimfit --all-features --locked --quiet --target "$target"
    done
    echo "release: slimfit compiles for $TARGETS"
    ;;
build)
    [ $# -eq 3 ] || usage
    case "$2" in
    v*[!0-9.]* | v*.*.*.*) usage ;;
    v[0-9]*.[0-9]*.[0-9]*) ;;
    *) usage ;;
    esac
    build "${2#v}" "$3"
    echo "release: built slimfit $version, universal, in $3"
    ;;
dry)
    [ $# -eq 1 ] || usage
    DIST=${DIST:-dist}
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
    ;;
*) usage ;;
esac
