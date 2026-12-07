# The MoonBit preset's mutants command: turtles, driven as slimfit drives
# cargo-mutants (ADR 0006-0008, 0023). turtles mutates on MoonBit's own
# syntax tree and lists a diff's mutants (`--list --in-diff`), but runs no
# mutant by name. So this lists them through turtles, each named as
# cargo-mutants names a mutant, `<file>:<line>:<column>: replace <old>
# with <new> in <function> [<turtles' id>]`, from where its span starts and
# what it puts there; `--list --json` prints them in cargo-mutants' list
# shape. Otherwise the listed mutants a `-F` (an anchored regular
# expression) names run, one at a time, in a copy of the module kept beside
# `--output` (its `_build` kept warm from run to run, refreshed from the
# module first): an unmutated test run first (its time sets each mutant's
# timeout), then per mutant its span replaced as turtles lists it, `moon
# check` (one that fails is unviable) and every test. The suite's
# `test_args` go to each `moon test`, their `--target` to `moon check` and
# to turtles. The outcomes go to `--output` in cargo-mutants' outcomes.json
# shape: slimfit reads both as it reads cargo-mutants'.
# Usage: moonbit-mutants.py --turtles <package>@<version> --output <file>
#        --in-diff <diff> [--list --json] [-F <re>]...
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
from pathlib import Path


def fail(why):
    sys.exit(f"moonbit-mutants: {why}")


def say(what):
    print(f"moonbit-mutants: {what}", file=sys.stderr, flush=True)


def target(test_args):
    """The `--target` among the suite's test_args, as arguments."""
    args = shlex.split(test_args)
    for i, a in enumerate(args):
        if a == "--target" and i + 1 < len(args):
            return ["--target", args[i + 1]]
        if a.startswith("--target="):
            return ["--target", a.split("=", 1)[1]]
    return []


# One mutant of turtles' `--list`: `<path>:<line>:<column>: <original> ->
# <replacement> [<visibility>] [<id>]`; an original of several lines spans
# several lines of the listing.
LISTED = re.compile(
    r"^(?P<path>[^\n:]+):(?P<line>\d+):(?P<column>\d+): (?P<change>.*?) \[(?P<visibility>public|private|test)\] "
    r"\[(?P<id>m-[0-9a-f]+)\]$",
    re.M | re.S,
)
# A top-level function's head, or an impl's method's (`impl T for U with
# fn m(`, or `with m(`): its name.
FUNCTION = re.compile(
    r"^(?:pub(?:\([^)]*\))?\s+)?(?:"
    r"(?:async\s+)?fn\s*(?:\[[^\]]*\]\s*)?(?P<fn>[A-Za-z_][\w:]*)"
    r"|impl\b[^\n]*?\bwith\s+(?:fn\s+)?(?P<method>[A-Za-z_]\w*))"
)


def function(lines, line):
    """The function `line` (1-based) is in: the name in the head of the
    top-level item it is in (a line that starts at column 0, not a
    comment nor a closing bracket), or "" when that is not a function."""
    for text in reversed(lines[:line]):
        if text[:1].strip() and not text.startswith(("//", "}", ")", "]")):
            m = FUNCTION.match(text)
            return (m["fn"] or m["method"]) if m else ""
    return ""


def span(text, line, column, change):
    """Where turtles' mutant starts in `text` (an offset), its original
    and its replacement: `change` split at the ` -> ` whose left side is
    what `text` holds at `line`:`column` (counted in characters, or in
    bytes on a line that is not ASCII)."""
    starts = text.split("\n")
    at = sum(len(s) + 1 for s in starts[: line - 1])
    here = starts[line - 1] if line - 1 < len(starts) else ""
    columns = {column - 1, len(here.encode()[: column - 1].decode(errors="ignore"))}
    for k in [m.start() for m in re.finditer(" -> ", change)]:
        old, new = change[:k], change[k + 4 :]
        for c in columns:
            if text.startswith(old, at + c):
                return at + c, old, new
    return None


def git_diff(text):
    """`text`, a unified diff, as git writes it: turtles drops the `a/` and
    `b/` of a file's paths only after a `diff --git` line, and slimfit
    writes none in a diff of lines it lists."""
    if any(line.startswith("diff --git ") for line in text.splitlines()):
        return text
    lines = text.splitlines(keepends=True)
    out = []
    for i, line in enumerate(lines):
        new = lines[i + 1] if i + 1 < len(lines) else ""
        if line.startswith("--- ") and new.startswith("+++ "):
            path = new[4:].rstrip("\n").removeprefix("b/")
            out.append(f"diff --git a/{path} b/{path}\n")
        out.append(line)
    return "".join(out)


