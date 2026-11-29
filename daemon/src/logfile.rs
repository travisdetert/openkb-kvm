//! A log file that rotates by size while the daemon runs (`--log-file`).
//!
//! The app normally owns the log: it pipes the daemon's output through its own
//! rotating tee. A daemon started without the app — by launchd on a Mac too old
//! for the app (ADR 0058) — writes the same file itself, bounded the same way
//! (harness ADR-0009): past `MAX_BYTES` the file becomes `<path>.1`, replacing
//! the previous generation, and a fresh file starts. Rotating only at startup
//! would bound nothing for a daemon that runs for weeks.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Same bound as the app's tee (`ui/src/main/rotating-log.ts`).
pub const MAX_BYTES: u64 = 5 * 1024 * 1024;

pub struct RotatingFile {
    path: PathBuf,
    file: File,
    written: u64,
    max: u64,
}

impl RotatingFile {
    pub fn open(path: &Path, max: u64) -> io::Result<Self> {
        let file = open_private(path)?;
        let written = file.metadata()?.len();
        Ok(Self { path: path.to_path_buf(), file, written, max })
    }

    fn rotate(&mut self) -> io::Result<()> {
        let mut old = self.path.clone().into_os_string();
        old.push(".1");
        std::fs::rename(&self.path, &old)?;
        self.file = open_private(&self.path)?;
        self.written = 0;
        Ok(())
    }
}

/// Owner-only: the log names peers, addresses and clipboard sizes.
fn open_private(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path)
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // Rotate between lines, never inside one: tracing hands over one
        // formatted event per write.
        if self.written > 0 && self.written + buf.len() as u64 > self.max {
            // A failed rotation keeps logging into the current file rather
            // than losing lines.
            let _ = self.rotate();
        }
        let n = self.file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_past_the_bound_and_keeps_one_generation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.log");
        let mut f = RotatingFile::open(&path, 10).unwrap();
        f.write_all(b"aaaaaaaa\n").unwrap(); // 9 bytes
        f.write_all(b"bbbbbbbb\n").unwrap(); // would pass 10: rotates first
        f.write_all(b"cccccccc\n").unwrap(); // rotates again; "a" is gone
        let old = std::fs::read_to_string(dir.path().join("d.log.1")).unwrap();
        let cur = std::fs::read_to_string(&path).unwrap();
        assert_eq!(old, "bbbbbbbb\n");
        assert_eq!(cur, "cccccccc\n");
    }

    #[test]
    fn continues_an_existing_file_and_counts_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.log");
        std::fs::write(&path, b"12345678\n").unwrap();
        let mut f = RotatingFile::open(&path, 10).unwrap();
        f.write_all(b"x\n").unwrap();
        assert!(dir.path().join("d.log.1").exists());
    }

    #[cfg(unix)]
    #[test]
    fn is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.log");
        RotatingFile::open(&path, 10).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
