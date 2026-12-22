# The MoonBit preset's mutants command: turtles, driven as slimfit drives
# cargo-mutants (ADR 0006-0008, 0023). turtles mutates on MoonBit's own
# syntax tree and lists a diff's mutants (`--list --in-diff`); our fork runs
# them by id (`--only`). So this lists them through turtles, each named as
# cargo-mutants names a mutant, `<file>:<line>:<column>: replace <old>
# with <new> in <function> [<turtles' id>]`, from where its span starts and
# what it puts there; `--list --json` prints them in cargo-mutants' list
# shape. Otherwise the listed mutants a `-F` (an anchored regular
# expression) names run in turtles, by id, one at a time, each against
# every test: turtles copies the module, runs its tests unmutated (twice),
# then per mutant `moon check` (one that fails is unviable) and `moon test`,
# under 5x the unmutated run's time; the unmutated run has a limit of its
# own, which `timeout` sets. Under slimfit's shim (`SLIMFIT_SELECT`)
# that `moon` is slimfit, which fails a mutant's test run only for a test
# that passes without the mutant, and holds each run to that limit itself:
# turtles' own, over them all, which counts a mutant killed, is put out of
# the way. The suite's `test_args` give turtles
# their `--target`. turtles' report goes beside `--output`, its outcomes to
# `--output` in cargo-mutants' outcomes.json shape: slimfit reads both as
# it reads cargo-mutants'. turtles walks and copies all its `--dir` holds,
# and fails on a link to nothing: it is given a copy of the module, as
# `module` makes it, without slimfit's own `.slimfit` and what git ignores.
# That copy has no git, nor has turtles' of it (it skips `.git`), unless
# the suite sets `mutants_copy_vcs` (`SLIMFIT_MUTANTS_COPY_VCS=1`): the
# copy then holds a `.git` file, which turtles copies with the rest, naming
# a repository beside it whose one commit holds the copy's files.
# Usage: moonbit-mutants.py --turtles <moon install's arguments> --output
#        <file> --in-diff <diff> [--list --json] [-F <re>]...
import json
import math
import os
import re
import shlex
import shutil
import subprocess
import sys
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
    """turtles' mutant's original and its replacement: `change` split at
    the ` -> ` whose left side is what `text` holds at `line`:`column`
    (counted in characters, or in bytes on a line that is not ASCII)."""
    starts = text.split("\n")
    at = sum(len(s) + 1 for s in starts[: line - 1])
    here = starts[line - 1] if line - 1 < len(starts) else ""
    columns = {column - 1, len(here.encode()[: column - 1].decode(errors="ignore"))}
    for k in [m.start() for m in re.finditer(" -> ", change)]:
        old, new = change[:k], change[k + 4 :]
        for c in columns:
            if text.startswith(old, at + c):
                return old, new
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


def module(at):
    """The module turtles is given, at `at`, made anew: a copy of each file
    of the one here that git does not ignore, but slimfit's `.slimfit`
    (turtles takes no path of the diff through a link). slimfit's cache,
    and the copies other suites' mutators leave in it, are none of the
    module's: turtles would copy them for each run, and stop at a link
    among them to nothing. Nor is what git ignores (`_build`,
    `.mooncakes`, another suite's build), as cargo-mutants leaves it out of
    its copy."""
    run = subprocess.run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], capture_output=True, text=True)
    if run.returncode != 0:
        fail(f"git ls-files exited {run.returncode}: {run.stderr.strip()}")
    shutil.rmtree(at, ignore_errors=True)
    at.mkdir(parents=True)
    for path in sorted(set(run.stdout.split("\0"))):
        if not path or path.split("/", 1)[0] == ".slimfit" or not os.path.lexists(path):
            continue
        copy = at / path
        copy.parent.mkdir(parents=True, exist_ok=True)
        if os.path.islink(path):
            copy.symlink_to(os.readlink(path))
        elif os.path.isdir(path):
            shutil.copytree(path, copy, symlinks=True)
        else:
            shutil.copy2(path, copy)
    if os.environ.get("SLIMFIT_MUTANTS_COPY_VCS") == "1":
        vcs(at)
    return str(at)


