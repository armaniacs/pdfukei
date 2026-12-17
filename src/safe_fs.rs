//! Safe filesystem helpers for temporary files, private logs, and atomic rewrites.
//!
//! Newly created temporary and private files are opened with `create_new(true)`
//! (so pre-existing files and symlinks are never followed) and, on Unix, mode
//! `0o600` from the moment of creation. Unique names combine the process id,
//! a monotonically increasing counter, and the current time so concurrent
//! calls and processes do not collide.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Maximum number of unique-name attempts before reporting a collision.
const MAX_UNIQUE_ATTEMPTS: usize = 64;

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Process-unique token: PID + in-process counter + timestamp nanoseconds.
pub(crate) fn unique_token() -> String {
    let seq = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{seq}-{nanos}", std::process::id())
}

/// Hidden sibling path of `target` with a fresh unique token.
///
/// Lives in the same directory as `target` so a subsequent rename is atomic.
pub(crate) fn unique_temp_path(target: &Path, label: &str) -> PathBuf {
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "output".to_string());
    let tmp_name = format!(".{file_name}.{label}-{}", unique_token());
    match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

/// Open a brand-new file with `create_new(true)`, mode `0o600` on Unix.
///
/// Fails with `AlreadyExists` when `path` already exists, including when it is
/// a symlink; the symlink target is never opened or modified.
pub(crate) fn open_private_create_new(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

/// Open an append-only file, creating it privately (`0o600`) when new.
pub(crate) fn open_private_append(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
}

/// Create a fresh file from candidate paths produced by `next_path`, using
/// `create_new(true)` and private permissions, retrying on name collisions.
pub(crate) fn create_unique_temp_file_with<F>(mut next_path: F) -> io::Result<(PathBuf, File)>
where
    F: FnMut() -> PathBuf,
{
    let mut last_collision = None;
    for _ in 0..MAX_UNIQUE_ATTEMPTS {
        let path = next_path();
        match open_private_create_new(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                last_collision = Some(err);
            }
            Err(err) => return Err(err),
        }
    }
    Err(last_collision.unwrap_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique temporary file",
        )
    }))
}

/// Create a unique hidden sibling of `target` with `create_new(true)` and
/// private permissions, retrying on name collisions.
pub(crate) fn create_unique_temp_file(target: &Path, label: &str) -> io::Result<(PathBuf, File)> {
    create_unique_temp_file_with(|| unique_temp_path(target, label))
}

/// Recursively create `path`, giving newly created directories mode `0o700` on
/// Unix (existing directories are left untouched).
pub(crate) fn create_private_dir_all(path: &Path) -> io::Result<()> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(path)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_tokens_and_temp_paths_differ_between_calls() {
        assert_ne!(unique_token(), unique_token());
        let output = Path::new("/tmp/pdfukei-out.pdf");
        assert_ne!(
            unique_temp_path(output, "tmp-pdfukei"),
            unique_temp_path(output, "tmp-pdfukei")
        );
    }

    #[test]
    fn open_private_create_new_creates_private_file_and_rejects_existing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fresh.tmp");
        let file = open_private_create_new(&path).unwrap();
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let err = open_private_create_new(&path).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[cfg(unix)]
    #[test]
    fn open_private_create_new_rejects_symlink_without_touching_target() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"untouched").unwrap();
        let link = dir.path().join("link.tmp");
        symlink(&victim, &link).unwrap();

        let err = open_private_create_new(&link).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");
    }

    #[cfg(unix)]
    #[test]
    fn open_private_append_rejects_symlink_without_touching_target() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"untouched").unwrap();
        let link = dir.path().join("log.jsonl");
        symlink(&victim, &link).unwrap();

        assert!(open_private_append(&link).is_err());
        assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");
    }

    #[test]
    fn create_unique_temp_file_creates_hidden_private_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.pdf");
        let (p1, f1) = create_unique_temp_file(&target, "tmp-pdfukei").unwrap();
        let (p2, f2) = create_unique_temp_file(&target, "tmp-pdfukei").unwrap();
        assert_ne!(p1, p2);
        assert_eq!(p1.parent(), Some(dir.path()));
        let name1 = p1.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name1.starts_with(".out.pdf.tmp-pdfukei-"),
            "unexpected temp name: {name1}"
        );
        drop(f1);
        drop(f2);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [&p1, &p2] {
                assert_eq!(
                    std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn create_private_dir_all_uses_0700_for_new_directories() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        create_private_dir_all(&nested).unwrap();
        assert!(nested.is_dir());
        assert_eq!(
            std::fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}
