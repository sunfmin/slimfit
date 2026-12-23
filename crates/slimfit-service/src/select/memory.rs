//! What a mutant's tests may take, whichever shim runs them (ADR 0025): a
//! mutant that allocates as it loops would take the host's memory before
//! its tests' time is up. No limit of the system's bounds a tree of
//! processes on both macOS and Linux, so the shim, which waits for the test
//! tool, looks at the processes under it meanwhile.

#[cfg(windows)]
use crate::windows::Child;
use anyhow::Result;
#[cfg(unix)]
use std::process::Child;
use std::time::{Duration, Instant};

/// The environment variable giving the shim its suite's `mutants_memory`.
pub const MEMORY_ENV: &str = "SLIMFIT_MUTANTS_MEMORY";
/// `mutants_memory` unless the suite sets it, in MiB: the tests of one run
/// together, as many as its tool runs at once.
pub const DEFAULT_MIB: u64 = 8192;
/// The exit of a run ended past its memory, as a shell gives a killed one.
/// It names no test: the same tests, unmutated, say whose memory it was.
pub const OVER: i32 = 137;
/// The exit of a run ended at its time, as `timeout` gives it.
pub const TIMED_OUT: i32 = 124;

/// How often the tests' memory is read.
const EVERY: Duration = Duration::from_millis(100);

/// What the test tools start to build, by name: not the tests' memory.
#[cfg(unix)]
const BUILDS: [&str; 10] = ["cargo", "compile", "asm", "link", "cgo", "cc", "gcc", "clang", "moonc", "tcc"];

/// The exit of `tool`, a test tool just started; past the suite's memory,
/// or `seconds`, it and all it started are ended.
pub fn wait(tool: &mut Child, seconds: Option<f64>) -> Result<i32> {
    let set = std::env::var(MEMORY_ENV).ok().and_then(|m| m.parse().ok());
    wait_under(tool, set.unwrap_or(DEFAULT_MIB), seconds)
}

#[cfg(windows)]
fn wait_under(tool: &mut Child, mib: u64, seconds: Option<f64>) -> Result<i32> {
    let start = Instant::now();
    loop {
        if let Some(status) = tool.try_wait()? {
            return Ok(status.code().unwrap_or(101));
        }
        let late = seconds.is_some_and(|limit| start.elapsed().as_secs_f64() > limit);
        if late || (crate::windows::usage(tool)?.1 >> 20) > mib {
            tool.kill()?;
            return Ok(if late { TIMED_OUT } else { OVER });
        }
        std::thread::sleep(EVERY);
    }
}