def vcs(at):
    """Makes `at` a git checkout of the files it holds, for tests that read
    the repo through git (`git ls-files`, `git rev-parse --show-toplevel`):
    a repository beside it, whose one commit holds them, named by a `.git`
    file in it. The repository names no work tree, so a copy of `at` (as
    turtles makes) is a checkout of it too, at its own place."""
    repo = at.parent / f"{at.name}.git"
    shutil.rmtree(repo, ignore_errors=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    for step in (
        ["init", "-q"],
        ["add", "-A"],
        ["-c", "user.name=slimfit", "-c", "user.email=slimfit@localhost", "-c", "commit.gpgsign=false"]
        + ["-c", "core.hooksPath=/dev/null", "commit", "-q", "--no-verify", "--allow-empty", "-m", "the module"],
        ["config", "--unset", "core.worktree"],
    ):
        run = subprocess.run(["git", f"--git-dir={repo}", f"--work-tree={at}", *step], env=env, capture_output=True, text=True)
        if run.returncode != 0:
            fail(f"git {shlex.join(step)} in the module's copy exited {run.returncode}: {run.stderr.strip()}")
    (at / ".git").write_text(f"gitdir: {repo.resolve()}\n")


def listed(turtles, root, diff, test_args):
    """turtles' mutants of the lines `diff` (a file) adds in the module at
    `root`, but those in tests, each with its span, its cargo-mutants name
    and turtles' id."""
    run = subprocess.run(
        [turtles, "--dir", root, "--list", "--in-diff", diff, *target(test_args)], capture_output=True, text=True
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
        old, new = found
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
            "id": m["id"],
        }


# Where slimfit has turtles, and the moon it starts, looked for: PATH, as it
# runs this, ends in the last two.
PLACES = "{MOON_PLACES}"
# What the `--help` of the turtles slimfit pins prints, and no other's.
BUILD = "{TURTLES_BUILD}"

# turtles' default `--timeout`, in seconds, and how many of it each command
# of the unmutated run may take.
TIMEOUT, UNMUTATED = 60, 10
# What turtles says of an unmutated run past that limit.
TIMED_OUT = re.compile(r"temporary workspace validation timed out during (`moon \w+`)")


def timeout():
    """turtles' `--timeout`, which bounds only the unmutated run, as
    `--timeout-multiplier` bounds the mutants: its default, more on a host
    with more load than cores (the copy is built cold, which the suite's
    time leaves out), and at least 3 times what the suite took."""
    load = os.getloadavg()[0] if hasattr(os, "getloadavg") else 0
    suite = float(os.environ.get("SLIMFIT_SUITE_SECONDS") or 0)
    return math.ceil(max(TIMEOUT, TIMEOUT * load / (os.cpu_count() or 1), 3 * suite))


# turtles' outcomes, as cargo-mutants names them.
OUTCOMES = {"KILLED": "CaughtMutant", "SURVIVED": "MissedMutant", "UNVIABLE": "Unviable", "TIMEOUT": "Timeout"}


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
        fail("--turtles <moon install's arguments>, --output <file> and --in-diff <diff> are needed: nothing mutates the whole codebase")
    turtles = shutil.which("turtles")
    helped = subprocess.run([turtles, "--help"], capture_output=True, text=True) if turtles else None
    if not helped or BUILD not in helped.stdout + helped.stderr:
        found = f"{turtles}, another build" if turtles else "none " + PLACES
        fail(f"our fork of turtles ({BUILD!r} in its `--help`) is needed, found {found}: `moon install {spec}`")
    test_args = os.environ.get("SLIMFIT_TEST_ARGS", "")
    text = Path(diff).read_text()
    if git_diff(text) != text:
        diff = f"{diff}.git"
        Path(diff).write_text(git_diff(text))
    root = module(output.parent / "turtles-module")
    kept = [m for m in listed(turtles, root, diff, test_args) if listing or any(p.fullmatch(m["name"]) for p in picks)]
    shape = lambda m: {k: v for k, v in m.items() if k != "id"}
    if listing:
        print(json.dumps([shape(m) for m in kept], indent=1))
        return 0
    output.unlink(missing_ok=True)
    if not kept:
        return 0

    # turtles runs the picks in its own copy of the module, which it keeps,
    # with its report, under `out`.
    out = output.parent / "turtles"
    report = out / "run.json"
    report.unlink(missing_ok=True)
    log = Path(f"{output}.log")
    ids = ",".join(m["id"] for m in kept)
    command = [turtles, "--dir", root, "--only", ids, "--in-diff", diff, "--json", str(report)]
    multiplier = "1000" if os.environ.get("SLIMFIT_SELECT") else "5"
    command += ["--output-dir", str(out), *target(test_args), "--jobs", "1", "--timeout-multiplier", multiplier]
    limit = timeout()
    command += ["--timeout", str(limit)]
    say(f"{len(kept)} mutants, each against every test: {shlex.join(command)}")
    with log.open("w") as logged:
        ran = subprocess.run(command, stdout=logged, stderr=subprocess.STDOUT)
    sys.stderr.write(log.read_text()[-4000:])
    # 0: every mutant killed; 1: one survived; 2: the unmutated tests fail,
    # or pass their time limit (turtles writes no report).
    late = TIMED_OUT.search(log.read_text()) if ran.returncode == 2 else None
    if late:
        passed = f"{limit * UNMUTATED} s for {late[1]}"
        say(f"the unmutated run passed its time limit, {passed}: {log}")
        outcomes = [{"scenario": "Baseline", "summary": "Timeout", "limit": passed, "log_path": str(log)}]
    elif ran.returncode == 2:
        say(f"the tests fail unmutated, or turtles refused: {log}")
        outcomes = [{"scenario": "Baseline", "summary": "Failure", "log_path": str(log)}]
    elif ran.returncode in (0, 1) and report.exists():
        by_id = {m["id"]: m for m in json.loads(report.read_text())["mutants"]}
        outcomes = [{"scenario": "Baseline", "summary": "Success"}]
        for m in kept:
            run = by_id.get(m["id"])
            if run is None or run["outcome"] not in OUTCOMES:
                fail(f"{m['name']}: turtles reports {run and run['outcome']!r}, see {log}")
            killers = ", ".join(f"{k['filename']}::{k['test_name']}" for k in run.get("killed_by") or [])
            say(f"{m['name']}: {OUTCOMES[run['outcome']]}" + (f" (by {killers})" if killers else ""))
            outcomes.append({"scenario": {"Mutant": shape(m)}, "summary": OUTCOMES[run["outcome"]]})
    else:
        fail(f"turtles exited {ran.returncode}{'' if report.exists() else ', writing no report'}: see {log}")
    output.write_text(json.dumps({"outcomes": outcomes}, indent=1) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
