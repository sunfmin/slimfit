#!/bin/sh
# Checks `release.sh check`, `cut` and its two parts, `prepare` and `publish`, without building or publishing (gate.sh
# runs it): cargo, lipo, codesign, rustup and gh are faked, origin is a bare
# repo here, and the archive the tap's formula names is a file here.
# check checks each target the release builds. The cut
# dispatches the tap's workflow, waits for that run, dispatches it again when
# GitHub never gave a job of it a runner and none that ran failed, exits 75 when its limit ends it for want
# of a runner alone, and fails with its annotations and its log when it fails otherwise, and fails too when what the tap published is not the version,
# at the formula's sha256, universal and Developer ID signed; a tag it pushed is gone from origin when it ends, and a tag
# origin already had on HEAD stays. prepare builds and tags nothing; publish
# builds nothing, takes only what prepare left, and on TERM leaves the tag and
# its run both, or takes the tag away when no run would publish it. The formula's desc is Cargo.toml's
# description, and one the tap does not take is refused before anything is
# built; the formula says `# audience: agent` and `# agent-when:` the skill's
# description exactly when the skill is here, and refuses a description that
# does not begin with `Use when` or is longer than 150 characters.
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
# TMPDIR can contain spaces or other characters reserved in a file URL.
archive=$(jq -nr --arg path "$t/tap/slimfit.tar.gz" '$path | split("/") | map(@uri) | join("/")')
formula() {
    printf 'class Slimfit < Formula\n  url "file://%s"\n  sha256 "%s"\n  version "%s"\nend\n' \
        "$archive" "$2" "$1" >"$t/gh.formula"
}
formula 1.2.3 "$sum"
# gh: `workflow run` makes run <n+1>, which `run view` reports as $RUN_ENDS,
# its jobs $JOBS, else one that ran a step and failed. Runs up to number $LOST
# failed, their jobs $LOST_JOBS, else one GitHub gave no runner. The first `run list` after a dispatch does
# not have its run yet. `api` applies --jq with jq.
# `run view` fails with HTTP 500 as many times as $s.fail-view says, and
# `run list` after a dispatch as many as $s.fail-list says, and the read of a
# run's jobs as many as $s.fail-jobs says, printing the error's body on stdout,
# --jq not applied, as gh api does, with a newline after it or none by turns;
# `run cancel` records whether origin still has the tag. TERM comes to the
# script as $TERM_IN says: in the `dispatch`, which GitHub then never has, or
# as what was published is read (`formula`). The dispatch of run $UNANSWERED
# fails though GitHub made the run, which the next `run list` has.
cat >"$t/bin/gh" <<'EOF'
#!/bin/sh
s=$FAKE_GH
flaky() {
    n=$(cat "$s.fail-$1" 2>/dev/null || echo 0)
    [ "$n" -gt 0 ] || return 0
    echo $((n - 1)) >"$s.fail-$1"
    if [ "$1" = jobs ]; then
        printf '{"message":"Server Error","status":"500"}'
        [ $((n % 2)) = 1 ] || echo
    fi
    echo "HTTP 500: Internal Server Error" >&2
    exit 1
}
no_runner='{"jobs": [{"id": 90, "conclusion": "cancelled", "runner_id": 0, "steps": []}]}'
started='{"jobs": [{"id": 91, "conclusion": "failure", "runner_id": 7, "steps": [{"name": "Build"}]}]}'
lost() { [ "$1" -le "${LOST:-0}" ]; }
term() { [ "${TERM_IN:-}" != "$1" ] || { kill -TERM "$PPID"; exit 143; }; }
case "$1 $2" in
"workflow run") term dispatch; echo "$*" >>"$s.calls"; echo $(( $(cat "$s.n") + 1 )) >"$s.n"; touch "$s.sent" "$s.lag"
    [ "$(cat "$s.n")" != "${UNANSWERED:-}" ] || { rm "$s.lag"; echo "HTTP 502: Server Error" >&2; exit 1; } ;;
