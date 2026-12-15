//! What turtles leaves in /tmp. It copies the module there, about 1 GiB
//! built, in directories named `turtles[-<what for>].<its pid>.<random>`
//! (MoonBit's `@fs.tmpdir`, whatever `$TMPDIR` says), and removes them as it
//! ends, but not when it is killed. slimfit removes those then.

use crate::preset::Preset;
use std::os::unix::fs::MetadataExt;

/// Removes what ended turtles left, as it is made and as it is dropped,
/// around a command of a MoonBit suite that runs turtles; around any other
/// suite's, nothing.
pub(super) struct Swept(Preset);

impl Swept {
    pub(super) fn around(preset: Preset) -> Self {
        let swept = Self(preset);
        swept.sweep();
        swept
    }

    fn sweep(&self) {
        if self.0 != Preset::Moonbit {
            return;
        }
        // SAFETY: reads this process's user.
        let user = unsafe { libc::geteuid() };
        for entry in std::fs::read_dir("/tmp").into_iter().flatten().flatten() {
            // Its name first: /tmp may hold tens of thousands of others' entries, and each stat costs.
            let left = entry.file_name().to_str().and_then(maker).is_some_and(ended);
            if !left || !entry.metadata().is_ok_and(|m| m.uid() == user) {
                continue;
            }
            let path = entry.path();
            match std::fs::remove_dir_all(&path) {
                Ok(()) => eprintln!("slimfit: removed {}, left by a turtles that was killed", path.display()),
                Err(e) => eprintln!("slimfit: {}, left by a turtles that was killed, stays: {e}", path.display()),
            }
        }
    }
}

impl Drop for Swept {
    fn drop(&mut self) {
        self.sweep();
    }
}

/// The pid of the turtles that made the directory `name`; none when it is
/// not named as turtles names its own.
fn maker(name: &str) -> Option<i32> {
    let mut parts = name.split('.');
    let (made, pid, _random) = (parts.next()?, parts.next()?, parts.next()?);
    let turtles = made == "turtles" || made.starts_with("turtles-");
    pid.parse().ok().filter(|_| turtles && parts.next().is_none())
}

/// Whether no process is `pid`: one of another user's is there too.
fn ended(pid: i32) -> bool {
    // SAFETY: signal 0 is sent to none: it asks whether the process is there.
    let there = unsafe { libc::kill(pid, 0) } == 0;
    !there && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(test)]
mod t {
    use super::super::Run;
    use super::*;
    use std::path::Path;

    /// A directory of a turtles that has ended is gone once a mutants
    /// command has run, whether it was there before or the command's own,
    /// killed, left it; one whose maker runs (another checkout's run) is
    /// kept, as is what is not named as turtles names its own.
    #[test]
    fn what_a_killed_turtles_left_is_removed_and_a_running_ones_kept() {
        let d = tempfile::tempdir().unwrap();
        let mut ended = std::process::Command::new("true").spawn().unwrap();
        ended.wait().unwrap();
        let left = |name: String| tempfile::Builder::new().prefix(&name).tempdir_in("/tmp").unwrap();
        let before = left(format!("turtles-list.{}.", ended.id()));
        std::fs::create_dir(before.path().join("reference")).unwrap();
        let kept = [
            left(format!("turtles.{}.", std::process::id())),
            // Another user's process, which no signal of ours reaches.
            left("turtles.1.".into()),
            left(format!("turtles-notes.x{}.", ended.id())),
            left(format!("turtlesque.{}.", ended.id())),
        ];
        let suite = Preset::Moonbit.suite();
        let run = Run::new(d.path(), &suite, d.path().into());
        let killed = "sh -c 'd=/tmp/turtles.$$.5f; mkdir -p $d/worker-0; echo $d; kill -9 $$'";
        let (log, ok) = run.shell(killed, "mutants", &[]).unwrap();
        let said = std::fs::read_to_string(log).unwrap();
        let during = Path::new(said.lines().next().unwrap());
        assert!(!ok && during.starts_with("/tmp"), "{said}");
        assert!(!during.exists(), "left by the command: {said}");
        assert!(!before.path().exists(), "left before it");
        assert!(kept.iter().all(|k| k.path().exists()), "{kept:?}");
    }
}
