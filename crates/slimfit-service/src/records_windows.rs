//! Immutable records on Windows. Keep directory handles while walking the
//! path. A hard link publishes the completed file without replacing a winner.
use anyhow::Result;
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn conflict(path: &str, why: impl std::fmt::Display) -> anyhow::Error {
    crate::fault::fault(
        format!("{path}: {why}"),
        "preserve any original or unsafe link outside the repo, check space and permissions, then retry",
    )
}

pub fn directory(repo: &Path, path: &str, create: bool) -> io::Result<Option<Dir>> {
    let mut dir = Dir::open_ambient_dir(repo, ambient_authority())?;
    for part in Path::new(path).components() {
        let Component::Normal(name) = part else { return Err(io::Error::other("unsafe record path")) };
        dir = match dir.open_dir_nofollow(name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                if let Err(e) = dir.create_dir(name)
                    && e.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(e);
                }
                dir.open_dir_nofollow(name)?
            }
            other => other?,
        };
    }
    Ok(Some(dir))
}

fn split(path: &str) -> io::Result<(&str, &str)> {
    let (parent, name) = path.rsplit_once('/').ok_or(io::ErrorKind::InvalidInput)?;
    if name.contains(['\\', ':']) || matches!(name, "" | "." | "..") {
        return Err(io::Error::other("unsafe record name"));
    }
    Ok((parent, name))
}

fn contents(dir: &Dir, name: &str) -> io::Result<String> {
    let file = dir.open_with(name, OpenOptions::new().read(true).follow(FollowSymlinks::No))?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    io::read_to_string(file)
}

pub fn read(repo: &Path, path: &str) -> io::Result<String> {
    let (parent, name) = split(path)?;
    let dir = directory(repo, parent, false)?.ok_or(io::ErrorKind::NotFound)?;
    contents(&dir, name)
}

pub fn save(repo: &Path, path: &str, text: &str, dry_run: bool) -> Result<bool> {
    let op = || -> io::Result<bool> {
        let (parent, name) = split(path)?;
        let Some(dir) = directory(repo, parent, !dry_run)? else { return Ok(true) };
        let compare = |old: String| {
            if old == text { Ok(false) } else { Err(io::Error::other("existing record differs")) }
        };
        match contents(&dir, name) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            old => return compare(old?),
        }
        if dry_run {
            return Ok(true);
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (tmp, mut file) = loop {
            let tmp = format!(".record-{}-{}.tmp", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            match dir.open_with(&tmp, OpenOptions::new().write(true).create_new(true)) {
                Ok(file) => break (tmp, file),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        };
        let written = file.write_all(text.as_bytes()).and_then(|()| file.sync_all());
        drop(file);
        let result = written.and_then(|()| match dir.hard_link(&tmp, &dir, name) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => compare(contents(&dir, name)?),
            Err(e) => Err(e),
        });
        dir.remove_file(&tmp)?;
        result
    };
    op().map_err(|e| conflict(path, e))
}

#[test]
fn windows_records_are_immutable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let name = ".slimfit/records/one.json";
    assert!(save(root, name, "one", true).unwrap());
    assert!(!root.join(".slimfit").exists());
    assert!(save(root, name, "one", false).unwrap());
    assert!(!save(root, name, "one", false).unwrap());
    assert!(save(root, name, "two", false).is_err());
    assert!(save(root, "../outside.json", "bad", false).is_err());
    assert_eq!(read(root, name).unwrap(), "one");
}
