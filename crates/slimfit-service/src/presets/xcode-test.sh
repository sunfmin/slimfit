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
bundles=$(find {XCODE_DERIVED}/Build/Products \( -name '*.app' -o -name '*.xctest' -o -name '*.framework' \) -prune 2> /dev/null | sort)
set --
while IFS= read -r b; do
  [ -n "$b" ] || continue
  n=
  for plist in "$b/Contents/Info.plist" "$b/Resources/Info.plist" "$b/Versions/Current/Resources/Info.plist" "$b/Info.plist"; do
    if [ -f "$plist" ]; then
      n=$(plutil -extract CFBundleExecutable raw -expect string -o - "$plist" 2> /dev/null) || n=
      [ -z "$n" ] || break
    fi
  done
  if [ -z "$n" ]; then
    n=$(basename "$b"); n=${n%.*}
  fi
  for f in "$b/Contents/MacOS/$n" "$b/$n" "$b/Versions/Current/$n"; do
    if [ -f "$f" ]; then
      if [ $# -eq 0 ]; then set -- "$f"; else set -- "$@" -object "$f"; fi
      if [ -f "$f.debug.dylib" ]; then set -- "$@" -object "$f.debug.dylib"; fi
      break
    fi
  done
done <<BUNDLES
$bundles
BUNDLES
if [ $# -eq 0 ]; then
  if [ -n "$bundles" ]; then
    printf 'xcode-test.sh: no binary found in bundles:\n%s\n' "$bundles" >&2
  else
    echo "xcode-test.sh: no binary found: no .app, .xctest or .framework bundles under {XCODE_DERIVED}/Build/Products" >&2
  fi
  exit 1
fi
xcrun llvm-cov export -format=lcov -instr-profile="$profile" "$@" > "$SLIMFIT_OUT/lcov.info"
exit $rc
