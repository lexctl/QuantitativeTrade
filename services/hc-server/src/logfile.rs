//! Sends the server's output to a log file when the admin app starts it.

use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

/// A log larger than this is moved aside when the server starts again.
const LIMIT: u64 = 1 << 20;

/// Appends this process's stdout and stderr to `path`, first moving a log
/// that grew past [`LIMIT`] to `<path>.1`.
pub fn redirect(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    rotate(path)?;
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    keep_open(file);
    Ok(())
}

/// Points the standard streams at `file`, which stays open for the life of
/// the process: closing it would leave them writing to a dead handle.
fn keep_open(file: File) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Console::{
            STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
        };
        // Rust's streams take their handle on first use, so this must happen
        // before anything is printed.
        let handle = file.as_raw_handle();
        unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, handle);
            SetStdHandle(STD_ERROR_HANDLE, handle);
        }
    }
    std::mem::forget(file);
}

fn rotate(path: &Path) -> io::Result<()> {
    let size = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    if size > LIMIT {
        let _ = fs::rename(path, rotated(path));
    }
    Ok(())
}

fn rotated(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".1");
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_log_is_moved_aside() {
        let dir = std::env::temp_dir().join(format!("hc-server-logfile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("logs").join("server.log");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![b'x'; LIMIT as usize + 1]).unwrap();
        fs::write(rotated(&path), "older").unwrap();
        rotate(&path).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::metadata(rotated(&path)).unwrap().len(), LIMIT + 1);
        // A small log stays where it is.
        fs::write(&path, "small").unwrap();
        rotate(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "small");
        fs::remove_dir_all(dir).unwrap();
    }
}
