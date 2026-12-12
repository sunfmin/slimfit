//! Immutable evidence. A pathname alone never proves a successful write.
use anyhow::Result;
use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with, unlinkat};
use rustix::io::Errno;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn conflict(path: &str, why: impl std::fmt::Display) -> anyhow::Error {
    crate::fault::fault(
        format!("{path}: {why}"),
        "preserve any original or unsafe link by moving it outside the repo. Restore the correct file from git if committed, or leave the path clear. Check space and permissions, then retry the same command",
    )
}

// Pin each directory before descending. A replaced parent cannot redirect
// the write, the final rename, or cleanup through a symlink.
pub fn directory(repo: &Path, path: &str, create: bool) -> io::Result<Option<File>> {
    let mut dir = File::open(repo)?;
    for part in Path::new(path).components() {
        let Component::Normal(name) = part else { return Err(io::Error::other("unsafe record path")) };
        let open = || openat(&dir, name, OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty());
        dir = match open() {
            Err(Errno::NOENT) if !create => return Ok(None),
            Err(Errno::NOENT) => match mkdirat(&dir, name, Mode::from_raw_mode(0o777)) {
                Ok(()) | Err(Errno::EXIST) => open()?,
                Err(e) => return Err(e.into()),
            },
            other => other?,
        }
        .into();
    }
    Ok(Some(dir))
}

pub fn read(repo: &Path, path: &str) -> io::Result<String> {
    let (parent, name) = path.rsplit_once('/').ok_or(io::ErrorKind::InvalidInput)?;
    let dir = directory(repo, parent, false)?.ok_or(io::ErrorKind::NotFound)?;
    contents(&dir, name)
}

fn contents(dir: &File, name: &str) -> io::Result<String> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(openat(dir, name, flags, Mode::empty())?);
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    io::read_to_string(file)
}

pub fn save(repo: &Path, path: &str, text: &str, dry_run: bool) -> Result<bool> {
    let (parent, name) = path.rsplit_once('/').expect("a record directory");
    let Some(dir) = directory(repo, parent, !dry_run).map_err(|e| conflict(path, e))? else { return Ok(true) };
    match contents(&dir, name) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if dry_run {
                return Ok(true);
            }
            publish(&dir, name, text, |file| file.write_all(text.as_bytes()))
        }
        old => old.and_then(|old| compare(old, text)),
    }
    .map_err(|e| conflict(path, e))
}

fn compare(old: String, text: &str) -> io::Result<bool> {
    if old != text {
        return Err(io::Error::other("existing record differs"));
    }
    Ok(false)
}

/// The number of the next temporary file `publish` tries, in this process.
static NEXT: AtomicU64 = AtomicU64::new(0);

fn publish(dir: &File, name: &str, text: &str, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<bool> {
    let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
    let (tmp, mut file) = loop {
        let tmp = format!(".record-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        match openat(dir, &tmp, flags, Mode::from_raw_mode(0o666)) {
            Ok(fd) => break (tmp, File::from(fd)),
            Err(Errno::EXIST) => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let result = write(&mut file).and_then(|()| file.sync_all()).and_then(|()| {
        match renameat_with(dir, &tmp, dir, name, RenameFlags::NOREPLACE) {
            Ok(()) => Ok(true),
            // Another writer won after the initial lookup.
            Err(Errno::EXIST) => compare(contents(dir, name)?, text),
            Err(e) => Err(e.into()),
        }
    });
    if !matches!(result, Ok(true)) {
        unlinkat(dir, &tmp, AtFlags::empty())?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn refuses_links_even_to_identical_evidence_or_a_missing_file() {
        let repo = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let dir = repo.path().join(".slimfit");
        let file = outside.path().join("a.json");
        let save = |dry| save(repo.path(), ".slimfit/a.json", "same", dry);
        assert!(save(true).unwrap() && !dir.exists());
        symlink(outside.path(), &dir).unwrap();
        assert!(save(false).is_err() && !file.exists());
        fs::remove_file(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        symlink(&file, dir.join("a.json")).unwrap();
        for content in [None, Some("same")] {
            if let Some(text) = content {
                fs::write(&file, text).unwrap();
            }
            assert!(save(true).is_err() && save(false).is_err());
            assert_eq!(fs::read_link(dir.join("a.json")).unwrap(), file);
            assert_eq!(fs::read_to_string(&file).ok().as_deref(), content);
        }
    }

    /// A temporary name taken (another process's, before it renamed) is
    /// passed over, never written; a directory that cannot be written to
    /// fails the write and leaves no record.
    #[test]
    fn a_taken_temporary_name_is_skipped_and_an_unwritable_directory_fails() {
        use std::os::unix::fs::PermissionsExt;
        let repo = tempfile::tempdir().unwrap();
        let dir = File::open(repo.path()).unwrap();
        let next = NEXT.load(Ordering::Relaxed);
        let taken: Vec<_> =
            (next..next + 8).map(|n| repo.path().join(format!(".record-{}-{n}.tmp", std::process::id()))).collect();
        for file in &taken {
            fs::write(file, "theirs").unwrap();
        }
        assert!(publish(&dir, "record.json", "whole", |f| f.write_all(b"whole")).unwrap());
        assert_eq!(fs::read_to_string(repo.path().join("record.json")).unwrap(), "whole");
        assert!(taken.iter().all(|f| fs::read_to_string(f).unwrap() == "theirs"));
        assert_eq!(fs::read_dir(repo.path()).unwrap().count(), taken.len() + 1);
        fs::set_permissions(repo.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let error = publish(&dir, "other.json", "whole", |f| f.write_all(b"whole")).unwrap_err();
        fs::set_permissions(repo.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!repo.path().join("other.json").exists());
    }

    #[test]
    fn a_fifo_is_refused_without_waiting_for_a_writer() {
        let repo = tempfile::tempdir().unwrap();
        let path = repo.path().join("record.json");
        assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
        let dir = File::open(repo.path()).unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || send.send(contents(&dir, "record.json")).unwrap());
        let error = recv.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap_err();
        assert!(error.to_string().contains("regular file") && path.exists());
    }

    #[test]
    fn a_partial_write_never_appears_and_a_racing_winner_is_checked() {
        let repo = tempfile::tempdir().unwrap();
        let dir = File::open(repo.path()).unwrap();
        let file = repo.path().join("record.json");
        let entries = || fs::read_dir(repo.path()).unwrap().count();
        for winner in [None, Some("whole"), Some("different")] {
            let result = publish(&dir, "record.json", "whole", |tmp| {
                tmp.write_all(b"wh")?;
                assert!(!file.exists());
                let Some(other) = winner else { return Err(io::Error::other("disk full")) };
                fs::write(&file, other)?;
                tmp.write_all(b"ole")
            });
            if let Some(other) = winner {
                assert_eq!(fs::read_to_string(&file).unwrap(), other);
                if other == "whole" {
                    assert!(!result.unwrap());
                } else {
                    assert!(result.unwrap_err().to_string().contains("differs"));
                }
                fs::remove_file(&file).unwrap();
            } else {
                assert_eq!(result.unwrap_err().to_string(), "disk full");
            }
            assert_eq!(entries(), 0);
        }
    }
}