"run list") echo "$*" >>"$s.lists"; [ ! -f "$s.sent" ] || flaky list; n=$(cat "$s.n"); [ ! -f "$s.lag" ] || { rm "$s.lag"; n=$((n - 1)); }; [ "$n" = 0 ] || echo "$n" ;;
"run view") case "$*" in *--log-failed*) echo "the run's failed log" ;; *) flaky view; if lost "$3"; then echo "completed failure"; else echo "$RUN_ENDS"; fi ;; esac ;;
"api repos/sunfmin/homebrew-tap/actions/runs/"*/jobs)
    flaky jobs
    n=${2%/jobs}
    if lost "${n##*/}"; then jobs=${LOST_JOBS:-$no_runner}; else jobs=${JOBS:-$started}; fi
    echo "$jobs" | jq -r "$4" ;;
"api repos/sunfmin/homebrew-tap/check-runs/90/annotations")
    echo '[{"annotation_level": "failure", "message": "The job was not acquired by Runner"}]' | jq -r "$4" ;;
"api repos/sunfmin/homebrew-tap/check-runs/91/annotations")
    echo '[{"annotation_level": "failure", "message": "Process completed with exit code 1."}]' | jq -r "$4" ;;
"api repos/sunfmin/homebrew-tap/contents/Formula/slimfit.rb") term formula; cat "$s.formula" ;;
"run cancel") echo "cancel $3 tag:$(git ls-remote "$ORIGIN" refs/tags/v1.2.3 | wc -l | tr -d ' ')" >>"$s.calls" ;;
esac
EOF
# Time is $FAKE_GH.clock: sleep moves it and date reads it, so the cut waits
# its real limits in no time. TERM comes in the first sleep that ends at
# $FAKE_GH.term or later, to the sleep and the script both, as factorium sends it.
echo 1000 >"$t/gh.clock"
cat >"$t/bin/sleep" <<'EOS'
#!/bin/sh
echo $(($(cat "$FAKE_GH.clock") + $1)) >"$FAKE_GH.clock"
[ -f "$FAKE_GH.term" ] && [ "$(cat "$FAKE_GH.clock")" -ge "$(cat "$FAKE_GH.term")" ] || exit 0
kill -TERM "$PPID"
exit 143
EOS
printf '#!/bin/sh\ncat "$FAKE_GH.clock"\n' >"$t/bin/date"
chmod +x "$t/bin/"*
git init -q --bare "$t/origin.git"
cd "$t/repo"
git init -q && git config user.email t@t && git config user.name t
git add . && git commit -q -m one
git remote add origin "$t/origin.git"
head=$(git rev-parse HEAD)

# run_mode <mode> <version> <RUN_ENDS>: `release.sh <mode> <version>`, with
# LIMIT, LOST, LOST_JOBS, JOBS, TERM_IN and UNANSWERED as set. A case sets them in a subshell: sh keeps
# what is assigned before a function's call.
run_mode() {
    PATH="$t/bin:$PATH" FAKE_GH="$t/gh" ORIGIN="$t/origin.git" \
        CARGO_CALLS="$t/cargo.calls" RELEASE_WAIT_LIMIT="${LIMIT:-}" RUN_ENDS="$3" \
        LOST="${LOST:-0}" LOST_JOBS="${LOST_JOBS:-}" JOBS="${JOBS:-}" TERM_IN="${TERM_IN:-}" UNANSWERED="${UNANSWERED:-}" \
        packaging/release.sh "$1" "$2" >"$t/out" 2>&1
}
run_cut() { run_mode cut v1.2.3 "$1"; }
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

# The formula: Cargo.toml's description, and the marker while the skill is here.
run_build() { PATH="$t/bin:$PATH" packaging/release.sh build v1.2.3 "$t/built" >"$t/out" 2>&1; }
run_build || fail "build fails"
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

echo 0 >"$t/gh.n"
run_cut "completed success" || fail "a run that succeeds fails the cut"
grep -qx "workflow run release.yml -R sunfmin/homebrew-tap -f repo=slimfit -f tag=v1.2.3" "$t/gh.calls" \
    || fail "the cut ran '$(cat "$t/gh.calls")'"
