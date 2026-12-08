#!/bin/sh
# Checks `release.sh check` and `cut` without building or publishing (gate.sh
# runs it): cargo, lipo, codesign, rustup and gh are faked, origin is a bare
# repo here, and the archive the tap's formula names is a file here.
# check checks each target the release builds. The cut
# dispatches the tap's workflow, waits for that run and fails with its log
# when it fails, and fails too when what the tap published is not the version,
# at the formula's sha256, universal and Developer ID signed; a tag it pushed is gone from origin when it ends, and a tag
# origin already had on HEAD stays.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/bin" "$t/repo/packaging"
cp "$here/release.sh" "$t/repo/packaging/"
cat >"$t/bin/cargo" <<'EOF'
#!/bin/sh
# check: each call recorded; one for $CARGO_FAILS fails.
if [ "$1" = check ]; then
    echo "$*" >>"$CARGO_CALLS"
    case "$*" in *"$CARGO_FAILS"*) exit 101 ;; esac
    exit 0
fi
for a; do case "$prev" in --target) target=$a ;; esac; prev=$a; done
mkdir -p "target/$target/release"
printf '#!/bin/sh\necho "slimfit %s"\n' "$SLIMFIT_RELEASE" >"target/$target/release/slimfit"
chmod +x "target/$target/release/slimfit"
EOF
cat >"$t/bin/lipo" <<'EOF'
#!/bin/sh
# The binary the tap published holds $ARCHS.
case "$1 $2" in "-archs "*/published/*) echo "${ARCHS:-x86_64 arm64}"; exit ;; esac
case "$1" in -archs) echo "x86_64 arm64" ;; -create) cp "$4" "$3" ;; esac
EOF
printf '#!/bin/sh\n' >"$t/bin/rustup"
# codesign: -dv names $AUTHORITY as the signer; --verify fails when $BROKEN.
cat >"$t/bin/codesign" <<'EOF'
#!/bin/sh
case "$1" in
--verify) [ -z "${BROKEN:-}" ] ;;
-dv) printf 'Authority=%s\nTeamIdentifier=ABCDE12345\n' "${AUTHORITY:-Developer ID Application: T (ABCDE12345)}" >&2 ;;
esac
EOF
# What the tap published: an archive, and the formula naming it.
mkdir "$t/tap"
echo binary >"$t/tap/slimfit"
tar -czf "$t/tap/slimfit.tar.gz" -C "$t/tap" slimfit
sum=$(shasum -a 256 "$t/tap/slimfit.tar.gz" | cut -d' ' -f1)
formula() {
    printf 'class Slimfit < Formula\n  url "file://%s"\n  sha256 "%s"\n  version "%s"\nend\n' \
        "$t/tap/slimfit.tar.gz" "$2" "$1" >"$t/gh.formula"
}
formula 1.2.3 "$sum"
# gh: `workflow run` makes run <n+1>, which `run view` reports as $RUN_ENDS.
# `run view` fails with HTTP 500 as many times as $s.fail-view says, and
# `run list` after a dispatch as many as $s.fail-list says; `run cancel` records whether origin still has the tag.
cat >"$t/bin/gh" <<'EOF'
#!/bin/sh
s=$FAKE_GH
flaky() {
    n=$(cat "$s.fail-$1" 2>/dev/null || echo 0)
    [ "$n" -gt 0 ] || return 0
    echo $((n - 1)) >"$s.fail-$1"
    echo "HTTP 500: Internal Server Error" >&2
    exit 1
}
case "$1 $2" in
"workflow run") echo "$*" >>"$s.calls"; echo $(( $(cat "$s.n") + 1 )) >"$s.n"; touch "$s.sent" ;;
"run list") [ ! -f "$s.sent" ] || flaky list; n=$(cat "$s.n"); [ "$n" = 0 ] || echo "$n" ;;
"run view") case "$*" in *--log-failed*) echo "the run's failed log" ;; *) flaky view; echo "$RUN_ENDS" ;; esac ;;
"api repos/sunfmin/homebrew-tap/contents/Formula/slimfit.rb") cat "$s.formula" ;;
"run cancel") echo "cancel $3 tag:$(git ls-remote "$ORIGIN" refs/tags/v1.2.3 | wc -l | tr -d ' ')" >>"$s.calls" ;;
esac
EOF
# sleep: the cut's polls go by fast here.
printf '#!/bin/sh\nexec /bin/sleep 0.1\n' >"$t/bin/sleep"
chmod +x "$t/bin/"*
git init -q --bare "$t/origin.git"
cd "$t/repo"
git init -q && git config user.email t@t && git config user.name t
git add . && git commit -q -m one
git remote add origin "$t/origin.git"
head=$(git rev-parse HEAD)

run_cut() {
    PATH="$t/bin:$PATH" FAKE_GH="$t/gh" ORIGIN="$t/origin.git" \
        RELEASE_WAIT_LIMIT="${LIMIT:-20}" RUN_ENDS="$1" \
        packaging/release.sh cut v1.2.3 >"$t/out" 2>&1
}
fail() { echo "release-test: $*" >&2; cat "$t/out" >&2; exit 1; }
tagged() { git ls-remote "$t/origin.git" refs/tags/v1.2.3 | cut -f1; }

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

echo 0 >"$t/gh.n"
run_cut "completed success" || fail "a run that succeeds fails the cut"
grep -qx "workflow run release.yml -R sunfmin/homebrew-tap -f repo=slimfit -f tag=v1.2.3" "$t/gh.calls" \
    || fail "the cut ran '$(cat "$t/gh.calls")'"
[ -z "$(tagged)" ] || fail "the tag the cut pushed is still on origin"
[ -z "$(git tag)" ] || fail "the cut left a tag here: factorium's own tag step would fail"

if run_cut "completed failure"; then fail "a run that fails passes the cut"; fi
grep -q "the run's failed log" "$t/out" || fail "a failed run's log is not printed"
[ -z "$(tagged)" ] || fail "the tag of a failed cut is still on origin"
grep -q "^cancel" "$t/gh.calls" && fail "the cut cancelled a run that had ended"

# One HTTP 500 is no verdict on the run: gh is asked again.
rm -f "$t/gh.sent"
echo 1 >"$t/gh.fail-list"
echo 2 >"$t/gh.fail-view"
run_cut "completed success" || fail "two failing gh run views fail the cut"
[ "$(cat "$t/gh.fail-list") $(cat "$t/gh.fail-view")" = "0 0" ] || fail "gh was not asked again"
[ -z "$(tagged)" ] || fail "the tag the cut pushed is still on origin"

# The limit passes with the run queued: it is cancelled while the tag is
# still there, then the tag goes.
if LIMIT=1 run_cut "queued "; then fail "a run still queued at the limit passes the cut"; fi
grep -q "still 'queued '" "$t/out" || fail "the cut does not say the run is still queued"
grep -qx "cancel 4 tag:1" "$t/gh.calls" || fail "the queued run 4 was not cancelled before the tag went: $(grep cancel "$t/gh.calls")"
[ -z "$(tagged)" ] || fail "the tag of a timed-out cut is still on origin"

# The run succeeds, and what it published is not what a release is.
# refused <what> <said> [NAME=value]: the cut fails, saying <said>.
refused() {
    if (export "${3:-NONE=}" && run_cut "completed success"); then fail "$1 passes the cut"; fi
    grep -q "$2" "$t/out" || fail "the cut does not say '$2' of $1"
    [ -z "$(tagged)" ] || fail "the tag of a cut refused for $1 is still on origin"
}
formula 1.2.2 "$sum"
refused "a formula of another version" "is not slimfit 1.2.3"
formula 1.2.3 0000
refused "an archive not at the formula's sha256" "is not the sha256 0000"
formula 1.2.3 "$sum"
refused "a binary for one arch" "lipo -archs says 'arm64'" ARCHS=arm64
refused "a binary another identity signed" "Authority=Apple Development" "AUTHORITY=Apple Development: T"
refused "a signature that does not verify" "not a universal binary signed" BROKEN=yes

# A host without a tool is refused, with the line that installs it.
if PATH=/usr/bin:/bin HOME="$t" packaging/release.sh cut v1.2.3 >"$t/out" 2>&1; then fail "a host without gh passes the cut"; fi
grep -q "brew install gh" "$t/out" || fail "the cut does not say how to install gh"

# factorium's tag step, after the cut: it tags HEAD and pushes the tag. Then a
# cut run again finds it there, and leaves it.
git tag -a v1.2.3 -m v1.2.3
git push -q origin refs/tags/v1.2.3
git tag -d v1.2.3 >/dev/null
run_cut "completed success" || fail "a tag origin has on HEAD fails the cut"
[ -n "$(tagged)" ] || fail "the cut took away a tag it did not push"

git commit -q --allow-empty -m two
if run_cut "completed success"; then fail "a tag origin has on another commit passes the cut"; fi
grep -q "not HEAD" "$t/out" || fail "the cut does not say the tag is on $head"
echo "release-test: ok"
