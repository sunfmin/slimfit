{XCODE_SCRIPT}# The tests the build command built, into a result bundle: its tests read
# from it as xcresulttool gives them, whether or not one failed.
sh "$x" test-without-building -resultBundlePath "$SLIMFIT_OUT/tests.xcresult"; rc=$?
xcrun xcresulttool get test-results tests --compact --path "$SLIMFIT_OUT/tests.xcresult" > "$SLIMFIT_OUT/{XCRESULT_TESTS}"
# Coverage: this run's profile, of every bundle's binary the build made (an
# app's, a framework's, a test bundle's, which links static libraries in).
profile=
for p in {XCODE_DERIVED}/Build/ProfileData/*/Coverage.profdata; do
  [ -n "$profile" ] && [ ! "$p" -nt "$profile" ] || profile="$p"
done
set --
while IFS= read -r b; do
  n=$(basename "$b"); n=${n%.*}
  for f in "$b/Contents/MacOS/$n" "$b/$n"; do
    if [ -f "$f" ]; then
      if [ $# -eq 0 ]; then set -- "$f"; else set -- "$@" -object "$f"; fi
      break
    fi
  done
done <<BUNDLES
$(find {XCODE_DERIVED}/Build/Products \( -name '*.app' -o -name '*.xctest' -o -name '*.framework' \) -prune 2> /dev/null)
BUNDLES
xcrun llvm-cov export -format=lcov -instr-profile="$profile" "$@" > "$SLIMFIT_OUT/lcov.info"
exit $rc
