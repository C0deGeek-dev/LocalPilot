//! Lock files (spec L-5, L-6).
//!
//! A lock is a file created exclusively and released by deleting it. This is
//! the same protocol every implementation uses on the same mailbox: two
//! implementations must see each other's locks. The holder also keeps the
//! file open, which is what tells a live holder from a dead one: on POSIX it
//! holds an `flock` that the kernel drops with the process, and on Windows
//! its handle, opened without delete sharing, refuses the delete itself.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::error::MeshError;
use crate::timefmt::utc_now;

/// How often a busy lock is retried.
pub const RETRY: Duration = Duration::from_millis(50);
/// How long acquisition waits before it gives up.
pub const DEADLINE: Duration = Duration::from_secs(10);
/// A lock file older than this may be reaped once, when nothing holds it.
pub const STALE: Duration = Duration::from_secs(60);

/// The lock paths this process holds.
static HELD: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Whether this process holds the lock at `path`.
pub(crate) fn held(path: &Path) -> bool {
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(path)
}

/// A held lock; dropping it releases the lock.
#[derive(Debug)]
pub struct Lock {
    path: PathBuf,
    file: Option<fs::File>,
    /// The line written into the file, which tells it from a successor's.
    #[cfg_attr(unix, allow(dead_code))]
    stamp: String,
}

impl Lock {
    /// Acquire the lock at `path` within [`DEADLINE`].
    ///
    /// # Errors
    /// [`MeshError::LockBusy`] if it is still held at the deadline (after one
    /// reap of an orphaned lock); [`MeshError::Io`] for other failures.
    pub fn acquire(path: &Path) -> Result<Self, MeshError> {
        Self::acquire_within(path, DEADLINE, STALE)
    }

    /// [`Lock::acquire`] with explicit timings (for tests).
    ///
    /// # Errors
    /// As [`Lock::acquire`].
    pub fn acquire_within(
        path: &Path,
        deadline: Duration,
        stale: Duration,
    ) -> Result<Self, MeshError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| MeshError::io(parent, e))?;
        }
        Self::acquire_in(path, deadline, stale)
    }

    /// [`Lock::acquire`] that never creates the lock's directory.
    ///
    /// # Errors
    /// As [`Lock::acquire`]; [`MeshError::Io`] with `NotFound` when the
    /// directory is gone.
    pub(crate) fn acquire_existing(path: &Path) -> Result<Self, MeshError> {
        Self::acquire_in(path, DEADLINE, STALE)
    }

    fn acquire_in(path: &Path, deadline: Duration, stale: Duration) -> Result<Self, MeshError> {
        let busy = || MeshError::LockBusy(path.display().to_string());
        let end = Instant::now() + deadline;
        let mut reaped = false;
        loop {
            match create(path) {
                Ok(mut f) => {
                    #[cfg(unix)]
                    {
                        // Not a blocking flock: a reaper that inspects the new
                        // file holds its flock for a moment, and one that
                        // stalls there must not hold this writer past its
                        // deadline. On failure the file stays: whoever holds
                        // its flock may remove it and let a successor take the
                        // path at any moment, so no delete here is safe.
                        loop {
                            match f.try_lock() {
                                Ok(()) => break,
                                Err(fs::TryLockError::WouldBlock) if Instant::now() < end => {
                                    std::thread::sleep(RETRY);
                                }
                                Err(fs::TryLockError::WouldBlock) => return Err(busy()),
                                Err(fs::TryLockError::Error(e)) => {
                                    return Err(MeshError::io(path, e))
                                }
                            }
                        }
                        // A reaper may have removed the file between its
                        // creation and the flock, which then covers an
                        // unlinked file.
                        if !own(&f, path) {
                            continue;
                        }
                    }
                    let stamp = format!("{} {}\n", std::process::id(), utc_now());
                    // Informational for other processes; a failure to write
                    // it does not matter, the file's existence is the lock.
                    let _ = f.write_all(stamp.as_bytes());
                    HELD.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(path.to_path_buf());
                    return Ok(Self {
                        path: path.to_path_buf(),
                        file: Some(f),
                        stamp,
                    });
                }
                // On Windows, re-creating a lock file whose delete is still
                // pending is refused as access denied: the same "busy".
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
                    ) =>
                {
                    if Instant::now() < end {
                        std::thread::sleep(RETRY);
                        continue;
                    }
                    if !reaped {
                        match reap(path, stale) {
                            Ok(true) => {
                                reaped = true;
                                continue;
                            }
                            // Released right at the deadline: one short grace.
                            Err(ref m)
                                if m.kind() == io::ErrorKind::NotFound
                                    && Instant::now() < end + Duration::from_secs(1) =>
                            {
                                std::thread::sleep(RETRY);
                                continue;
                            }
                            _ => {}
                        }
                    }
                    return Err(busy());
                }
                Err(e) => return Err(MeshError::io(path, e)),
            }
        }
    }
}

