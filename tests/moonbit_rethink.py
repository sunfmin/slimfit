"""Real moon acceptance fixture. Run with the path to the slimfit binary."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

binary = Path(sys.argv[1]).resolve()
sample = Path(__file__).resolve().parents[1] / "testdata/moonbit"
moon = shutil.which("moon")
assert moon


def run(*args):
    before = len(calls.read_text().splitlines())
    start = time.monotonic()
    answer = json.loads(subprocess.check_output([binary, *args], cwd=repo))
    print(*args[:2], round(time.monotonic() - start, 3), "seconds")
    return answer, len(calls.read_text().splitlines()) - before


def listing(n, *extra, all_kinds=False):
    args = [] if all_kinds else ["--kind", "rethink"]
    data, runs = run("next", "--all", *args, *extra)
    assert runs == n, (runs, data)
    print(data["counts"], data["notes"])
    return [t["evidence"] for t in data["tasks"] if t["kind"] == "rethink"], str(data["notes"])


def review(e):
    args = ["record-rethink", "--facts", e["facts"], "--initiator", "fixture", "--reviewer", "fixture-peer"]
    design, runs = run(*args, "--design", "fixture design")
    assert runs == 0
    finding = dict(verdict="keep", reference="fixture", cost="one sum", value="total",
                   alternative="table", impact="none", verify="examples", counterexample="zero")
    compared, runs = run(*args, "--after", design["record"], "--findings", json.dumps([finding]))
    assert runs == 0 and compared["changed"]


def scenario(name, body):
    return f'''
// Given two items
// When a buyer checks the amount due
// Then both prices count
test "{name}" {{
  {body}
}}
'''


with tempfile.TemporaryDirectory() as folder:
    base = Path(folder)
    repo = base / "sample"
    shutil.copytree(sample, repo, ignore=shutil.ignore_patterns("reports", "_build"))
    calls = base / "runs"
    calls.touch()
    wrapper = base / "moon"
    wrapper.write_text(f'''#!/bin/sh
case " $* " in
  *" --build-only "*|*" --dry-run "*) ;;
  " test "*) echo "$*" >> "{calls}";;
esac
exec "{moon}" "$@"
''')
    wrapper.chmod(0o755)
    os.environ["PATH"] = str(base) + os.pathsep + os.environ["PATH"]
    pkg = repo / "calc"
    (pkg / "bill.mbt").write_text("pub fn total() -> Int {\n  price() + 2\n}\n")
    price = pkg / "price.mbt"
    price.write_text("fn price() -> Int {\n  5\n}\n")
    tests = pkg / "shop_test.mbt"
    tests.write_text('fn helper() -> Int { @calc.total() }\n'
                     + scenario("buy", "assert_eq(@calc.total(), 7)")
                     + scenario("copy", "assert_eq(@calc.total(), 7)")
                     + scenario("failed", "assert_eq(@calc.total(), 8)")
                     + scenario("hidden", 'assert_eq(helper(), 7) // @calc.total()')
                     + scenario("empty", "assert_true(true)"))
    cfg = repo / "slimfit.toml"
    suite = '[[suite]]\nname = "shop"\npreset = "moonbit"\n'
    cfg.write_text(suite)
    (repo / ".gitignore").write_text("_build/\n.slimfit/out/\n")
    def git(*args):
        subprocess.check_call(["git", *args], cwd=repo)
    git("init", "-q")
    git("add", ".")
    git("-c", "user.email=test@example.org", "-c", "user.name=test", "commit", "-qm", "sample")
    assert not listing(1)[0] and not listing(0)[0]
    enabled = "auto_rethink = true\n" + suite
    cfg.write_text(enabled)
    tasks, notes = listing(6, all_kinds=True)
    assert all(reason in notes for reason in ("failed", "Given/When/Then", "matching covered call", "no production hits"))
    adult, buy = tasks
    assert adult["scope"] == "module" and adult["discovery"]["hits"] == {"calc/calc.mbt": [17]}
    assert buy["scope"] == "feature" and buy["interface"] == "calc/bill.mbt:1 total"
    assert buy["discovery"]["hits"] == {"calc/bill.mbt": [2], "calc/price.mbt": [2]}
    assert buy["brief"] == dict(problem="a buyer checks the amount due", constraints="two items", preserve="both prices count")
    assert listing(0)[0] == tasks
    review(buy)
    assert listing(0)[0] == [adult]
    price.write_text(price.read_text() + "// a change\n")
    assert listing(6)[0][1]["facts"] != buy["facts"]

    # A full first batch must not hide a sixth scenario or reopen a duplicate.
    (pkg / "calc_test.mbt").unlink()
    (pkg / "offers.mbt").write_text("".join(f"pub fn sum{i}() -> Int {{ 7 }}\n" for i in range(5)))
    tests.write_text("".join(scenario(str(i), f"assert_eq(@calc.sum{i}(), 7)") for i in range(5))
                     + scenario("duplicate", "assert_eq(@calc.sum0(), 7)")
                     + scenario("later", "assert_eq(@calc.total(), 7)"))
    tasks, notes = listing(6)
    assert len(tasks) == 5 and "--more-scenarios" in notes
    for task in tasks:
        review(task)
    assert not listing(0)[0]
    later, notes = listing(2, "--more-scenarios")
    assert len(later) == 1 and later[0]["name"].endswith("::later") and "--more-scenarios" not in notes
    assert listing(0, "--more-scenarios")[0] == later
    cfg.write_text(enabled + '''
[[rethink]]
scope = "module"
name = "offers"
files = ["calc/offers.mbt"]
interface = "offers"
problem = "choose prices"
constraints = "fixed prices"
preserve = "stable prices"
''')
    declared, notes = listing(6)
    assert [t["name"] for t in declared] == ["offers"] and "--more-scenarios" in notes
    assert listing(2, "--more-scenarios")[0] == declared + later
    cfg.write_text(enabled + 'test_args = "--filter later"\n')
    tasks, notes = listing(1)
    assert not tasks and "unsupported" in notes
    print("MoonBit rethink passed")
