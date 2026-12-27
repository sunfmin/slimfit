#!/bin/sh
# End to end: the real slimfit binary on a fresh git copy of each sample in
# testdata/, with the language's real tools. For each language:
#   init                      → baseline written
#   next --all                → an `uncovered` task names the `unused` function's file;
#                               for rust, go and python, whose test runs record each
#                               test's lines, a `redundant-test` task names a copy of
#                               the add test
#   check                     → passes
#   add an untested function  → check's uncovered_lines trend names its lines as
#                               a new span (a trend: it fails no check)
# For go, swift, python and moonbit, and with E2E_MUTANTS=1 for rust (the presets whose
# mutants tool lists a change's mutants and runs them by name; nothing
# mutates a whole sample), after the injection:
#   check --mutants           → lists the injected lines' mutants
#   check --mutants <2 picks> → the tool runs only those two of the untested
#                               function, and their survivors fail the check;
#                               cargo-mutants and Go's mutator run each with
#                               only the tests that ran its function (none)
#   next --all                → a `surviving-mutant` task in the injected
#                               file, from the same measurement (cached; no
#                               mutant runs again)
# For rust, a function and its test that build only with a cargo feature,
# which the suite's `test_args` names (`--features extra`):
#   check                     → that test ran, in the JUnit report, the reach
#                               and the coverage
#   check --mutants <a pick>  → (E2E_MUTANTS=1) a mutant of that function,
#                               killed by that test; then, with that test
#                               kept out by `$SLIMFIT_MUTANT` in `test_args`,
#                               the same pick survives, the test still measured
# and (E2E_MUTANTS=1) a const no test asserts, a test that needs `.git`, which
# cargo-mutants' copy has not, and one that fails if an instrumented program
# leaves a file in the directory it runs in, and one that fails the first time
# it runs on a mutant:
#   check --mutants <2 picks> → the const's survives, `add`'s is killed,
#                               `killed_by` set, `failing_unmutated` names the
#                               first test alone, `failed_once` the last
# then, with a nextest setup script that fails under a `RUSTC_WRAPPER`:
#   check --mutants <a pick>  → killed: the coverage wrapper does not reach it
# and once it fails wherever `$SLIMFIT_MUTANT` is set:
#   check --mutants <a pick>  → fails, naming the script, after two test runs
# A language whose toolchain for this run is incomplete (cargo-mutants too
# under E2E_MUTANTS=1) is skipped, and the skip names what is missing.
# For go, after an edit of `add`'s line, with a test of both functions that
# fails only where `$SLIMFIT_MUTANT` is set, run before the others:
#   check --mutants <2 picks> → `add`'s is killed, `untested`'s survives, and
#                               `failing_unmutated` names that test alone
# For go, and with E2E_MUTANTS=1 for rust, then a function that allocates in a
# loop, and `mutants_memory = 256`:
#   check --mutants <a pick>  → the pick, whose loop never ends, is killed, its
#                               tests ended past 256 MiB, none of them left
# For go, then with `untested` asserted only by a test of another package,
# beside a test there that runs no source line:
#   check --mutants <a pick>  → killed: the test's own run counted the lines
#                               it ran there, and the pick ran it in its package
# For python, after an edit of `add`'s line, with such a test of `add`:
#   check --mutants <a pick>  → fails, naming the unmutated tests, not a pass
#                               with the pick unviable
# For moonbit, whose injection also adds `positive`, a binding under `&&`,
# and after an edit of `add`'s line:
#   check --mutants <2 picks> → `add`'s `+`→`-` killed, `positive`'s
#                               `&&`→`||` unviable (it drops the binding)
# then with a test that fails only where turtles runs mutants (`worker-`):
#   check --mutants <2 picks> → `untested`'s survives, `add`'s is killed, and
#                               `failing_unmutated` names that test alone
# then with a second suite, `--target native`, sharing `_build`:
#   check, add a function,
#   check                     → both suites measured: each report reads its
#                               own target's traces, not the other's from
#                               before the change
#                               ("conflicting trace metadata")
# then with a test that lists the module with `git ls-files`:
#   check --mutants <a pick>  → in the native suite alone: refused, the tests
#                               failing unmutated, as the copy has no git; with
#                               `mutants_copy_vcs = true`, killed
# moon and turtles (our fork, as crates/slimfit-service/src/tools.rs's TURTLES pins it) are
# looked for in ~/.moon/bin, where their installers put them.
# Usage: ./e2e.sh [rust|go|typescript|kotlin|swift|xcode|python|moonbit]...
set -eu
cd "$(dirname "$0")"
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
[ -d "$HOME/.moon/bin" ] && PATH="$HOME/.moon/bin:$PATH"
cargo build --release -q
bin="$PWD/target/release/slimfit"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Gates run without a shell rc, so JAVA_HOME may be unset: ask macOS for a
# JDK 21 (-F: fail rather than fall back to another version). An explicit
# JAVA_HOME wins.
if [ -z "${JAVA_HOME:-}" ] && [ -x /usr/libexec/java_home ]; then
  JAVA_HOME=$(/usr/libexec/java_home -F -v 21 2>/dev/null) && export JAVA_HOME || unset JAVA_HOME
fi

