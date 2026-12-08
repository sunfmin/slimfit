# The suite's `test_args` ($SLIMFIT_TEST_ARGS), expanded, in two lists,
# each quoted for `eval "set -- $list"`: cargo's build flags ($build), which
# every build of the tests takes, and the rest ($test). A build flag is
# `--features`, `-F` (written `--features`: cargo-mutants' `-F` is a
# name's regex), `--all-features` and `--no-default-features`, before `--`;
# what follows `--` is the test binaries'.
eval "set -- ${SLIMFIT_TEST_ARGS:-}" || exit 64
build= test= to=
quote() { printf "'%s' " "$(printf %s "$1" | sed "s/'/'\\\\''/g")"; }
for a in "$@"; do
  if [ -n "$to" ]; then
    case $to in build) build="$build$(quote "$a")" to= ;; *) test="$test$(quote "$a")" ;; esac
    continue
  fi
  case $a in
  --) test="$test-- " to=test ;;
  --features | -F) build="$build--features " to=build ;;
  --features=* | --all-features | --no-default-features) build="$build$(quote "$a")" ;;
  -F*) a=${a#-F} && build="$build$(quote "--features=${a#=}")" ;;
  *) test="$test$(quote "$a")" ;;
  esac
done
