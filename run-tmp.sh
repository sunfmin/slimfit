# Source this before running the gate or local checks. Each shell owns just
# its directory, including anything a child leaves behind when interrupted.
# Without a template macOS mktemp can ignore an inherited TMPDIR.
if [ -n "${TMPDIR:-}" ]; then
    parent=$(CDPATH='' cd "$TMPDIR" && pwd) || exit 1
    run_tmp=$(mktemp -d "$parent/slimfit.XXXXXXXX") || exit 1
else
    run_tmp=$(mktemp -d) || exit 1
fi
trap 'rm -rf -- "$run_tmp" || exit 1' EXIT
trap 'exit 1' HUP INT TERM
export TMPDIR="$run_tmp"