have() { command -v "$1" >/dev/null 2>&1; }
# Prints what the language's toolchain for this run lacks; nothing if whole.
missing() {
  m=""
  need() { have "$1" || m="$m $1"; }
  mut() { [ "${E2E_MUTANTS:-}" = 1 ] && need "$1"; return 0; }
  case "$1" in
    rust) need cargo-llvm-cov; need cargo-nextest; mut cargo-mutants ;;
    go) need go ;;
    typescript) need npm ;;
    python) need uv ;;
    # turtles: the build of our fork crates/slimfit-service/src/tools.rs pins; its --version is mooncakes'.
    moonbit)
      need moon; need uv
      build=$(sed -n 's/^pub const TURTLES_BUILD: &str = "\(.*\)";$/\1/p' crates/slimfit-service/src/tools.rs)
      { have turtles && [ -n "$build" ] && turtles --help 2>&1 | grep -qF -- "$build"; } || m="$m turtles ($build; slimfit doctor names its install)" ;;
    kotlin) [ -n "${JAVA_HOME:-}" ] && "$JAVA_HOME/bin/java" -version >/dev/null 2>&1 || m="$m java (JAVA_HOME)" ;;
    swift)
      need swift
      # Command Line Tools ship swift but not XCTest; only Xcode has it.
      { have xcrun && xcrun --find xctest >/dev/null 2>&1; } || m="$m XCTest (Xcode)" ;;
    xcode) need xcodebuild; need xcodegen; need xcrun ;;
  esac
  echo "${m# }"
}
# An untested function appended to the sample's source, per language.
inject() {
  case "$1" in
    rust) printf '\npub fn untested(x: i64) -> i64 {\n    let y = x * 3;\n    y - 1\n}\n' ;;
    go) printf '\nfunc Untested(x int) int {\n\ty := x * 3\n\treturn y - 1\n}\n' ;;
    typescript) printf '\nexport function untested(x: number): number {\n  const y = x * 3;\n  return y - 1;\n}\n' ;;
    kotlin) printf '\nfun untested(x: Int): Int {\n    val y = x * 3\n    return y - 1\n}\n' ;;
    swift|xcode) printf '\npublic func untested(_ x: Int) -> Int {\n    let y = x * 3\n    return y - 1\n}\n' ;;
    python) printf '\n\ndef untested(x):\n    y = x * 3\n    return y - 1\n' ;;
    # moon's coverage counts a straight run of lines as one: a branch gives it several.
    moonbit) printf '\n///|\npub fn untested(x : Int) -> Int {\n  if x > 3 {\n    x * 3\n  } else {\n    x - 1\n  }\n}\n\n///|\npub fn positive(x : Int?) -> Int {\n  if x is Some(v) && v > 0 {\n    v\n  } else {\n    0\n  }\n}\n' ;;
  esac >> "$(source_of "$1")"
}
source_of() {
  case "$1" in
    rust) echo src/lib.rs ;; go) echo calc.go ;; typescript) echo src/calc.ts ;;
    kotlin) echo src/main/kotlin/com/example/Calc.kt ;; swift) echo Sources/Calc/Calc.swift ;; xcode) echo Calc/Calc.swift ;;
    python) echo src/calc.py ;; moonbit) echo calc/calc.mbt ;;
  esac
}
# Runs `grow`'s pick in suite $1, the one whose name ends in $2, its tests
# under 256 MiB. The test writes its pid to $E2E_PID; `grow` itself panics at
# 2 GiB, should nothing end it.
grows() {
  E2E_PID="$out/pids"; export E2E_PID
  perl -0pi -e 's/^(preset = "'"$1"'"\n)/$1mutants_memory = 256\n/m' slimfit.toml
  "$bin" check --mutants >"$out/grow-list.json" 2>"$out/grow.log" || { tail -20 "$out/grow.log"; exit 1; }
  grow=$(json "[c['name'] for c in d['candidates']['$1'] if c['name'].endswith('$2')][0]" <"$out/grow-list.json")
  "$bin" check --mutants "$grow" --why "its end" >"$out/grow.json" 2>>"$out/grow.log" || :
  json "[p['outcome'] for p in d['mutated']['$1']['picks']], d['mutated']['$1'].get('failing_unmutated')" <"$out/grow.json" \
    | grep -qxF "['killed'] None" && grep -rqh "past the suite's mutants_memory (256): ended" .slimfit/out/"$1" \
    || { echo "e2e $1: a mutant that allocates without end was not ended at its memory" >&2; cat "$out/grow.json"; tail -20 "$out/grow.log"; exit 1; }
  for pid in $(cat "$E2E_PID"); do
    ! kill -0 "$pid" 2>/dev/null || { echo "e2e $1: a test ended at its memory is left: $pid" >&2; exit 1; }
  done
}
json() { uv run --no-project python -c "import json,sys; d=json.load(sys.stdin); print($1)"; }

