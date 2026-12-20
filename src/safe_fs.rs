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

/// A hidden temporary sibling of `target` that is atomically renamed on
/// [`StagedFile::commit`] and removed automatically if dropped uncommitted.
#[derive(Debug)]
pub(crate) struct StagedFile {
    target: PathBuf,
    temp: PathBuf,
    committed: bool,
}

impl StagedFile {
    /// Create a staged sibling using a custom candidate-path generator.
    pub(crate) fn create_with<F>(target: &Path, next_path: F) -> io::Result<(Self, File)>
    where
        F: FnMut() -> PathBuf,
    {
        let (temp, file) = create_unique_temp_file_with(next_path)?;
        Ok((
            Self {
                target: target.to_path_buf(),
                temp,
                committed: false,
            },
            file,
        ))
    }

    /// Create a staged hidden sibling named with `label`.
    pub(crate) fn create(target: &Path, label: &str) -> io::Result<(Self, File)> {
        Self::create_with(target, || unique_temp_path(target, label))
    }

    /// Path of the staged temporary file.
    pub(crate) fn temp_path(&self) -> &Path {
        &self.temp
    }

    /// Write all bytes and flush a staged file handle.
    pub(crate) fn write_all_and_flush(file: &mut File, bytes: &[u8]) -> io::Result<()> {
        use std::io::Write;
        file.write_all(bytes)?;
        file.flush()
    }

    /// Atomically publish the staged file onto its target path.
    pub(crate) fn commit(mut self) -> io::Result<()> {
        std::fs::rename(&self.temp, &self.target)?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.temp);
        }
    }
}

/// Atomically write `target` through a staged sibling created with `next_path`.
///
/// The write closure runs on the staged file; the file is flushed and renamed
/// onto `target` only after the closure succeeds. On any failure the staged
/// temporary file is removed and any existing `target` is left untouched.
pub(crate) fn write_atomic_with<F, W>(target: &Path, next_path: F, write: W) -> io::Result<()>
where
    F: FnMut() -> PathBuf,
    W: FnOnce(&mut File) -> io::Result<()>,
{
    let (staged, mut file) = StagedFile::create_with(target, next_path)?;
    let result = write(&mut file).and_then(|()| std::io::Write::flush(&mut file));
    drop(file);
    result?;
    staged.commit()
}

/// Atomically write `target` through a unique hidden sibling labelled with `label`.
pub(crate) fn write_atomic<W>(target: &Path, label: &str, write: W) -> io::Result<()>
where
    W: FnOnce(&mut File) -> io::Result<()>,
{
    write_atomic_with(target, || unique_temp_path(target, label), write)
}

/// Movable backup of an existing output file for multi-file transactions.
///
/// Capturing renames an existing regular file to a hidden sibling so a failed
/// commit can restore it. [`OutputBackup::discard`] deletes the backup after
/// success; dropping an active backup restores it automatically.
#[derive(Debug)]
pub(crate) struct OutputBackup {
    target: PathBuf,
    backup: Option<PathBuf>,
    active: bool,
}

impl OutputBackup {
    /// Capture `target` if it exists; directories are rejected.
    ///
    /// Errors carry the caller-facing backup message so domain wrappers can
    /// preserve their existing error classification and wording.
    pub(crate) fn capture(target: &Path) -> io::Result<Self> {
        if !target.exists() {
            return Ok(Self {
                target: target.to_path_buf(),
                backup: None,
                active: true,
            });
        }
        if target.is_dir() {
            return Err(io::Error::other(format!(
                "output path '{}' is a directory",
                target.display()
            )));
        }
        let (backup_path, file) = create_unique_temp_file(target, "backup").map_err(|source| {
            io::Error::other(format!(
                "failed to reserve backup for '{}': {source}",
                target.display()
            ))
        })?;
        drop(file);
        if let Err(source) = std::fs::remove_file(&backup_path) {
            return Err(io::Error::other(format!(
                "failed to prepare backup for '{}': {source}",
                target.display()
            )));
        }
        if let Err(source) = std::fs::rename(target, &backup_path) {
            let _ = std::fs::remove_file(&backup_path);
            return Err(io::Error::other(format!(
                "failed to stage backup for '{}': {source}",
                target.display()
            )));
        }
        Ok(Self {
            target: target.to_path_buf(),
            backup: Some(backup_path),
            active: true,
        })
    }

    /// Restore the captured target (removing any partial new file first).
    pub(crate) fn restore(mut self) {
        self.restore_inner();
        self.active = false;
    }

    /// Delete the backup after a successful transaction.
    pub(crate) fn discard(mut self) {
        if let Some(backup) = self.backup.take() {
            let _ = std::fs::remove_file(backup);
        }
        self.active = false;
    }

