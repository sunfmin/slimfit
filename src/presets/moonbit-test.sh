# The MoonBit preset's test command. moon writes no JUnit: `moon test -v`
# prints a line per test, kept as {MOON_TEST} (the `moon-test` format).
# Coverage is moon's own: each instrumented run adds its data files under
# `_build`, so the last run's are cleaned first, and `moon coverage report`
# writes them as Cobertura ({COBERTURA}), its files' paths absolute. The
# suite's `test_args` (`--target native`, a `-p` package) go to the run;
# without them moon tests the module's `preferred_target`, or wasm-gc.
# With no test at all moon records no coverage and refuses to report it:
# the report is then empty, and slimfit counts every source line unrun.
command -v moon > /dev/null || { echo 'moon is not {MOON_PLACES}: `slimfit doctor` names its install' >&2; exit 127; }
moon coverage clean > /dev/null 2>&1
eval "moon test --enable-coverage -v $SLIMFIT_TEST_ARGS" > "$SLIMFIT_OUT/{MOON_TEST}"
rc=$?
if grep -q '^Total tests: 0,' "$SLIMFIT_OUT/{MOON_TEST}"; then
  echo '<coverage lines-valid="0" lines-covered="0"><packages/></coverage>' > "$SLIMFIT_OUT/{COBERTURA}"
  exit $rc
fi
moon coverage report -f cobertura --absolute-file-paths -o "$SLIMFIT_OUT/{COBERTURA}"
exit $rc