langs=${*:-rust go typescript kotlin swift xcode python moonbit}
failed=0
for lang in $langs; do
  lack=$(missing "$lang")
  if [ -n "$lack" ]; then
    echo "e2e $lang: SKIP (missing: $lack)"
    continue
  fi
  if [ "$lang" = moonbit ]; then
    uv run --no-project python tests/moonbit_rethink.py "$bin"
  fi
  dir="$work/$lang"
  # What slimfit answers goes outside the sample: a file in its tree would
  # change the tree, and so miss the measurement cached for it.
  out="$work/$lang.out"
  mkdir "$out"
  cp -R "testdata/$lang" "$dir"
  (
    cd "$dir"
    rm -rf reports .out target build .build node_modules _build
    [ "$lang" = typescript ] && npm ci --silent >/dev/null 2>&1
    git init -q && git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm sample
    start=$(date +%s)
    "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
    # The branch changes land on: what the injection adds is the change.
    perl -0pi -e 's/^\[check\]\n/[check]\ntarget = "base"\n/m' slimfit.toml
    grep -qx 'target = "base"' slimfit.toml || { echo "e2e: no [check] in slimfit.toml to set the target in" >&2; exit 1; }
    git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm slimfit && git branch base
    "$bin" next --all >"$out/next.json" 2>/dev/null
    json '[t["kind"] for t in d["tasks"]]' <"$out/next.json" | grep -q uncovered
    case $lang in
      rust | go | python)
        json '[c["test"] for t in d["tasks"] if t["kind"] == "redundant-test" for c in t["evidence"]["candidates"]]' <"$out/next.json" \
          | grep -qiE 'adds|slow' || { echo "e2e $lang: no redundant-test task" >&2; cat "$out/next.json" >&2; exit 1; }
        ;;
    esac
    "$bin" check >/dev/null 2>&1
    inject "$lang"
    "$bin" check >"$out/check.json" 2>/dev/null || :
    json '[s["file"] for t in d["verdict"]["uncovered_lines"] for s in t["new_spans"]]' <"$out/check.json" \
      | grep -qF "$(source_of "$lang")" || { echo "e2e $lang: no new uncovered span" >&2; cat "$out/check.json" >&2; exit 1; }
    if [ "$lang" = python ] || [ "$lang" = go ] || [ "$lang" = swift ] || [ "$lang" = moonbit ] || { [ "${E2E_MUTANTS:-}" = 1 ] && [ "$lang" = rust ]; }; then
      # What another suite's mutator leaves in slimfit's own cache, a link
      # to nothing among it, is none of this suite's tree: turtles stopped at it.
      [ "$lang" = moonbit ] && mkdir -p .slimfit/out/x && ln -s missing .slimfit/out/x/link
      "$bin" check --mutants >"$out/list.json" 2>"$out/list.log" || { tail -20 "$out/list.log"; exit 1; }
      pick() { json "[c['name'] for c in d['candidates']['$lang'] if c['function'].lower() == 'untested'][$1]" <"$out/list.json"; }
      first=$(pick 0) second=$(pick 1)
      "$bin" check --mutants "$first" "$second" --why "its result" "its result" >"$out/change.json" 2>"$out/change.log" \
        && { echo "check --mutants passed the untested function" >&2; exit 1; }
      json "[p['outcome'] for p in d['mutated']['$lang']['picks']]" <"$out/change.json" \
        | grep -qx "\['survived', 'survived'\]" || { cat "$out/change.json"; tail -20 "$out/change.log"; exit 1; }
      if [ "$lang" = rust ]; then
        grep -qh "^slimfit: src/lib.rs:[0-9]*: 0 of [0-9]* tests run its function" .slimfit/out/rust/mutants.out/log/*.log \
          || { echo "the untested function's mutants ran tests" >&2; tail -20 "$out/change.log"; exit 1; }
      fi
      if [ "$lang" = go ]; then
        grep -q "^go-mutants: calc.go:[0-9]*:[0-9]*: .* in Untested: 0 of [0-9]* tests run its function" .slimfit/out/go/mutants.log \
          || { echo "the untested function's mutants ran tests" >&2; tail -20 "$out/change.log"; exit 1; }
      fi
      "$bin" next --all 2>/dev/null | json '[t["files"] for t in d["tasks"] if t["kind"] == "surviving-mutant"]' \
        | grep -qF "$(source_of "$lang")" || { echo "no surviving-mutant task in $(source_of "$lang")" >&2; exit 1; }
    fi
    if [ "$lang" = go ]; then
      perl -pi -e 's/^\treturn a \+ b$/\treturn a + b \/\/ a change/' calc.go
      printf 'package calc\n\nimport (\n\t"os"\n\t"testing"\n)\n\nfunc TestNotOnAMutant(t *testing.T) {\n\tUntested(Add(1, 1))\n\tif os.Getenv("SLIMFIT_MUTANT") != "" {\n\t\tt.Fatal("a mutant")\n\t}\n}\n' > a_test.go
      "$bin" check --mutants >"$out/list2.json" 2>"$out/list2.log" || { tail -20 "$out/list2.log"; exit 1; }
      add=$(json "[c['name'] for c in d['candidates']['go'] if c['function'] == 'Add'][0]" <"$out/list2.json")
      untested=$(json "[c['name'] for c in d['candidates']['go'] if c['function'] == 'Untested'][0]" <"$out/list2.json")
      "$bin" check --mutants "$add" "$untested" --why "its sum" "its result" >"$out/fails.json" 2>"$out/fails.log" || :
      json "[p['outcome'] for p in d['mutated']['go']['picks']], d['mutated']['go'].get('failing_unmutated')" <"$out/fails.json" \
        | grep -qxF "['killed', 'survived'] ['example.com/calc::TestNotOnAMutant']" \
        || { echo "e2e go: a test that fails with no mutant killed one, or is not named" >&2; cat "$out/fails.json"; tail -20 "$out/fails.log"; exit 1; }
      cat >> calc.go <<'GO'

func Grow(n int) int {
	held := []byte{}
	for i := 0; i < n; i++ {
		held = append(held, make([]byte, 1<<20)...)
		if len(held) > 2<<30 {
			panic("not ended")
		}
	}
	return len(held)
}
GO
      cat > grow_test.go <<'GO'
package calc

import (
	"fmt"
	"os"
	"testing"
)

func TestGrows(t *testing.T) {
	pids, _ := os.OpenFile(os.Getenv("E2E_PID"), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
	fmt.Fprintln(pids, os.Getpid())
	if Grow(3) != 3<<20 {
		t.Fatal("not 3 MiB")
	}
}
GO
      grows go "replace ++ with -- in Grow"
      rm a_test.go && mkdir api
      printf 'package api\n\nimport (\n\t"testing"\n\n\t"example.com/calc"\n)\n\nfunc TestUntested(t *testing.T) {\n\tif calc.Untested(2) != 5 {\n\t\tt.Fatal("not 5")\n\t}\n}\n\nfunc TestRunsNoSource(t *testing.T) {}\n' > api/api_test.go
      "$bin" check --mutants >"$out/list3.json" 2>"$out/list3.log" || { tail -20 "$out/list3.log"; exit 1; }
      untested=$(json "[c['name'] for c in d['candidates']['go'] if c['function'] == 'Untested'][0]" <"$out/list3.json")
      "$bin" check --mutants "$untested" --why "its result" >"$out/across.json" 2>"$out/across.log" || :
      json "[p['outcome'] for p in d['mutated']['go']['picks']]" <"$out/across.json" | grep -qx "\['killed'\]" \
        && grep -q "^go-mutants: calc.go:[0-9]*:[0-9]*: .* in Untested: 1 of [0-9]* tests run its function" .slimfit/out/go/mutants.log \
        || { echo "e2e go: a test of another package did not kill the mutant it asserts" >&2; cat "$out/across.json"; tail -20 "$out/across.log"; exit 1; }
    fi
    if [ "$lang" = python ]; then
      perl -pi -e 's/^    return a \+ b$/    return a + b  # a change/' src/calc.py
      printf 'import os\n\nfrom calc import add\n\n\ndef test_not_on_a_mutant():\n    add(1, 1)\n    assert "SLIMFIT_MUTANT" not in os.environ\n' > tests/test_a.py
      "$bin" check --mutants >"$out/list2.json" 2>"$out/list2.log" || { tail -20 "$out/list2.log"; exit 1; }
      add=$(json "[c['name'] for c in d['candidates']['python'] if c['function'] == 'add'][0]" <"$out/list2.json")
      "$bin" check --mutants "$add" --why "its sum" >"$out/fails.json" 2>"$out/fails.log" || :
      grep -q "the tests fail on the unmutated tree" "$out/fails.json" \
        || { echo "e2e python: tests that fail with no mutant did not fail the run" >&2; cat "$out/fails.json"; tail -20 "$out/fails.log"; exit 1; }
    fi
    if [ "$lang" = moonbit ]; then
      perl -pi -e 's/^  a \+ b$/  a + b \/\/ a change/' calc/calc.mbt
      "$bin" check --mutants >"$out/list2.json" 2>"$out/list2.log" || { tail -20 "$out/list2.log"; exit 1; }
      kill=$(json "[c['name'] for c in d['candidates']['moonbit'] if c['function'] == 'add' and 'replace + with -' in c['name']][0]" <"$out/list2.json")
      unviable=$(json "[c['name'] for c in d['candidates']['moonbit'] if c['function'] == 'positive' and 'replace && with ||' in c['name']][0]" <"$out/list2.json")
      "$bin" check --mutants "$kill" "$unviable" --why "its sum" "its binding" >"$out/change2.json" 2>"$out/change2.log" || :
      json "[p['outcome'] for p in d['mutated']['moonbit']['picks']]" <"$out/change2.json" \
        | grep -qx "\['killed', 'unviable'\]" || { cat "$out/change2.json"; tail -20 "$out/change2.log"; exit 1; }
      untested=$(json "[c['name'] for c in d['candidates']['moonbit'] if c['function'] == 'untested'][0]" <"$out/list2.json")
      printf 'import {\n  "moonbitlang/core/env",\n} for "test"\n' >> calc/moon.pkg
      printf '///|\ntest "not where the mutants run" {\n  assert_false(@env.current_dir().unwrap_or("").contains("/worker-"))\n}\n' > calc/copy_test.mbt
      "$bin" check --mutants "$untested" "$kill" --why "its result" "its sum" >"$out/copy.json" 2>"$out/copy.log" || :
      json "[p['outcome'] for p in d['mutated']['moonbit']['picks']], d['mutated']['moonbit'].get('failing_unmutated')" <"$out/copy.json" \
        | grep -qxF "['survived', 'killed'] ['example/calc/calc::copy_test.mbt::not where the mutants run']" \
        || { echo "e2e moonbit: a test that fails with no mutant killed one, or is not named" >&2; cat "$out/copy.json"; tail -20 "$out/copy.log"; exit 1; }
      rm calc/copy_test.mbt && git checkout -q -- calc/moon.pkg
      perl -0pi -e 's/^(\[check\]\n)/[[suite]]\nname = "native"\npreset = "moonbit"\nroot = "."\ntest_args = "--target native"\n\n$1/m' slimfit.toml
      "$bin" check >"$out/targets.json" 2>"$out/targets.log" || :
      printf '\n///|\npub fn twice(x : Int) -> Int {\n  x * 2\n}\n' >> calc/calc.mbt
      "$bin" check >"$out/targets2.json" 2>>"$out/targets.log" || :
      json "sorted(d['metrics'])" <"$out/targets2.json" | grep -qx "\['moonbit', 'native'\]" \
        || { echo "e2e moonbit: a suite read another target's traces" >&2; cat "$out/targets2.json"; exit 1; }
      # A test that lists the module through git, as tide-cli's test-names.sh
      # does: the copy the mutants run in has no git unless mutants_copy_vcs
      # is set, and then the tests fail with no mutant. It runs a process, so
      # only the native suite is kept: the picks run in it alone.
      perl -0pi -e 's/^\[\[suite\]\]\nname = "moonbit"\n(?:.+\n)*\n?//m' slimfit.toml
      ! grep -qx 'name = "moonbit"' slimfit.toml || { echo "e2e moonbit: suite moonbit was not dropped" >&2; cat slimfit.toml; exit 1; }
      git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm targets && git branch -f base
      perl -pi -e 's/^  a \+ b .*$/  a + b \/\/ another change/' calc/calc.mbt
      printf 'import {\n  "moonbitlang/core/async",\n  "moonbitlang/core/async/process",\n} for "wbtest"\n' >> calc/moon.pkg
      printf '///|\nasync test "lists the module through git" {\n  let r = @process.run("git", ["ls-files"], stdout=Collect, stderr=Collect)\n  assert_true(r.stdout_text().contains("calc/calc.mbt"))\n}\n' > calc/git_wbtest.mbt
      "$bin" check --mutants >"$out/list4.json" 2>"$out/list4.log" || { tail -20 "$out/list4.log"; exit 1; }
      kill=$(json "[c['name'] for c in d['candidates']['native'] if c['function'] == 'add' and 'replace + with -' in c['name']][0]" <"$out/list4.json")
      "$bin" check --mutants "$kill" --why "its sum" >"$out/nogit.json" 2>"$out/nogit.log" || :
      grep -q "the tests fail on the unmutated tree" "$out/nogit.json" \
        || { echo "e2e moonbit: a test that reads git passed in a copy with none" >&2; cat "$out/nogit.json"; tail -20 "$out/nogit.log"; exit 1; }
      perl -0pi -e 's/^(test_args = "--target native"\n)/$1mutants_copy_vcs = true\n/m' slimfit.toml
      "$bin" check --mutants "$kill" --why "its sum" >"$out/git.json" 2>"$out/git.log" || :
      json "[p['outcome'] for p in d['mutated']['native']['picks']]" <"$out/git.json" | grep -qx "\['killed'\]" \
        || { echo "e2e moonbit: mutants_copy_vcs gave the copy no git a test could list it with" >&2; cat "$out/git.json"; tail -20 "$out/git.log"; exit 1; }
    fi
    if [ "$lang" = rust ]; then
      printf '\n#[cfg(feature = "extra")]\npub fn quadruple(x: i64) -> i64 {\n    x * 4\n}\n\n#[cfg(feature = "extra")]\n#[test]\nfn quadruples() {\n    assert_eq!(quadruple(3), 12);\n}\n' >> src/lib.rs
      perl -0pi -e 's/^(preset = "rust"\n)/$1test_args = "--features extra"\n/m' slimfit.toml
      grep -qx 'test_args = "--features extra"' slimfit.toml || { echo "e2e: no rust suite in slimfit.toml" >&2; exit 1; }
      "$bin" check >"$out/feature.json" 2>"$out/feature.log" || :
      grep -q 'name="quadruples"' target/nextest/default/junit.xml \
        && grep -q 'quadruples' .slimfit/out/rust/reach.txt \
        && grep -q '^FNDA:[1-9][0-9]*,.*quadruple' .slimfit/out/rust/lcov.info \
        || { echo "e2e rust: the feature's test did not run" >&2; tail -20 "$out/feature.log"; exit 1; }
      if [ "${E2E_MUTANTS:-}" = 1 ]; then
        "$bin" check --mutants >"$out/feature-list.json" 2>>"$out/feature.log" || { tail -20 "$out/feature.log"; exit 1; }
        fpick=$(json "[c['name'] for c in d['candidates']['rust'] if c['function'] == 'quadruple'][0]" <"$out/feature-list.json")
        "$bin" check --mutants "$fpick" --why "its result" >"$out/feature-change.json" 2>>"$out/feature.log" || :
        json "[p['outcome'] for p in d['mutated']['rust']['picks']]" <"$out/feature-change.json" \
          | grep -qx "\['killed'\]" || { echo "e2e rust: the feature's mutant was not killed" >&2; cat "$out/feature-change.json"; tail -20 "$out/feature.log"; exit 1; }
        perl -pi -e 's/^test_args = .*/test_args = \x27--features extra \${SLIMFIT_MUTANT:+-E "not test(=quadruples)"}\x27/' slimfit.toml
        "$bin" check --mutants "$fpick" --why "its result" >"$out/kept-out.json" 2>>"$out/feature.log" || :
        json "[p['outcome'] for p in d['mutated']['rust']['picks']]" <"$out/kept-out.json" | grep -qx "\['survived'\]" \
          && grep -q 'quadruples' .slimfit/out/rust/reach.txt \
          || { echo "e2e rust: a test kept out of mutant runs ran on one, or was not measured" >&2; cat "$out/kept-out.json"; tail -20 "$out/feature.log"; exit 1; }
        perl -ni -e 'print unless /^test_args = /' slimfit.toml
        perl -pi -e 's/^    a \+ b$/    a + b \/\/ a change/' src/lib.rs
        cat >> src/lib.rs <<'RUST'