    fn restore_inner(&mut self) {
        let _ = std::fs::remove_file(&self.target);
        if let Some(backup) = self.backup.take() {
            let _ = std::fs::rename(backup, &self.target);
        }
    }
}

impl Drop for OutputBackup {
    fn drop(&mut self) {
        if self.active {
            self.restore_inner();
        }
    }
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

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn write_atomic_commits_and_removes_staged_temp() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.txt");
        write_atomic(&target, "tmp-test", |file| {
            use std::io::Write as _;
            file.write_all(b"new content")
        })
        .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new content");
        assert_eq!(names_in(dir.path()), vec!["out.txt"]);
    }

    #[test]
    fn write_atomic_failure_preserves_existing_and_cleans_temp() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.txt");
        std::fs::write(&target, b"keep me").unwrap();
        let err = write_atomic(&target, "tmp-test", |file| {
            use std::io::Write as _;
            file.write_all(b"partial")?;
            Err(io::Error::other("injected write failure"))
        })
        .unwrap_err();
        assert!(err.to_string().contains("injected write failure"));
        assert_eq!(std::fs::read(&target).unwrap(), b"keep me");
        assert_eq!(names_in(dir.path()), vec!["out.txt"]);

        let missing = dir.path().join("missing.txt");
        let _ = write_atomic(&missing, "tmp-test", |_| Err(io::Error::other("boom")));
        assert!(!missing.exists());
        assert_eq!(names_in(dir.path()), vec!["out.txt"]);
    }

    #[test]
    fn write_atomic_rename_failure_cleans_temp_and_keeps_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("is-a-dir");
        std::fs::create_dir(&target).unwrap();
        assert!(
            write_atomic(&target, "tmp-test", |file| {
                use std::io::Write as _;
                file.write_all(b"data")
            })
            .is_err()
        );
        assert!(target.is_dir());
        assert_eq!(names_in(dir.path()), vec!["is-a-dir"]);
    }

    #[test]
    fn write_atomic_with_uses_custom_candidate_names() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("custom.txt");
        let mut calls = 0usize;
        write_atomic_with(
            &target,
            || {
                calls += 1;
                dir.path().join(format!(".custom-{calls}"))
            },
            |file| StagedFile::write_all_and_flush(file, b"payload"),
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(std::fs::read(&target).unwrap(), b"payload");
        assert_eq!(names_in(dir.path()), vec!["custom.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn write_atomic_creates_private_output_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("private.txt");
        write_atomic(&target, "tmp-test", |file| {
            StagedFile::write_all_and_flush(file, b"secret")
        })
        .unwrap();
        assert_eq!(
            std::fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn output_backup_restores_and_discards_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("out.pdf");
        std::fs::write(&target, b"old").unwrap();
        let backup = OutputBackup::capture(&target).unwrap();
        assert!(!target.exists());
        std::fs::write(&target, b"new").unwrap();
        backup.restore();
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(names_in(dir.path()), vec!["out.pdf"]);

        let backup = OutputBackup::capture(&target).unwrap();
        std::fs::write(&target, b"newer").unwrap();
        backup.discard();
        assert_eq!(std::fs::read(&target).unwrap(), b"newer");
        assert_eq!(names_in(dir.path()), vec!["out.pdf"]);
    }

    #[test]
    fn output_backup_handles_missing_targets_and_auto_restores_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("fresh.pdf");
        let backup = OutputBackup::capture(&target).unwrap();
        std::fs::write(&target, b"partial").unwrap();
        backup.restore();
        assert!(!target.exists());
        assert!(names_in(dir.path()).is_empty());

        let backup = OutputBackup::capture(&target).unwrap();
        std::fs::write(&target, b"partial").unwrap();
        drop(backup);
        assert!(!target.exists(), "dropping an active backup must roll back");

        let backup = OutputBackup::capture(&target).unwrap();
        std::fs::write(&target, b"final").unwrap();
        backup.discard();
        assert_eq!(std::fs::read(&target).unwrap(), b"final");
    }

    #[test]
    fn output_backup_rejects_directory_without_modifying_it() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("is-a-dir");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.txt"), b"keep").unwrap();
        let err = OutputBackup::capture(&target).unwrap_err();
        assert!(err.to_string().contains("is a directory"));
        assert_eq!(std::fs::read(target.join("keep.txt")).unwrap(), b"keep");
    }

    #[cfg(unix)]
    #[test]
    fn output_backup_restores_symlink_without_touching_target() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"untouched").unwrap();
        let link = dir.path().join("out.pdf");
        symlink(&victim, &link).unwrap();
        let backup = OutputBackup::capture(&link).unwrap();
        assert!(!link.exists());
        std::fs::write(&link, b"new").unwrap();
        backup.restore();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");
    }
}