[ -z "$(tagged)" ] || fail "the tag the cut pushed is still on origin"
[ -z "$(git tag)" ] || fail "the cut left a tag here: factorium's own tag step would fail"

if run_cut "completed failure"; then fail "a run that fails passes the cut"; fi
grep -q "the run's failed log" "$t/out" || fail "a failed run's log is not printed"
grep -q "failure: Process completed with exit code 1" "$t/out" || fail "a failed run's annotations are not printed"
[ "$(grep -c '^workflow run' "$t/gh.calls")" = 2 ] || fail "a run whose step failed was run again"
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
if (LIMIT=1; run_cut "queued "); then fail "a run still queued at the limit passes the cut"; fi
grep -q "still 'queued '" "$t/out" || fail "the cut does not say the run is still queued"
grep -qx "cancel 4 tag:1" "$t/gh.calls" || fail "the queued run 4 was not cancelled before the tag went: $(grep cancel "$t/gh.calls")"
[ -z "$(tagged)" ] || fail "the tag of a timed-out cut is still on origin"

# again <n> <what>: the cut before dispatched <n> runs, and left no tag.
again() {
    n=$(grep -c '^workflow run' "$t/gh.calls") || true
    [ "$n" = "$1" ] || fail "$2: $n runs dispatched, not $1"
    [ -z "$(tagged)" ] || fail "$2: the tag is still on origin"
}
# fresh: the next run is run 1, and no call is recorded yet.
fresh() { echo 0 >"$t/gh.n"; : >"$t/gh.calls"; : >"$t/gh.lists"; }
# exits <code> <what> <mode> <RUN_ENDS>: that part of the cut, its runs numbered
# from 1, ends with that exit code: 75 tells factorium GitHub had no runner, and
# to cut again by itself; 1, that something is wrong.
exits() {
    fresh
    got=0
    run_mode "$3" v1.2.3 "$4" || got=$?
    [ "$got" = "$1" ] || fail "$2: $3 exited $got, not $1"
}

# Runs GitHub gave no runner are run again, and why is said; a failing read of
# a run's jobs is asked again, and what it printed is no job.
fresh
echo 2 >"$t/gh.fail-jobs"
(LOST=2; run_cut "completed success") || fail "two runs never given a runner fail the cut"
again 3 "two lost runs, then a green one"
[ "$(grep -c "failure: The job was not acquired by Runner" "$t/out")" = 2 ] || fail "the cut does not say why it runs each run again"
grep -q "^cancel" "$t/gh.calls" && fail "the cut cancelled a run GitHub never started"

# So is a run whose macOS job alone was never given a runner, beside jobs that
# ran green, were skipped, or were cancelled with it.
green='{"id": 92, "conclusion": "success", "runner_id": 7, "steps": [{"name": "Test"}]}'
skipped='{"id": 93, "conclusion": "skipped", "runner_id": null, "steps": []}'
cancelled='{"id": 94, "conclusion": "cancelled", "runner_id": 8, "steps": [{"name": "Test"}]}'
unstarted='{"id": 90, "conclusion": "cancelled", "runner_id": 0, "steps": []}'
fresh
(LOST=1 LOST_JOBS="{\"jobs\": [$green, $skipped, $cancelled, $unstarted]}"; run_cut "completed success") ||
    fail "a run whose macOS job alone had no runner fails the cut"
again 2 "a run whose macOS job alone had no runner, then a green one"
[ "$(grep -c "failure: The job was not acquired by Runner" "$t/out")" = 1 ] || fail "the cut does not say why it runs the run again"

# Every run lost: the cut gives up at its limit with exit 75, naming them.
(LOST=99 LIMIT=45; exits 75 "every run lost" cut "completed success")
again 3 "every run lost, within 45s"
grep -q "ended 'completed failure'; GitHub gave no runner to run 1 2 3$" "$t/out" || fail "the cut does not name the lost runs"