#[cfg(unix)]
fn wait_under(tool: &mut Child, mib: u64, seconds: Option<f64>) -> Result<i32> {
    let (start, mut read) = (Instant::now(), Instant::now());
    // Until it is waited for, its pid is its own.
    let pid = tool.id() as i32;
    loop {
        if let Some(status) = tool.try_wait()? {
            return Ok(status.code().unwrap_or(101));
        }
        let late = seconds.is_some_and(|s| start.elapsed().as_secs_f64() > s);
        let mut held = 0;
        if read.elapsed() >= EVERY {
            let tests = system::children(pid).into_iter().filter(|c| !BUILDS.contains(&system::name(*c).as_str()));
            held = tests.flat_map(|t| tree(t, |_| ())).map(system::held).sum::<u64>() >> 20;
            read = Instant::now();
        }
        if late || held > mib {
            end(pid);
            tool.wait()?;
            if late {
                return Ok(TIMED_OUT);
            }
            eprintln!("slimfit: the tests held {held} MiB, past the suite's mutants_memory ({mib}): ended");
            return Ok(OVER);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `pid` and every process under it, each given to `meet` before its
/// children are listed.
#[cfg(unix)]
fn tree(pid: i32, meet: impl Fn(i32)) -> Vec<i32> {
    let mut found = vec![pid];
    let mut i = 0;
    while let Some(pid) = found.get(i) {
        meet(*pid);
        found.extend(system::children(*pid));
        i += 1;
    }
    found
}

/// Kills `pid` and every process under it, each with the group it leads (a
/// test's own, under nextest), which may hold one whose parent is gone. Each
/// is stopped first, so it starts none that is not found.
#[cfg(unix)]
fn end(pid: i32) {
    // SAFETY: plain signals, to processes under a child not yet waited for.
    let signal = |p: i32, signal| _ = unsafe { libc::kill(p, signal) };
    for p in tree(pid, |p| signal(p, libc::SIGSTOP)) {
        // SAFETY: reads a process's group.
        let leads = unsafe { libc::getpgid(p) } == p;
        signal(if leads { -p } else { p }, libc::SIGKILL);
    }
}

#[cfg(target_os = "macos")]
mod system {
    /// The processes `pid` started that are still its children.
    pub fn children(pid: i32) -> Vec<i32> {
        let mut pids = vec![0i32; 16];
        loop {
            let size = size_of_val(&pids[..]) as i32;
            // SAFETY: the buffer is `size` bytes long; the answer counts the pids written.
            let n = unsafe { libc::proc_listchildpids(pid, pids.as_mut_ptr().cast(), size) }.max(0) as usize;
            if n < pids.len() {
                pids.truncate(n);
                return pids;
            }
            pids.resize(2 * n, 0);
        }
    }

    pub fn name(pid: i32) -> String {
        let mut name = [0u8; 64];
        // SAFETY: the buffer is as long as said; the answer is the length written.
        let n = unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) };
        String::from_utf8_lossy(&name[..n.max(0) as usize]).into_owned()
    }

    /// The bytes `pid` holds, those compressed or swapped out too: its
    /// resident memory falls as the host runs short.
    pub fn held(pid: i32) -> u64 {
        // SAFETY: zeroes are a valid value, and the flavour names the struct given.
        unsafe {
            let mut usage: libc::rusage_info_v0 = std::mem::zeroed();
            let read = libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, (&raw mut usage).cast());
            if read == 0 { usage.ri_phys_footprint } else { 0 }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use std::fs::{read_dir, read_to_string};

    /// The processes `pid` started that are still its children.
    pub fn children(pid: i32) -> Vec<i32> {
        let threads = read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten();
        let started = threads.filter_map(|t| read_to_string(t.path().join("children")).ok());
        started.flat_map(|c| c.split_whitespace().filter_map(|p| p.parse().ok()).collect::<Vec<_>>()).collect()
    }

    pub fn name(pid: i32) -> String {
        read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().into()
    }

    /// The bytes `pid` holds of its own, those swapped out too.
    pub fn held(pid: i32) -> u64 {
        let status = read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
        let own = status.lines().filter(|l| l.starts_with("RssAnon:") || l.starts_with("VmSwap:"));
        own.filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).sum::<u64>() << 10
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// `script` under `mib`: its exit, and what it printed.
    fn run(dir: &Path, script: &str, mib: u64) -> (i32, String) {
        let mut bash = Command::new("bash");
        let mut tool = bash.args(["-c", script]).current_dir(dir).stdout(Stdio::piped()).spawn().unwrap();
        let exit = wait_under(&mut tool, mib, None).unwrap();
        (exit, std::io::read_to_string(tool.stdout.take().unwrap()).unwrap())
    }

    /// Holds 128 MiB, for `n` times the time it takes to fill them.
    fn holds(n: u32) -> String {
        format!("if=/dev/zero of=/dev/null bs=134217728 count={n} 2>/dev/null")
    }

    /// Tests past their memory are ended with all they started: a test that
    /// leads its own group (`set -m`) with one there whose parent is gone,
    /// and more children, each in a group of its own, than one reading of
    /// them first holds. `dd` ends by itself, should nothing end it.
    #[test]
    fn tests_past_their_memory_are_ended_whole() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let many = "for i in {1..20}; do sleep 60 & echo $!; done";
        let test = format!("(sleep 60 & echo $!); dd {} & echo $!; wait", holds(3000));
        let (exit, pids) = run(dir.path(), &format!("set -m; {many}; bash -c '{test}' & echo $!; wait"), 64);
        assert_eq!((exit, pids.lines().count()), (OVER, 23));
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", start.elapsed());
        let alive = |pid: &str| Command::new("kill").args(["-0", pid]).output().unwrap().status.success();
        // Each look waits first, so what a run covers is not a matter of timing.
        let left = || {
            std::thread::sleep(Duration::from_millis(5));
            pids.lines().any(alive)
        };
        assert!((0..1000).any(|_| !left()), "left: {pids}");
    }

    /// A run under its memory keeps its exit, and what the tool builds with
    /// is not its tests' memory.
    #[test]
    fn a_run_within_its_memory_ends_by_itself() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(run(dir.path(), "sleep 0.3 & wait; echo a; exit 3", 64), (3, "a\n".into()));
        // A copy: a link is named by what it links to.
        std::fs::copy("/bin/dd", dir.path().join("cargo")).unwrap();
        assert_eq!(run(dir.path(), &format!("./cargo {}; exit 4", holds(40)), 64).0, 4);
        assert_eq!(run(dir.path(), "exit 5", 0).0, 5, "nothing held is past no bound");
    }
}