pub const WEEK: u64 = 7 * 86_400;

#[test]
fn needs_git() {
    assert!(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".git").exists());
}

#[test]
fn leaves_no_file() {
    let dir = std::env::temp_dir().join(format!("calc-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let program = std::env::current_exe().unwrap();
    std::process::Command::new(program).arg("--list").current_dir(&dir).output().unwrap();
    let left = std::fs::read_dir(&dir).unwrap().count();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(left, 0);
}

#[test]
fn fails_once() {
    let once = std::env::var("E2E_ONCE").unwrap();
    assert!(std::env::var("SLIMFIT_MUTANT").is_err() || std::fs::File::create_new(once).is_err());
}
RUST
        export E2E_ONCE="$out/failed-once"
        "$bin" check --mutants >"$out/copy-list.json" 2>"$out/copy.log" || { tail -20 "$out/copy.log"; exit 1; }
        named() { json "[c['name'] for c in d['candidates']['rust'] if c['function'] == '$1' and c['name'].endswith('$2')][0]" <"$out/copy-list.json"; }
        week=$(named "" "replace * with +") add=$(named add "replace + with - in add")
        "$bin" check --mutants "$week" "$add" --why "its value" "its sum" >"$out/copy.json" 2>>"$out/copy.log" || :
        json "[p['outcome'] for p in d['mutated']['rust']['picks']], d['mutated']['rust'].get('failing_unmutated'), d['mutated']['rust'].get('failed_once')" <"$out/copy.json" \
          | grep -qxF "['survived', 'killed'] ['calc::needs_git'] ['calc::fails_once']" \
          && json "len(d['mutated']['rust']['picks'][1].get('killed_by', []))" <"$out/copy.json" | grep -qx '[1-9]' \
          || { echo "e2e rust: a test that fails with no mutant, or once on one, killed one, or is not named" >&2; cat "$out/copy.json"; tail -20 "$out/copy.log"; exit 1; }
        cat >> src/lib.rs <<'RUST'

pub fn grow(n: i64) -> usize {
    let (mut held, mut i) = (Vec::new(), 0);
    while i < n {
        held.extend(vec![1u8; 1 << 20]);
        assert!(held.len() < 2 << 30, "not ended");
        i += 1;
    }
    held.len()
}

#[test]
fn grows() {
    use std::io::Write;
    let pids = std::env::var("E2E_PID").unwrap();
    let mut pids = std::fs::OpenOptions::new().append(true).create(true).open(pids).unwrap();
    writeln!(pids, "{}", std::process::id()).unwrap();
    assert_eq!(grow(3), 3 << 20);
}
RUST
        grows rust "replace += with -= in grow"
        mkdir -p .config
        cat > .config/nextest.toml <<'TOML'
experimental = ["setup-scripts"]
[scripts.setup.workers]
command = "sh workers.sh"
[[profile.default.scripts]]
filter = "all()"
setup = "workers"
TOML
        echo '[ -z "${RUSTC_WRAPPER:-}" ]' > workers.sh
        "$bin" check --mutants "$add" --why "its sum" >"$out/script.json" 2>"$out/script.log" || :
        json "[p['outcome'] for p in d['mutated']['rust']['picks']]" <"$out/script.json" | grep -qx "\['killed'\]" \
          || { echo "e2e rust: the coverage wrapper reached a setup script" >&2; cat "$out/script.json"; tail -20 "$out/script.log"; exit 1; }
        echo '[ -z "${SLIMFIT_MUTANT:-}" ]' > workers.sh
        # Bounded: it once never ended.
        perl -e 'setpgrp; $SIG{ALRM} = sub { kill KILL => -$$ }; alarm 300; system @ARGV; exit($? >> 8)' \
          "$bin" check --mutants "$add" --why "its sum" >"$out/script.json" 2>"$out/script.log" || :
        grep -q 'setup script `workers` failed' "$out/script.json" \
          && [ "$(cat .slimfit/out/rust/mutants.out/log/*.log | grep -c 'Nextest run ID')" = 2 ] \
          || { echo "e2e rust: a failed setup script is not named, or ran again" >&2; cat "$out/script.json"; tail -20 "$out/script.log"; exit 1; }
      fi
    fi
    echo "e2e $lang: ok ($(( $(date +%s) - start ))s)"
  ) || { echo "e2e $lang: FAILED"; failed=1; }
done
# With E2E_MUTANTS=1 for rust, testdata/rust-outside: a suite whose root, a/,
# reaches ../b/ through [workspace.dependencies], which cargo-mutants' copy
# of a/ does not rewrite. After a change adds `sub` and its test:
#   check --mutants <a pick>       → killed, not unviable
#   check --sample 1 --target base → its drawn mutant built: killed or survived
case " $langs " in *" rust "*)
  if [ "${E2E_MUTANTS:-}" = 1 ] && [ -z "$(missing rust)" ]; then
    dir="$work/rust-outside" out="$work/rust-outside.out"
    mkdir "$out" && cp -R testdata/rust-outside "$dir"
    (
      cd "$dir"
      commit() { git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm "$1"; }
      start=$(date +%s)
      git init -q && commit sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      commit slimfit && git branch base
      perl -0pi -e 's/\n#\[cfg\(test\)\]\nmod tests \{\n/\npub fn sub(x: i64, y: i64) -> i64 {\n    b::offset(x) - y\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn subs() {\n        assert_eq!(super::sub(5, 2), 4);\n    }\n\n/' a/core/src/lib.rs
      grep -q 'fn subs' a/core/src/lib.rs || { echo "e2e rust-outside: sub not added" >&2; exit 1; }
      "$bin" check --mutants >"$out/list.json" 2>"$out/list.log" || { tail -20 "$out/list.log"; exit 1; }
      pick=$(json "[c['name'] for c in d['candidates']['a'] if c['function'] == 'sub' and '-' in c['name'].split(':')[-1] and 'with +' in c['name']][0]" <"$out/list.json")
      "$bin" check --mutants "$pick" --why "its sign" >"$out/change.json" 2>"$out/change.log" || :
      json "[p['outcome'] for p in d['mutated']['a']['picks']]" <"$out/change.json" | grep -qx "\['killed'\]" \
        || { echo "e2e rust-outside: the pick was not killed" >&2; cat "$out/change.json"; tail -20 "$out/change.log"; exit 1; }
      "$bin" check --sample 1 --target base >"$out/sample.json" 2>"$out/sample.log" || :
      json "[m['outcome'] for m in d['sampled']['record']['drawn']['a']]" <"$out/sample.json" | grep -qxE "\['(killed|survived)'\]" \
        || { echo "e2e rust-outside: the sample did not build" >&2; cat "$out/sample.json"; tail -20 "$out/sample.log"; exit 1; }
      echo "e2e rust-outside: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e rust-outside: FAILED"; failed=1; }
    # testdata/rust-loop: a suite whose root, cli/, reaches ../modules/m,
    # which reaches back into it, to cli/crates/abi. After a change to abi's
    # line, which only worker's test reaches, through m:
    #   check --mutants <a pick>  → killed: m built against the mutated abi
    # And with cli/ a repository of its own, m outside it, which no copy of
    # cli/ can load:
    #   check --mutants <a pick>  → fails, naming cargo's error, not a pass
    #                               with the pick unviable
    dir="$work/rust-loop" out="$work/rust-loop.out"
    mkdir "$out" && cp -R testdata/rust-loop "$dir"
    (
      cd "$dir"
      commit() { git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm "$1"; }
      start=$(date +%s)
      git init -q && commit sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      commit slimfit && git branch base
      change() {
        perl -pi -e 's/x \+ 1/x + 2/' cli/crates/abi/src/lib.rs
        perl -pi -e 's/work\(3\), 8/work(3), 10/' cli/crates/worker/src/lib.rs
      }
      change
      "$bin" check --mutants >"$out/list.json" 2>"$out/list.log" || { tail -20 "$out/list.log"; exit 1; }
      pick=$(json "[c['name'] for c in d['candidates']['cli'] if c['function'] == 'base' and 'replace + with - in base' in c['name']][0]" <"$out/list.json")
      "$bin" check --mutants "$pick" --why "its sign" >"$out/change.json" 2>"$out/change.log" || :
      json "[p['outcome'] for p in d['mutated']['cli']['picks']]" <"$out/change.json" | grep -qx "\['killed'\]" \
        || { echo "e2e rust-loop: the pick was not killed" >&2; cat "$out/change.json"; tail -20 "$out/change.log"; exit 1; }
      git checkout -q -- cli && git -C cli init -q && cp slimfit.toml cli/ && perl -pi -e 's/^root = "cli"/root = "."/' cli/slimfit.toml
      (cd cli && commit alone && "$bin" init >/dev/null 2>"$out/alone-init.log" && commit slimfit && git branch base) \
        || { tail -20 "$out/alone-init.log"; exit 1; }
      change
      if (cd cli && "$bin" check --mutants "$pick" --why "its sign" >"$out/alone.json" 2>"$out/alone.log"); then
        echo "e2e rust-loop: an unloadable workspace passed" >&2; cat "$out/alone.json"; exit 1
      fi
      grep -q "cargo could not load the workspace.*error: failed to load manifest" "$out/alone.json" \
        || { echo "e2e rust-loop: the failure does not name cargo's error" >&2; cat "$out/alone.json"; exit 1; }
      echo "e2e rust-loop: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e rust-loop: FAILED"; failed=1; }
    # testdata/rust-climbs: a suite whose member server-core has its sources
    # at `[lib] path = "../src/core.rs"`, which cargo-mutants names
    # crates/server/core/../src/*.rs, beside a crate with a src/work.rs of its
    # own. After a change to add's and late's lines:
    #   check --mutants                → lists their mutants, at the file's path
    #   check --mutants <2 picks>      → add's killed and late's survived, each
    #                                    run with its function's one test
    #   check --sample 1 --target base → its drawn mutant, of that file, built
    dir="$work/rust-climbs" out="$work/rust-climbs.out"
    mkdir "$out" && cp -R testdata/rust-climbs "$dir"
    (
      cd "$dir"
      rm -rf reports
      commit() { git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm "$1"; }
      start=$(date +%s)
      git init -q && commit sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      commit slimfit && git branch base
      file=cli/crates/server/src/work.rs
      perl -pi -e 's/^    (x \+ y|age > 7)$/    $1 \/\/ a change/' $file
      "$bin" check --mutants >"$out/list.json" 2>"$out/list.log" || { tail -20 "$out/list.log"; exit 1; }
      json "sorted({(c['file'], c['function']) for c in d['candidates']['cli']})" <"$out/list.json" \
        | grep -qxF "[('$file', 'add'), ('$file', 'late')]" \
        || { echo "e2e rust-climbs: the changed lines' mutants are not listed" >&2; cat "$out/list.json"; exit 1; }
      named() { json "[c['name'] for c in d['candidates']['cli'] if c['name'].endswith('$1')][0]" <"$out/list.json"; }
      add=$(named "replace + with - in add") late=$(named "replace > with >= in late")
      "$bin" check --mutants "$add" "$late" --why "its sum" "its bound" >"$out/change.json" 2>"$out/change.log" || :
      json "[p['outcome'] for p in d['mutated']['cli']['picks']]" <"$out/change.json" | grep -qx "\['killed', 'survived'\]" \
        && [ "$(cat .slimfit/out/cli/mutants.out/log/*.log | grep -c "^slimfit: crates/server/src/work.rs:[0-9]*: 1 of 3 tests run its function")" = 2 ] \
        || { echo "e2e rust-climbs: the picks did not run as their tests say" >&2; cat "$out/change.json"; tail -20 "$out/change.log"; exit 1; }
      commit "a change"
      "$bin" check --sample 1 --target base >"$out/sample.json" 2>"$out/sample.log" || :
      json "[(m['name'].split(':')[0], m['outcome'] in ('killed', 'survived')) for m in d['sampled']['record']['drawn']['cli']][-1]" <"$out/sample.json" \
        | grep -qxF "('crates/server/core/../src/work.rs', True)" \
        || { echo "e2e rust-climbs: the sample did not draw and build one" >&2; cat "$out/sample.json"; tail -20 "$out/sample.log"; exit 1; }
      echo "e2e rust-climbs: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e rust-climbs: FAILED"; failed=1; }
  fi ;;
