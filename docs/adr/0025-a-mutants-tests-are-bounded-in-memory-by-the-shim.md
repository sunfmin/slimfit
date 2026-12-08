# 25. A mutant's tests are bounded in memory by the shim that runs them

## Context

A mutant that loops is ended by its tests' time (ADR 0007). One that
allocates as it loops can take the host's memory first: a mutant of a Go
module held 25 GiB of 64 within its time, and on a shared host the system
then ends whichever process is largest, perhaps another's.

What the system offers does not bound a test run on both macOS and Linux:

- `RLIMIT_AS` (`ulimit -v`) counts address space, not memory, and each
  process by itself. macOS 27 refuses one below what the process already
  has (`EINVAL`), about 466 GiB at its start; above that it holds. A
  runtime that reserves space it does not use would fail under it.
- macOS refuses `RLIMIT_DATA` and `RLIMIT_RSS` at 256 MiB the same way.
- `GOMEMLIMIT` only makes Go collect sooner: it bounds no live heap.
- Linux's cgroups bound a tree, need rights a test run may not have, and
  macOS has none.

## Decision

- **The shim watches.** It waits for the test tool in every suite whose
  mutants' tests it runs (Rust, MoonBit, Go), so it reads the memory of the
  processes under the tool every 100 ms. `select::memory::wait` is the one
  place.
- **Their sum is bounded**, not each: nextest runs many tests at once, and
  a mutant may make each of them grow.
- **Memory is what a process holds of its own**, swapped or compressed
  too: macOS's physical footprint, Linux's `RssAnon` and `VmSwap`. Resident
  memory alone falls as the host runs short.
- **The tool's builds are left out**, by the names of the programs it
  starts for them: a compiler's memory is not the tests'.
- **Past the bound the tool and all it started are killed**, and the run
  names no test. As for a crash, the same tests then run with no mutant:
  the mutant is killed unless they pass the bound too.
- **The bound is a setting, `mutants_memory`**, 8 GiB unless set: above
  what most suites hold, below what harms a shared host. Not taken: a
  multiple of the test run's own peak. It would need the watch, and the
  builds told apart, in every preset's test command, and a number kept
  with each measurement, to spare the few suites that need more one line.

## Consequences

- A run may pass the bound by what it allocates in 100 ms.
- A suite that needs more without a mutant is told so
  (`failing_unmutated`), and mutants that only it would catch survive until
  the setting is raised.
- A process whose parent has exited is no longer seen under the tool, so
  it is not counted; it is ended only if a process still there leads its
  group.
- Python's and Swift's mutants have no shim, and so no bound.