# The run dispatched again is the one cancelled at the limit.
fresh
if (LOST=1 LIMIT=40; run_cut "queued "); then fail "a run still queued at the limit passes the cut"; fi
again 2 "one lost run, then one queued"
grep -q "; GitHub gave no runner to run 1$" "$t/out" || fail "the cut does not name the lost run"
[ "$(grep '^cancel' "$t/gh.calls")" = "cancel 2 tag:1" ] || fail "cancelled '$(grep '^cancel' "$t/gh.calls")', not run 2 before the tag went"

# A dispatch that fails though GitHub made its run, the first or one after a
# lost run, fails the cut, which cancels that run before the tag goes.
for n in 1 2; do
    fresh
    if (LOST=$((n - 1)) UNANSWERED=$n; run_cut "queued "); then fail "a dispatch that failed passes the cut"; fi
    again "$n" "dispatch $n unanswered"
    [ "$(grep '^cancel' "$t/gh.calls")" = "cancel $n tag:1" ] || fail "cancelled '$(grep '^cancel' "$t/gh.calls")', not run $n before the tag went"
done

# not_again <what> <ends> <jobs>: a red run that is not GitHub's to start fails the cut at once.
not_again() {
    (JOBS=$3; exits 1 "$1" cut "$2")
    again 1 "$1"
}
not_again "a run cancelled in the queue" "completed cancelled" "{\"jobs\": [$unstarted]}"
not_again "a run with no job" "completed failure" '{"jobs": []}'
not_again "a run with a job that failed beside one with no runner" "completed failure" \
    "{\"jobs\": [{\"id\": 91, \"conclusion\": \"failure\", \"runner_id\": 7, \"steps\": [{\"name\": \"Test\"}]}, $unstarted]}"
not_again "a run with a job that had a runner and failed before a step" "completed failure" \
    "{\"jobs\": [{\"id\": 91, \"conclusion\": \"failure\", \"runner_id\": 7, \"steps\": []}, $unstarted]}"
not_again "a run whose jobs were all skipped" "completed failure" "{\"jobs\": [$skipped]}"
not_again "a run that ran a step" "completed failure" \
    '{"jobs": [{"id": 91, "conclusion": "failure", "runner_id": 0, "steps": [{"name": "Build"}]}]}'

# A run that failed for its own reason after a lost one decides: exit 1.
(LOST=1; exits 1 "a lost run, then one whose step failed" cut "completed failure")
again 2 "a lost run, then one whose step failed"

# The limit up on a run still going: exit 75 only when a job of it waits for a
# runner and each that had one is green, or when a run before it lacked one,
# which took the time it needed, and no job of it failed or was cancelled. The
# run is cancelled before the tag goes.
awaiting='{"id": 90, "conclusion": null, "runner_id": 0, "steps": []}'
running='{"id": 95, "conclusion": null, "runner_id": 7, "steps": [{"name": "Test"}]}'
failed='{"id": 91, "conclusion": "failure", "runner_id": 7, "steps": [{"name": "Test"}]}'
# at_limit <code> <what> <status> <jobs>: run 1 is the one going at the limit;
# after_lost: run 2 is, after one GitHub gave no runner.
at_limit() { going 0 1 "$@"; }
after_lost() { going 1 40 "$1" "after a lost run, $2" "$3" "$4"; }
# going <lost runs> <limit> <code> <what> <status> <jobs>
going() {
    last=$(($1 + 1))
    (LOST=$1 LIMIT=$2 JOBS="{\"jobs\": [$6]}"; exits "$3" "$4" cut "$5 ")
    again "$last" "$4"
    [ "$(grep '^cancel' "$t/gh.calls")" = "cancel $last tag:1" ] || fail "$4: cancelled '$(grep '^cancel' "$t/gh.calls")', not run $last before the tag went"
}
at_limit 75 "a queued run with no runner" queued "$awaiting"
at_limit 75 "a run in progress with no runner" in_progress "$skipped, $awaiting"
at_limit 1 "a run with its runner" in_progress "$running"
at_limit 1 "a run with a job that has its runner" in_progress "$running, $awaiting"
at_limit 75 "a run whose macOS job alone waits, beside a green one" in_progress "$green, $skipped, $awaiting"
at_limit 1 "a run with a job that failed beside one that waits" in_progress "$failed, $awaiting"
at_limit 1 "a run with a job cancelled beside one that waits" in_progress "$cancelled, $awaiting"
after_lost 75 "a run with its runner" in_progress "$running"
after_lost 75 "a run with a green job, one that goes on and one that waits" in_progress "$green, $running, $awaiting"
after_lost 1 "a run with a job that failed" in_progress "$failed, $running"
after_lost 1 "a run with a job cancelled" in_progress "$cancelled, $running"
after_lost 1 "a run that waits for an approval" waiting "$awaiting"
after_lost 1 "a run with no job yet" queued ""
at_limit 1 "a run that waits for an approval" waiting "$awaiting"
at_limit 1 "a run that waits for another" pending "$awaiting"
at_limit 1 "a run with no job yet" queued ""
echo 5 >"$t/gh.fail-jobs"
at_limit 1 "a run whose jobs cannot be read" queued "$awaiting"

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