esac
# testdata/swift-outside: suite app, whose Package.swift depends on ../lib by
# path, and suite linked, whose Sources/Shared links to ../../shared/Shared,
# outside its root. After a change adds a function and its test to each:
#   check --mutants <a pick in each> → each killed, not the unmutated-copy
#                                      failure; each copy at its root's own
#                                      path, under the repository's name
case " $langs " in *" swift "*)
  if [ -z "$(missing swift)" ]; then
    dir="$work/swift-outside" out="$work/swift-outside.out"
    mkdir "$out" && cp -R testdata/swift-outside "$dir"
    (
      cd "$dir"
      commit() { git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm "$1"; }
      start=$(date +%s)
      git init -q && commit sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      commit slimfit && git branch base
      printf '\npublic func plusOne(_ x: Int) -> Int {\n    return quadruple(x) + 1\n}\n' >> app/Sources/App/App.swift
      perl -0pi -e 's/\n}\n$/\n\n    func testPlusOne() {\n        XCTAssertEqual(plusOne(1), 5)\n    }\n}\n/' app/Tests/AppTests/AppTests.swift
      printf '\npublic func minusOne(_ x: Int) -> Int {\n    return sextuple(x) - 1\n}\n' >> linked/Sources/Linked/Linked.swift
      perl -0pi -e 's/\n}\n$/\n\n    func testMinusOne() {\n        XCTAssertEqual(minusOne(1), 5)\n    }\n}\n/' linked/Tests/LinkedTests/LinkedTests.swift
      "$bin" check --mutants >"$out/list.json" 2>"$out/list.log" || { tail -20 "$out/list.log"; exit 1; }
      named() { json "[c['name'] for c in d['candidates']['$1'] if c['name'].endswith('$2')][0]" <"$out/list.json"; }
      app=$(named app "replace + with - in plusOne") linked=$(named linked "replace - with + in minusOne")
      "$bin" check --mutants "$app" "$linked" --why "its sum" "its difference" >"$out/change.json" 2>"$out/change.log" || :
      json "[p['outcome'] for s in ('app', 'linked') for p in d['mutated'][s]['picks']]" <"$out/change.json" | grep -qx "\['killed', 'killed'\]" \
        || { echo "e2e swift-outside: the picks were not killed" >&2; cat "$out/change.json"; tail -20 "$out/change.log"; exit 1; }
      for s in app linked; do
        [ -f ".slimfit/out/$s/swift-mutants-tree/swift-outside/$s/Package.swift" ] \
          || { echo "e2e swift-outside: $s's copy is not at its root's path" >&2; exit 1; }
      done
      echo "e2e swift-outside: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e swift-outside: FAILED"; failed=1; }
  fi ;;
