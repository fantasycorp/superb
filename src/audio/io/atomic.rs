//! Whole-file writes that a crash cannot cut short.
//!
//! A plain `fs::write` truncates the target first, so a crash or a full disk
//! halfway through leaves a half-written file where a good one was. [`write`]
//! writes a uniquely named temporary file beside the target, syncs it to disk
//! and renames it over the target, so a reader sees the old file or the new
//! one and never a part of either. The temporary file is removed if anything
//! fails.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::audio::{Result, SuperbError};

/// Writes `bytes` to `path` whole: to `.<name>.<pid>-<n>.tmp` in the same
/// folder (the same file system, so the rename is atomic), `sync_all`, then
/// `rename` over `path`. The process id and a counter keep two writers from
/// sharing a temporary file. On any failure the temporary file is removed
/// and `path` is left as it was.
#[cfg_attr(not(feature = "daw"), allow(dead_code))]
pub(crate) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = temp_path(path);
    let written = File::create(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .map_err(|e| SuperbError::io("write", &tmp, &e));
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(SuperbError::io("write", path, &e));
    }
    Ok(())
}

/// Like [`write`], with the file written by `write` (a WAV writer, say) at
/// the temporary path it is handed. The file is synced and renamed over
/// `path` once `write` returns `Ok`; on any error the temporary file is
/// removed and `path` is left as it was.
#[cfg_attr(not(feature = "daw"), allow(dead_code))]
pub(crate) fn write_with(path: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let tmp = temp_path(path);
    let written = write(&tmp).and_then(|()| {
        File::options()
            .write(true)
            .open(&tmp)
            .and_then(|file| file.sync_all())
            .map_err(|e| SuperbError::io("write", &tmp, &e))
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(SuperbError::io("write", path, &e));
    }
    Ok(())
}

/// `.<name>.<pid>-<n>.tmp` beside `path`, never the same twice in a process.
fn temp_path(path: &Path) -> std::path::PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(
        ".{name}.{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir()
            .join("superb-tests")
            .join(format!("atomic-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_write_creates_then_replaces_the_file_and_leaves_no_temporary() {
        let dir = scratch("replace");
        let file = dir.join("memory.json");
        write(&file, b"first").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"first");
        write(&file, b"second, and longer").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"second, and longer");
        write(&file, b"3").unwrap();
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"3",
            "no tail of the old file"
        );
        assert_eq!(names(&dir), ["memory.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_with_commits_on_ok_and_cleans_up_on_error() {
        let dir = scratch("with");
        let file = dir.join("mix.wav");
        write_with(&file, |tmp| {
            std::fs::write(tmp, b"whole").map_err(|e| SuperbError::io("write", tmp, &e))
        })
        .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"whole");
        let failed = write_with(&file, |tmp| {
            std::fs::write(tmp, b"half").unwrap();
            Err(SuperbError::Cancelled)
        });
        assert_eq!(failed, Err(SuperbError::Cancelled));
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"whole",
            "the old file stays"
        );
        assert_eq!(names(&dir), ["mix.wav"], "no temporary left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_leaves_the_old_file_and_no_temporary() {
        let dir = scratch("fail");
        let file = dir.join("memory.json");
        write(&file, b"good").unwrap();
        // A folder where the file should go: the rename cannot replace it.
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(blocked.join("inside")).unwrap();
        assert!(write(&blocked, b"new").is_err());
        assert!(blocked.is_dir(), "the target is untouched");
        // No folder to write into: nothing is left behind either.
        assert!(write(&dir.join("missing").join("x.json"), b"new").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"good");
        assert_eq!(names(&dir), ["blocked", "memory.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
