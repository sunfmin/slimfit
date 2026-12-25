# The Xcode preset's xcodebuild: `sh xcodebuild.sh <action> [<argument>...]`
# runs `xcodebuild` on the suite's project with the suite's `test_args`,
# then the arguments given, then the action. A `project.yml` is XcodeGen's:
# the project is generated from it first, as it may be gitignored. Unless
# `test_args` name them: the workspace (else the project) at the root, the
# scheme of its name, the destination `platform=macOS`. Its build, coverage
# on, goes to `{XCODE_DERIVED}` (gitignored with `.build`, never read by
# another build of the repository's).
action="$1"; shift
drop_parallel=0
drop_only=0
for a in "$@"; do
  case "$a" in
    -parallel-testing-enabled) drop_parallel=1 ;;
    -only-testing:*) drop_only=1 ;;
  esac
done
extra_n=$#
eval "set -- $SLIMFIT_TEST_ARGS \"\$@\"" || exit 64
if [ "$drop_parallel" = 1 ] || [ "$drop_only" = 1 ]; then
  keep_n=$(($# - extra_n))
  skip=0
  i=0
  while [ "$i" -lt "$keep_n" ]; do
    a="$1"; shift; i=$((i + 1))
    if [ "$skip" = 1 ]; then skip=0; continue; fi
    case "$a" in
      -parallel-testing-enabled|-parallel-testing-worker-count|-maximum-parallel-testing-workers)
        if [ "$drop_parallel" = 1 ]; then skip=1; continue; fi ;;
      -only-testing:*)
        if [ "$drop_only" = 1 ]; then continue; fi ;;
    esac
    set -- "$@" "$a"
  done
  i=0
  while [ "$i" -lt "$extra_n" ]; do
    a="$1"; shift; i=$((i + 1))
    set -- "$@" "$a"
  done
fi
if [ -f project.yml ]; then
  command -v xcodegen > /dev/null || { echo "xcodebuild.sh: project.yml needs XcodeGen: brew install xcodegen" >&2; exit 69; }
  xcodegen generate --quiet || exit 69
fi
case " $* " in
  *" -workspace "* | *" -project "*) ;;
  *)
    for c in *.xcworkspace *.xcodeproj; do
      [ -e "$c" ] || continue
      case "$c" in *.xcworkspace) kind=-workspace ;; *) kind=-project ;; esac
      break
    done
    [ -n "${kind:-}" ] || { echo "xcodebuild.sh: no .xcworkspace, .xcodeproj or project.yml in $(pwd)" >&2; exit 66; }
    case " $* " in *" -scheme "*) ;; *) set -- -scheme "${c%.*}" "$@" ;; esac
    set -- "$kind" "$c" "$@"
    ;;
esac
case " $* " in *" -destination "*) ;; *) set -- -destination platform=macOS "$@" ;; esac
exec xcodebuild -derivedDataPath {XCODE_DERIVED} -enableCodeCoverage YES CODE_SIGNING_ALLOWED=NO "$@" "$action"
