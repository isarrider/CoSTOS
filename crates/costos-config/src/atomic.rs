//! Writing a file so that a crash or a power cut leaves either the old
//! file or the new one, never half of one (ARCHITECTURE 8.10).
//!
//! Every file CoSTOS keeps (settings revisions, counters, alarms, users,
//! tokens, the event log's rewrite, secrets, `costosd`'s request files,
//! the metric buffer's held samples) goes through here, so there is one
//! way of doing it and one place to get it right:
//!
//! | Step | Why | 🟢🟡🔴 without it |
//! |---|---|---|
//! | 1. write a temporary file beside the target (`.<name>.tmp`, same directory so the rename stays on one file system) | the target is never opened for writing, so nothing can see it half-written | 🔴 a kill mid-write leaves a cut-off file |
//! | 2. `fsync` the temporary file | its contents are on the card before the rename makes them visible | 🔴 a power cut after the rename can leave an empty or zero-filled file under the real name (the rename was written, the data not yet) |
//! | 3. `rename` over the target | atomic on POSIX: a reader sees the old file or the new one | 🔴 a copy or truncate-and-write has a moment with neither |
//! | 4. `fsync` the directory | the rename is an entry in the directory; until that is flushed a power cut can bring back the old file (or, for a new file, none) | 🟡 the old version comes back after a power cut: not damaged, but a saved change is lost |
//!
//! A kill -9 only shows steps 1 and 3 (the page cache survives a process
//! crash); steps 2 and 4 matter for a power cut, which the crash test
//! (`tools/crash/`) cannot pull. That is why they are written once, here,
//! and covered by review rather than left to each writer.
//!
//! Loaders ignore the temporary files: they all start with a dot or end in
//! `.tmp`, and none is ever read as the real file. A temporary file left by
//! a crash is overwritten by the next write.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The temporary file for `path`: `.<name>.tmp` in the same directory.
pub fn temp_path(path: &Path) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    dir.join(format!(".{name}.tmp"))
}

/// Writes `bytes` to `path` atomically (module docs: temporary file,
/// `fsync`, rename, `fsync` of the directory). The new file gets the
/// usual permissions (the umask decides).
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_mode(path, bytes, 0o666)
}

/// As [`write()`], but the file is readable by its owner only (0600): for
/// secrets (passwords for mail and MQTT, the setup code).
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_mode(path, bytes, 0o600)
}

/// The shared body of [`write()`] and [`write_private`].
fn write_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    // An empty parent ("users.json") means the current directory.
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let tmp = temp_path(path);
    {
        // Step 1: the temporary file, truncated if a crash left one.
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(mode)
            .open(&tmp)?;
        f.write_all(bytes)?;
        // Step 2: on the card before the rename makes it visible.
        f.sync_all()?;
    }
    // Step 3: the atomic switch.
    fs::rename(&tmp, path)?;
    // Step 4: the rename is a directory entry; flush that too.
    File::open(dir)?.sync_all()
}

/// Removes `path` and flushes the directory, so a removal (a revoked
/// token's file, released held samples) isn't undone by a power cut.
/// Fine if the file isn't there.
pub fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => {
            let dir = path.parent().unwrap_or(Path::new("."));
            let dir = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            };
            File::open(dir)?.sync_all()
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "costos-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn writes_replaces_and_leaves_no_temporary_file() {
        let d = dir();
        let p = d.join("x.json");
        write(&p, b"one").unwrap();
        write(&p, b"two").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"two");
        assert!(!temp_path(&p).exists());
        let names: Vec<_> = fs::read_dir(&d).unwrap().collect();
        assert_eq!(names.len(), 1, "only the target is left");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_leftover_temporary_file_is_overwritten_not_appended() {
        // A crash between steps 1 and 3 leaves the temporary file; the next
        // write must start it from empty.
        let d = dir();
        let p = d.join("x.json");
        fs::write(temp_path(&p), b"a much longer half-written leftover").unwrap();
        write(&p, b"new").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"new");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn private_files_are_owner_only() {
        let d = dir();
        let p = d.join("secret");
        write_private(&p, b"s3cret").unwrap();
        let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_temporary_file_is_beside_the_target_and_hidden() {
        assert_eq!(
            temp_path(Path::new("/var/lib/costos/users.json")),
            Path::new("/var/lib/costos/.users.json.tmp")
        );
    }

    #[test]
    fn remove_is_fine_when_the_file_is_gone() {
        let d = dir();
        let p = d.join("gone");
        remove(&p).unwrap();
        fs::write(&p, b"x").unwrap();
        remove(&p).unwrap();
        assert!(!p.exists());
        fs::remove_dir_all(d).unwrap();
    }
}
