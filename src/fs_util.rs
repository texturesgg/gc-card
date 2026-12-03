//! Crash-safe atomic file writing with PID and atomic-counter temp siblings.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{CardError, CardResult};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(not(target_arch = "wasm32"))]
fn current_pid() -> u32 {
    std::process::id()
}

#[cfg(target_arch = "wasm32")]
fn current_pid() -> u32 {
    0
}

fn temp_sibling_path(target: &Path) -> CardResult<PathBuf> {
    let file_name = target
        .file_name()
        .ok_or_else(|| CardError::io("target path has no file name"))?;
    let pid = current_pid();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);

    let mut tmp_name = OsString::with_capacity(file_name.len() + 32);
    tmp_name.push(file_name);
    tmp_name.push(format!(".{pid}.{seq}.tmp"));

    Ok(match target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    })
}

/// Writes `data` to a PID/counter-scoped temporary sibling file in the same
/// directory as `path`, flushes and closes it, and atomically renames it into
/// place.
///
/// Safe on Linux, macOS, and Windows with arbitrary Unicode paths (no fixed
/// path-length buffer). Cleans up the temporary sibling if writing or renaming
/// fails.
pub fn write_file_atomic(path: &Path, data: &[u8]) -> CardResult<()> {
    let tmp_path = temp_sibling_path(path)?;

    let write_res = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp_path)?;
        file.write_all(data)?;
        file.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(CardError::io(format!("failed writing {}: {err}", tmp_path.display())));
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(CardError::io(format!(
            "failed renaming {} -> {}: {err}",
            tmp_path.display(),
            path.display()
        )));
    }

    Ok(())
}