esac
# testdata/swift-waits: Swift Testing's tests, run at once: one that works
# (0.6s of CPU) and others that only wait, one of them for longer.
#   five measurements → the one that works has the largest `seconds` in each
#   keep it as slow   → the next measurement proposes no slow-test
case " $langs " in *" swift "*)
  if [ -z "$(missing swift)" ]; then
    dir="$work/swift-waits" out="$work/swift-waits.out"
    mkdir "$out" && cp -R testdata/swift-waits "$dir" && rm -rf "$dir/reports"
    (
      cd "$dir"
      start=$(date +%s) burns='WaitsTests.WaitsTests::burns()'
      git init -q && git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      slowest() { json "max(d['suites'][0]['tests'], key=lambda t: t['cpu'])['id']" <.slimfit/out/measurement.json; }
      slow() { "$bin" next --all "$@" 2>>"$out/next.log" | json "[t['evidence']['test'] for t in d['tasks'] if t['kind'] == 'slow-test']"; }
      for run in 1 2 3 4 5; do
        [ "$run" = 1 ] || "$bin" check --fresh >"$out/check.json" 2>"$out/check.log" || { tail -20 "$out/check.log"; exit 1; }
        [ "$(slowest)" = "$burns" ] || { echo "e2e swift-waits: run $run: the slowest is $(slowest)" >&2; exit 1; }
      done
      [ "$(slow)" = "['$burns']" ] || { echo "e2e swift-waits: slow-test tasks: $(slow)" >&2; exit 1; }
      "$bin" keep "$burns" --kind slow-test --reason "its time is what it checks" >/dev/null 2>"$out/keep.log" || { tail -20 "$out/keep.log"; exit 1; }
      [ "$(slow --fresh)" = "[]" ] || { echo "e2e swift-waits: a kept test is proposed again" >&2; exit 1; }
      echo "e2e swift-waits: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e swift-waits: FAILED"; failed=1; }
  fi ;;