/// Create the lock file, open for as long as the lock is held.
fn create(path: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE: the
        // open handle is what refuses a reaper's delete.
        o.share_mode(3);
    }
    o.open(path)
}

/// Whether `path` still names the file open as `f`.
#[cfg(unix)]
fn own(f: &fs::File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (f.metadata(), fs::metadata(path)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Remove the lock file at `path` if it is orphaned (spec L-5): `true` when
/// removed. Age alone never decides. A reaper that is refused the flock has
/// met a live holder. Once granted, the age and the path are read again under
/// it: the file may be a successor's, created since the deadline, or already
/// replaced by another reaper.
#[cfg(unix)]
fn reap(path: &Path, stale: Duration) -> io::Result<bool> {
    // A lock file that cannot be opened cannot be shown to be orphaned.
    let f = match fs::OpenOptions::new().read(true).write(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Ok(false),
        Err(e) => return Err(e),
    };
    if f.try_lock().is_err() {
        return Ok(false);
    }
    if age(f.metadata()?.modified()?) <= stale || !own(&f, path) {
        return Ok(false);
    }
    fs::remove_file(path)?;
    Ok(true)
}

/// Remove the lock file at `path` if it is orphaned (spec L-5): `true` when
/// removed. Age alone never decides: a live holder's open handle refuses the
/// delete.
#[cfg(windows)]
fn reap(path: &Path, stale: Duration) -> io::Result<bool> {
    if age(fs::metadata(path)?.modified()?) <= stale {
        return Ok(false);
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if refused_by_a_handle(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether a delete failed because another handle keeps the file open
/// (`ERROR_ACCESS_DENIED` or `ERROR_SHARING_VIOLATION`).
#[cfg(windows)]
fn refused_by_a_handle(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32)
}

impl Drop for Lock {
    #[cfg(unix)]
    fn drop(&mut self) {
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.path);
        // Unlinked before the flock is dropped, and only while the path is
        // still this lock's file: a build that reaps by age alone may have
        // removed it, and the path would then name a successor's lock.
        if let Some(f) = self.file.take() {
            if own(&f, &self.path) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }

    #[cfg(windows)]
    fn drop(&mut self) {
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.path);
        // The file cannot be deleted while its handle is open, so the handle
        // goes first. A reaper may remove the closed file and a successor take
        // the path before the delete below: the delete is then refused, and
        // the file carries another stamp. That is a released lock.
        drop(self.file.take());
        for _ in 0..40 {
            match fs::remove_file(&self.path) {
                Err(e) if refused_by_a_handle(&e) => match fs::read_to_string(&self.path) {
                    Ok(text) if text != self.stamp => return,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return,
                    _ => std::thread::sleep(RETRY),
                },
                _ => return,
            }
        }
    }
}

fn age(modified: SystemTime) -> Duration {
    SystemTime::now()
        .duration_since(modified)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_is_a_file_that_exists_while_held() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("journal").join("codex.lock");
        {
            let _held = Lock::acquire(&path).unwrap();
            assert!(path.exists());
            let body = fs::read_to_string(&path).unwrap();
            assert!(body.starts_with(&format!("{} ", std::process::id())));
        }
        assert!(!path.exists(), "released on drop");
    }

    #[test]
    fn a_held_lock_fails_bounded_and_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        let _held = Lock::acquire(&path).unwrap();
        let started = Instant::now();
        let err = Lock::acquire_within(&path, Duration::from_millis(300), STALE).unwrap_err();
        assert!(matches!(err, MeshError::LockBusy(_)));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(path.exists(), "a live holder's lock is not reaped");
    }

    #[test]
    fn a_live_holder_is_never_reaped_by_age() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        let _held = Lock::acquire(&path).unwrap();
        let old = SystemTime::now() - Duration::from_secs(120);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let err = Lock::acquire_within(&path, Duration::from_millis(100), STALE).unwrap_err();
        assert!(matches!(err, MeshError::LockBusy(_)));
        assert!(path.exists(), "an old lock with a live holder stays");
        assert!(held(&path));
    }

    #[test]
    fn a_dead_holders_lock_is_reaped_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        fs::write(&path, "1 1970-01-01T00:00:00Z\n").unwrap();
        // Treat anything older than zero as stale, so the reap happens at the
        // (short) deadline.
        let _held =
            Lock::acquire_within(&path, Duration::from_millis(100), Duration::ZERO).unwrap();
        assert!(path.exists(), "now held by us");
    }

    #[test]
    fn a_lock_released_by_another_thread_is_acquired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");
        let held = Lock::acquire(&path).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(held);
        });
        let _mine = Lock::acquire(&path).unwrap();
        t.join().unwrap();
    }
}
