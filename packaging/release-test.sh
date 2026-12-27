#!/bin/sh
# Check both macOS targets and the formula with stand-ins for cargo, lipo and rustup.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
. "$here/../run-tmp.sh"
t=$TMPDIR
mkdir -p "$t/bin" "$t/repo/packaging" "$t/repo/skills/slimfit"
cp "$here/release.sh" "$t/repo/packaging/"
good="Keeps a codebase small and its tests few, fast and strong"
printf '[package]\nname = "slimfit"\ndescription = "%s"\n' "$good" >"$t/repo/Cargo.toml"
when="Use when a task asks to keep a codebase small"
printf -- '---\nname: slimfit\ndescription: %s\n---\nskill\n' "$when" >"$t/repo/skills/slimfit/SKILL.md"
cat >"$t/bin/cargo" <<'EOF'
#!/bin/sh
# check: each call recorded; one for $CARGO_FAILS fails.
if [ "$1" = check ]; then
    echo "$*" >>"$CARGO_CALLS"
    case "$*" in *"$CARGO_FAILS"*) exit 101 ;; esac
    exit 0
fi
echo "$*" >>"${CARGO_CALLS:-/dev/null}"
for a; do case "$prev" in --target) target=$a ;; esac; prev=$a; done
mkdir -p "target/$target/release"
printf '#!/bin/sh\necho "slimfit %s"\n' "$SLIMFIT_RELEASE" >"target/$target/release/slimfit"
chmod +x "target/$target/release/slimfit"
EOF
cat >"$t/bin/lipo" <<'EOF'
#!/bin/sh
case "$1" in -archs) echo "x86_64 arm64" ;; -create) cp "$4" "$3" ;; esac
EOF
printf '#!/bin/sh\n' >"$t/bin/rustup"
chmod +x "$t/bin/"*
cd "$t/repo"

fail() { echo "release-test: $*" >&2; cat "$t/out" >&2; exit 1; }

# check: the all-in-one build, checked for each target the release builds;
# one that does not compile fails it.
run_check() {
    PATH="$t/bin:$PATH" CARGO_CALLS="$t/cargo.calls" CARGO_FAILS="$1" \
        packaging/release.sh check >"$t/out" 2>&1
}
run_check none || fail "check fails when every target compiles"
want="check -p slimfit --all-features --locked --quiet --target aarch64-apple-darwin
check -p slimfit --all-features --locked --quiet --target x86_64-apple-darwin"
[ "$(cat "$t/cargo.calls")" = "$want" ] || fail "check ran '$(cat "$t/cargo.calls")'"
if run_check x86_64-apple-darwin; then fail "check passes a target that does not compile"; fi

# The formula: Cargo.toml's description, and the marker while the skill is here.
run_build() { PATH="$t/bin:$PATH" packaging/release.sh build v1.2.3 "$t/built" >"$t/out" 2>&1; }
CARGO_CALLS="$t/build.calls" run_build || fail "build fails"
want="build --release --locked --quiet -p slimfit --target aarch64-apple-darwin
build --release --locked --quiet -p slimfit --target x86_64-apple-darwin"
[ "$(cat "$t/build.calls")" = "$want" ] || fail "build ran '$(cat "$t/build.calls")'"
grep -qx "  desc \"$good\"" "$t/built/slimfit.rb" || fail "the formula's desc is not Cargo.toml's: $(grep desc "$t/built/slimfit.rb")"
[ "$(sed -n 2p "$t/built/slimfit.rb")" = "  # audience: agent" ] || fail "the formula's first line in its class is not '# audience: agent'"
[ "$(sed -n 3p "$t/built/slimfit.rb")" = "  # agent-when: $when" ] || fail "the formula's second line in its class is not '# agent-when: $when'"
# A skill whose description does not say when: build refuses it, naming the rule.
cp skills/slimfit/SKILL.md "$t/SKILL.good"
printf -- '---\nname: slimfit\ndescription: Keeps a codebase small\n---\n' >skills/slimfit/SKILL.md
if run_build; then fail "build takes a skill whose description does not begin with 'Use when'"; fi
grep -q 'does not begin with `Use when`' "$t/out" || fail "build does not say the skill's description lacks 'Use when'"
# Count the folded description as it appears in the formula, including the space.
tail_text=$(printf '%0141d' 0)
printf -- '---\nname: slimfit\ndescription: >\n  Use when\n  %s\n---\n' "$tail_text" >skills/slimfit/SKILL.md
run_build || fail "build refuses a 150-character skill description"
[ "$(sed -n 3p "$t/built/slimfit.rb")" = "  # agent-when: Use when $tail_text" ] || fail "the formula lost the folded description"
printf -- '---\nname: slimfit\ndescription: "Use when %sx"\n---\n' "$tail_text" >skills/slimfit/SKILL.md
if CARGO_CALLS="$t/skill.calls" run_build; then fail "build takes a 151-character skill description"; fi
grep -q '151 characters, over 150' "$t/out" || fail "build does not name the description limit"
[ ! -s "$t/skill.calls" ] || fail "build ran cargo before refusing a long skill description"
cp "$t/SKILL.good" skills/slimfit/SKILL.md
mv skills skills.away
run_build || fail "build fails without the skill"
grep -q -e audience -e agent-when "$t/built/slimfit.rb" && fail "the formula says '# audience: agent' or '# agent-when:' without the skill"
mv skills.away skills
# A desc the tap does not take: the dry run refuses it, naming the rule, and builds nothing.
for bad in "|is empty" "The x binary: parses a command|binary" "slimfit keeps code small|tool's name" \
    "Keeps a codebase small.|period" \
    "$good and then some more words to run it past eighty|over 80"; do
    sed "s/^description = .*/description = \"${bad%|*}\"/" "$t/repo/Cargo.toml" >"$t/Cargo.bad"
    cp "$t/repo/Cargo.toml" "$t/Cargo.good"
    cp "$t/Cargo.bad" Cargo.toml
    rm -rf "$t/dry"
    if PATH="$t/bin:$PATH" DIST="$t/dry" packaging/release.sh dry >"$t/out" 2>&1; then fail "dry takes the desc '${bad%|*}'"; fi
    cp "$t/Cargo.good" Cargo.toml
    grep -q "${bad#*|}" "$t/out" || fail "dry does not say '${bad#*|}' of '${bad%|*}'"
    [ ! -e "$t/dry" ] || fail "dry built with the desc '${bad%|*}'"
done

echo "release-test: ok"
