# The Swift preset's test command. One plain run gives the tests report and
# the coverage: XCTest writes xunit only with --parallel, and one worker runs
# its tests one at a time. Swift Testing runs its own at once in one process
# whatever the workers, so a duration it reports holds the waits of the
# others. In a package with such tests, each test then runs again on its own
# in a process of its own, many at once at background priority, and the
# shell's `times` after it, less what a process that runs no test spends, is
# its CPU time ({TEST_CPU}, ADR 0010).
swift test --parallel --num-workers 1 --enable-code-coverage --xunit-output "$SLIMFIT_OUT/xunit.xml"; rc=$?
# The test bundles, by name: SwiftPM builds one a test target, or one for all.
# It leaves a removed target's in place, whose old lines would be measured, so
# only those the package names count. .build/debug is a symlink, so find needs
# the trailing slash.
bundles=$(swift package describe --type text | awk '
  /^ *Name: / { sub(/^ *Name: /, ""); name = $0 }
  /^ *Type: test$/ { print name }' |
  while IFS= read -r b; do [ ! -d "{SWIFT_DEBUG}/$b.xctest" ] || printf '%s\n' "$b"; done)
[ -n "$bundles" ] || bundles=$(basename "$(find {SWIFT_DEBUG}/ -maxdepth 1 -name '*.xctest' | head -1)" .xctest)
# The run's one profile, over every bundle's binary.
set --
while IFS= read -r b; do
  exe="{SWIFT_DEBUG}/$b.xctest/Contents/MacOS/$b"
  if [ $# -eq 0 ]; then set -- "$exe"; else set -- "$@" -object "$exe"; fi
done <<BUNDLES
$bundles
BUNDLES
xcrun llvm-cov export -format=lcov -instr-profile={SWIFT_PROFDATA} "$@" > "$SLIMFIT_OUT/lcov.info"

# After a red run SwiftPM leaves no profile to measure by: no test runs again.
[ $rc = 0 ] || exit $rc
# What `swift test` runs Swift Testing's tests with, and how it finds the
# test frameworks. A toolchain without it leaves the plain run's times.
swift=$(xcrun -f swift)
export HELPER="${swift%/bin/swift}/libexec/swift/pm/swiftpm-testing-helper"
[ -x "$HELPER" ] || exit 0
platform=$(xcrun --show-sdk-platform-path)/Developer
export FRAMEWORKS="$platform/Library/Frameworks:$platform/Library/PrivateFrameworks" LIBRARIES="$platform/usr/lib"
export BUNDLES="$PWD/{SWIFT_DEBUG}" ALONE="$SLIMFIT_OUT/alone"
# An instrumented program writes its profile where it runs unless told.
export LLVM_PROFILE_FILE=/dev/null
mkdir -p "$ALONE" || exit
# Runs, of the library $1 in the test bundle $2, the test $3 names, or none
# when it names none.
cat > "$ALONE/run.sh" <<'RUN'
exe="$BUNDLES/$2.xctest/Contents/MacOS/$2"
helper() {
  exec env DYLD_FRAMEWORK_PATH="$FRAMEWORKS" DYLD_LIBRARY_PATH="$LIBRARIES" \
    "$HELPER" --test-bundle-path "$exe" "$@" --testing-library swift-testing "$exe"
}
case $1 in
  list) helper --list-tests ;;
  testing)
    only='^$'
    [ -z "$3" ] || only="^$(printf '%s' "$3" | sed 's/[][\.*^$()+?{}|]/\\&/g')/"
    helper --filter "$only" ;;
  xctest) exec xcrun xctest -XCTest "${3:-none}" "$BUNDLES/$2.xctest" ;;
esac
RUN
# A library, a bundle and a test a line, the test left out in three of each
# library and bundle.
printf '%s\n' "$bundles" | while IFS= read -r b; do
  sh "$ALONE/run.sh" list "$b" 2>> "$ALONE/list.log" | sort -u | sed "s/^/testing	$b	/"
done > "$ALONE/tests.txt"
[ -s "$ALONE/tests.txt" ] || exit 0
sed -n 's/.*<testcase classname="\([^".]*\)\([^"]*\)" name="\([^"]*\)".*/\1	\1\2\/\3/p' "$SLIMFIT_OUT/xunit.xml" |
  while IFS='	' read -r b test; do
    [ -d "{SWIFT_DEBUG}/$b.xctest" ] || b=$(printf '%s\n' "$bundles" | head -1)
    printf 'xctest\t%s\t%s\n' "$b" "$test"
  done >> "$ALONE/tests.txt"
cut -f 1,2 "$ALONE/tests.txt" | sort -u | sed 's/$/	/;p;p' > "$ALONE/idle.txt"
cat "$ALONE/idle.txt" >> "$ALONE/tests.txt"
# Line $1 of tests.txt, given ten minutes: its own words, then its `times`.
cat > "$ALONE/one.sh" <<'ONE'
line=$(sed -n "$1p" "$ALONE/tests.txt")
rest=${line#*	}
{ printf '%s\n' "$line"; sh -c '"$@" > /dev/null 2>&1; times' sh perl -e 'alarm 600; exec @ARGV' \
  sh "$ALONE/run.sh" "${line%%	*}" "${rest%%	*}" "${rest#*	}"; } > "$ALONE/$1.times"
ONE
i=0; while read -r _; do i=$((i + 1)); echo "$i"; done < "$ALONE/tests.txt" |
  nice -n 19 xargs -P "$(getconf _NPROCESSORS_ONLN)" -I{} sh "$ALONE/one.sh" {}
# Each test's record, by its name in the xunit report: `<module>.<suite>/<suite>/<test>`
# is `<module>.<suite>.<suite>::<test>`, a name in backquotes as it is.
cat "$ALONE"/*.times | awk -F '\t' -v out="$SLIMFIT_OUT/{TEST_CPU}" '
function report(id,    i, c, raw, module, suites, name) {
  for (i = 1; i <= length(id); i++) {
    c = substr(id, i, 1)
    if (c == "`") raw = !raw
    if (!raw && (c == "/" || (c == "." && !module))) {
      suites = suites (module ? "." : "") name; module = 1; name = ""
    } else name = name c
  }
  return suites "::" name
}
NR % 3 == 1 { by = $1 FS $2; test = $3 }
NR % 3 == 0 {
  split($0, t, /[ms ]+/); spent = t[1] * 60 + t[2] + t[3] * 60 + t[4]
  if (test == "") { idle[by] += spent / 3 } else { n++; of[n] = by; name[n] = report(test); cpu[n] = spent }
}
END {
  for (i = 1; i <= n; i++) {
    own = cpu[i] - idle[of[i]]; f = out "/" i
    printf("%s\n0m0s 0m0s\n0m%.3fs 0m0s\n", name[i], (own > 0 ? own : 0)) > f; close(f)
  }
}'