def listed(turtles, diff, test_args):
    """turtles' mutants of the lines `diff` (a file) adds, but those in
    tests, each with its span and its cargo-mutants name."""
    text = Path(diff).read_text()
    if git_diff(text) != text:
        diff = f"{diff}.git"
        Path(diff).write_text(git_diff(text))
    run = subprocess.run(
        [turtles, "--dir", ".", "--list", "--in-diff", diff, *target(test_args)], capture_output=True, text=True
    )
    sys.stderr.write(run.stderr)
    if run.returncode != 0:
        fail(f"turtles --list exited {run.returncode}:\n{run.stdout[-2000:]}")
    sources = {}
    for m in LISTED.finditer(run.stdout):
        if m["visibility"] == "test":
            continue
        file, line, column = m["path"], int(m["line"]), int(m["column"])
        if file not in sources:
            sources[file] = Path(file).read_text()
        text = sources[file]
        found = span(text, line, column, m["change"])
        if not found:
            fail(f"{file}:{line}:{column}: turtles lists {m['change']!r}, which the file does not hold there")
        offset, old, new = found
        fn = function(text.split("\n"), line)
        flat = lambda t: " ".join(t.split()) or "nothing"
        name = f"{file}:{line}:{column}: replace {flat(old)} with {flat(new)}"
        name += f" in {fn}" if fn else ""
        name += f" [{m['id']}]"
        yield {
            "name": name,
            "file": file,
            "span": {"start": {"line": line, "column": column}, "end": {"line": line + old.count("\n")}},
            "function": {"function_name": fn},
            "replacement": flat(new),
            "genre": "Turtles",
            "offset": offset,
            "original": old,
            "new": new,
        }


def moon(args, cwd, log, limit=None):
    """Runs `moon` in `cwd`, its output to `log`: whether it exited 0;
    None when `limit` seconds passed first (its process group is ended)."""
    p = subprocess.Popen(["moon", *args], cwd=cwd, stdout=log, stderr=log, start_new_session=True)
    try:
        return p.wait(timeout=limit) == 0
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, 9)
        p.wait()
        return None


def main(args):
    spec, diff, output, listing, picks = None, None, None, False, []
    while args:
        a = args.pop(0)
        if a == "--turtles":
            spec = args.pop(0)
        elif a == "--in-diff":
            diff = args.pop(0)
        elif a == "--output":
            output = Path(args.pop(0))
        elif a == "-F":
            picks.append(re.compile(args.pop(0)))
        elif a == "--list":
            listing = True
        elif a != "--json":
            fail(f"no such argument {a!r}")
    if spec is None or diff is None or output is None:
        fail("--turtles <package>@<version>, --output <file> and --in-diff <diff> are needed: nothing mutates the whole codebase")
    turtles = shutil.which("turtles")
    version = subprocess.run([turtles, "--version"], capture_output=True, text=True).stdout.split() if turtles else []
    if version[-1:] != [spec.rsplit("@", 1)[1]]:
        fail(f"turtles {spec.rsplit('@', 1)[1]} is needed, found {' '.join(version) or 'none'}: `moon install {spec}`")
    test_args = os.environ.get("SLIMFIT_TEST_ARGS", "")
    kept = [m for m in listed(turtles, diff, test_args) if listing or any(p.fullmatch(m["name"]) for p in picks)]
    shape = lambda m: {k: v for k, v in m.items() if k not in ("offset", "original", "new")}
    if listing:
        print(json.dumps([shape(m) for m in kept], indent=1))
        return 0
    output.unlink(missing_ok=True)
    if not kept:
        return 0

    # The copy: the module's files, without its build, its git or slimfit's
    # and turtles' own; its own `_build` is kept, so only what changed since
    # recompiles.
    here = Path.cwd().resolve()
    out = output.parent.resolve()
    tree = out / "moonbit-mutants-tree"
    excluded = ["/_build", "/.git", "/.slimfit", "/.turtles"]
    if out.is_relative_to(here) and out != here:
        excluded.append("/" + out.relative_to(here).parts[0])
    tree.mkdir(parents=True, exist_ok=True)
    rsync = ["rsync", "-a", "--delete", *[x for e in excluded for x in ("--exclude", e)], "./", f"{tree}/"]
    if subprocess.run(rsync, stdout=sys.stderr).returncode != 0:
        fail(f"cannot copy the module to {tree}")

    outcomes = []

    def finish():
        output.write_text(json.dumps({"outcomes": outcomes}, indent=1) + "\n")
        return 0

    # The unmutated tests: when they fail, no mutant is tested.
    tests = shlex.split(test_args)
    log = Path(f"{output}.baseline.log")
    with log.open("w") as logged:
        built = moon(["test", "--build-only", *tests], tree, logged)
        began = time.monotonic()
        if not (built and moon(["test", *tests], tree, logged)):
            say(f"the tests fail on the unmutated copy {tree}")
            outcomes.append({"scenario": "Baseline", "summary": "Failure", "log_path": str(log)})
            return finish()
    limit = max(30, 5 * (time.monotonic() - began))
    outcomes.append({"scenario": "Baseline", "summary": "Success"})

    for m in kept:
        path = tree / m["file"]
        original = Path(m["file"]).read_text()
        at, old = m["offset"], m["original"]
        path.write_text(original[:at] + m["new"] + original[at + len(old) :])
        if not moon(["check", *target(test_args)], tree, sys.stderr):
            say(f"{m['name']}: does not check")
            summary = "Unviable"
        else:
            say(f"{m['name']}: every test runs, under {int(limit)}s")
            ran = moon(["test", *tests], tree, sys.stderr, limit)
            summary = "Timeout" if ran is None else "MissedMutant" if ran else "CaughtMutant"
        path.write_text(original)
        say(f"{m['name']}: {summary}")
        outcomes.append({"scenario": {"Mutant": shape(m)}, "summary": summary})
    return finish()


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