# The cut's two parts, as factorium.toml's [cut] runs them. prepare, its step,
# builds, and neither tags nor dispatches.
builds() { grep -c '^build ' "$t/cargo.calls" || true; }
fresh
: >"$t/cargo.calls"
run_mode prepare v1.2.3 "completed success" || fail "prepare fails"
[ "$(builds)" = 2 ] || fail "prepare ran $(builds) builds, not one for each target"
again 0 prepare

# publish, its wait, builds nothing, and its limit counts from its own start.
echo $(($(cat "$t/gh.clock") + 9000)) >"$t/gh.clock"
: >"$t/cargo.calls"
(LOST=2; run_mode publish v1.2.3 "completed success") || fail "publish fails after prepare"
[ ! -s "$t/cargo.calls" ] || fail "publish ran cargo: $(cat "$t/cargo.calls")"
again 3 "publish, two lost runs, then a green one"
# It hands factorium the 75 itself.
(LOST=99 LIMIT=45; exits 75 "every run lost" publish "completed success")
again 3 "publish, every run lost"

# publish takes only what prepare left for this version at this commit.
unprepared() {
    fresh
    if run_mode publish "$1" "completed success"; then fail "publish passes $2"; fi
    grep -q "packaging/release.sh prepare $1" "$t/out" || fail "publish does not name prepare $2"
    again 0 "publish $2"
}
unprepared v1.2.4 "a version not prepared"
git commit -q --allow-empty -m later
unprepared v1.2.3 "a commit not prepared"
git reset -q --soft HEAD~1

# terminated <seconds, or nothing> <RUN_ENDS> <LOST> <TERM_IN>: publish ended by
# TERM, that long after its start or where TERM_IN says; it cancels no run.
terminated() {
    fresh
    [ -z "$1" ] || echo $(($(cat "$t/gh.clock") + $1)) >"$t/gh.term"
    if (LOST=$3 TERM_IN=$4; run_mode publish v1.2.3 "$2"); then fail "publish ended by TERM passes"; fi
    rm -f "$t/gh.term"
    grep -q "^cancel" "$t/gh.calls" && fail "publish cancelled a run on TERM"
    return 0
}
# left <what>: TERM left the run 1 and its tag both, and publish said so.
left() {
    [ "$(tagged)" = "$head" ] || fail "TERM took away the tag of $1"
    grep -q "^release: stopped: .*v1.2.3.*/actions/runs/1$" "$t/out" || fail "publish does not say it left $1"
    git push -q origin :refs/tags/v1.2.3
}
terminated 10 "queued " 0 ""
left "a run going"
terminated "" "completed success" 0 formula
left "a green run"
# With no run that would publish it, after one never given a runner or before
# the first is dispatched, the tag goes.
terminated 10 "queued " 1 ""
again 1 "TERM after a lost run"
terminated "" "queued " 0 dispatch
again 0 "TERM before a run"
[ "$(grep -c . "$t/gh.lists")" = 1 ] || fail "TERM before a run looks for one, which its 2s do not hold"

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
