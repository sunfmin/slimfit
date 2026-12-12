//! Immutable evidence. A pathname alone never proves a successful write.
use anyhow::Result;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub fn conflict(path: &str, why: impl std::fmt::Display) -> anyhow::Error {
    crate::fault::fault(
        format!("{path}: {why}"),
        "preserve the original by moving it or the unsafe link aside outside the repo. Restore the correct file from git if committed, or leave the path clear. Check permissions and retry the same command",
    )
}

pub fn directories(repo: &Path, dir: &str) -> Result<()> {
    for parent in Path::new(dir).ancestors().filter(|p| !p.as_os_str().is_empty()) {
        let path = repo.join(parent);
        if path.is_symlink() {
            return Err(conflict(dir, format!("unsafe link at {}", parent.display())));
        }
    }
    Ok(())
}

pub fn read(path: &Path) -> io::Result<String> {
    let mut file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("expected a regular file"));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(text)
}

pub fn save(repo: &Path, path: &str, text: &str, dry_run: bool) -> Result<bool> {
    let (dir, _) = path.rsplit_once('/').expect("a record directory");
    directories(repo, dir)?;
    let file = repo.join(path);
    match read(&file) {
        Ok(old) if old == text => return Ok(false),
        Ok(_) => return Err(conflict(path, "existing record differs")),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(conflict(path, e)),
    }
    if !dry_run {
        fs::create_dir_all(repo.join(dir))
            .and_then(|_| fs::File::create_new(file))
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| conflict(path, e))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn refuses_links_even_to_identical_evidence_or_a_missing_file() {
        let repo = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let dir = repo.path().join(".slimfit");
        let file = outside.path().join("a.json");
        let save = |dry| save(repo.path(), ".slimfit/a.json", "same", dry);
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
}