esac
# testdata/swift-modules: libraries A and B, each with a test target of its own,
# of which SwiftPM may build a bundle each:
#   init → the lines of both libraries are in the measurement
case " $langs " in *" swift "*)
  if [ -z "$(missing swift)" ]; then
    dir="$work/swift-modules" out="$work/swift-modules.out"
    mkdir "$out" && cp -R testdata/swift-modules "$dir" && rm -rf "$dir/reports"
    (
      cd "$dir"
      start=$(date +%s)
      git init -q && git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      measured=$(json "sorted(d['suites'][0]['lines'])" <.slimfit/out/measurement.json)
      [ "$measured" = "['Sources/A/A.swift', 'Sources/B/B.swift']" ] \
        || { echo "e2e swift-modules: the sources measured are $measured" >&2; exit 1; }
      echo "e2e swift-modules: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e swift-modules: FAILED"; failed=1; }
  fi ;;
esac
# testdata/xcode-app: an app, a framework and a test bundle whose
# CFBundleExecutable names differ from their bundle names:
#   init → the lines of both the app and the framework are in the measurement
case " $langs " in *" xcode "*)
  if [ -z "$(missing xcode)" ]; then
    dir="$work/xcode-app" out="$work/xcode-app.out"
    mkdir "$out" && cp -R testdata/xcode-app "$dir" && rm -rf "$dir/reports"
    (
      cd "$dir"
      start=$(date +%s)
      git init -q && git add -A && git -c user.email=e2e@slimfit -c user.name=e2e commit -qm sample
      "$bin" init >/dev/null 2>"$out/init.log" || { tail -20 "$out/init.log"; exit 1; }
      measured=$(json "sorted(d['suites'][0]['lines'])" <.slimfit/out/measurement.json)
      [ "$measured" = "['App/App.swift', 'Core/Core.swift']" ] \
        || { echo "e2e xcode-app: the sources measured are $measured" >&2; exit 1; }
      echo "e2e xcode-app: ok ($(( $(date +%s) - start ))s)"
    ) || { echo "e2e xcode-app: FAILED"; failed=1; }
  fi ;;
esac
exit $failed
