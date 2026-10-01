use anyhow::{bail, Result};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::fs::File;
use tokio::io::AsyncWriteExt;
use tracing::info;

/// Receives file chunks and writes them to disk.
pub struct FileReceiver {
    file: File,
    path: PathBuf,
    expected_size: u64,
    expected_hash: String,
    hasher: Sha256,
    bytes_written: u64,
}

/// Largest file a peer may send. Anything bigger is refused up front.
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// The peer's filename reduced to a plain name inside the download folder,
/// or `None` if nothing safe is left.
///
/// The name comes from the network. Joined as-is, `../../.zshrc` or an
/// absolute path wrote anywhere in the user's account (and `join` with an
/// absolute path replaces the folder entirely) — a peer could overwrite a
/// shell startup file and run code as the user. Only the last path component
/// survives, either separator counts, and `.`/`..`/empty/control characters
/// are refused.
pub fn safe_file_name(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    if last.is_empty() || last == "." || last == ".." || last.len() > 255 {
        return None;
    }
    if last.chars().any(|c| c.is_control() || c == ':') {
        return None;
    }
    Some(last.to_string())
}

/// Open a new file for `name` in `dir` without ever replacing one: `a.txt`,
/// then `a (1).txt`, `a (2).txt`, …
async fn create_unique(dir: &std::path::Path, name: &str) -> Result<(File, PathBuf)> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 0..1000 {
        let candidate = if n == 0 { name.to_string() } else { format!("{} ({}){}", stem, n, ext) };
        let path = dir.join(&candidate);
        match tokio::fs::OpenOptions::new().write(true).create_new(true).open(&path).await {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    bail!("No free name for {} in {}", name, dir.display())
}

impl FileReceiver {
    pub async fn new(
        download_dir: &std::path::Path,
        filename: &str,
        expected_size: u64,
        expected_hash: String,
    ) -> Result<Self> {
        let Some(name) = safe_file_name(filename) else {
            bail!("Refusing unsafe file name {:?}", filename);
        };
        if expected_size > MAX_FILE_BYTES {
            bail!("Refusing {} byte file (limit {})", expected_size, MAX_FILE_BYTES);
        }
        let (file, path) = create_unique(download_dir, &name).await?;

        Ok(Self {
            file,
            path,
            expected_size,
            expected_hash,
            hasher: Sha256::new(),
            bytes_written: 0,
        })
    }

    pub async fn write_chunk(&mut self, data: &[u8]) -> Result<()> {
        // Never write past the size the sender declared (and was accepted for).
        if self.bytes_written + data.len() as u64 > self.expected_size {
            bail!(
                "Peer sent more than the declared {} bytes for {}",
                self.expected_size,
                self.path.display()
            );
        }
        self.file.write_all(data).await?;
        self.hasher.update(data);
        self.bytes_written += data.len() as u64;
        Ok(())
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Delete the partial file of a transfer that did not complete.
    pub async fn discard(self) {
        drop(self.file);
        let _ = tokio::fs::remove_file(&self.path).await;
    }

    pub async fn finalize(mut self) -> Result<PathBuf> {
        self.file.flush().await?;
        let ok_size = self.bytes_written == self.expected_size;
        let hash = format!("{:x}", self.hasher.clone().finalize());
        if hash != self.expected_hash || !ok_size {
            // A failed file must not be left looking complete.
            let _ = tokio::fs::remove_file(&self.path).await;
        }
        if hash != self.expected_hash {
            bail!(
                "Hash mismatch: expected {}, got {}",
                self.expected_hash,
                hash
            );
        }
        if self.bytes_written != self.expected_size {
            bail!(
                "Size mismatch: expected {}, got {}",
                self.expected_size,
                self.bytes_written
            );
        }
        info!("File received: {} ({} bytes)", self.path.display(), self.bytes_written);
        Ok(self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha256_hex(data: &[u8]) -> String {
        format!("{:x}", Sha256::digest(data))
    }

    #[test]
    fn peer_file_names_cannot_leave_the_download_folder() {
        assert_eq!(safe_file_name("report.pdf").as_deref(), Some("report.pdf"));
        assert_eq!(safe_file_name("../../.zshrc").as_deref(), Some(".zshrc"));
        assert_eq!(safe_file_name("/Users/someone/.zshrc").as_deref(), Some(".zshrc"));
        assert_eq!(safe_file_name("..\\..\\evil.bat").as_deref(), Some("evil.bat"));
        assert_eq!(safe_file_name("C:\\Windows\\x.dll").as_deref(), Some("x.dll"));
        for bad in ["", ".", "..", "dir/", "a\u{0}b", "line\nbreak", "c:stream"] {
            assert_eq!(safe_file_name(bad), None, "{bad:?}");
        }
    }

    #[tokio::test]
    async fn an_existing_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        tokio::fs::write(dir.path().join("a.txt"), b"keep me").await.unwrap();
        let r = FileReceiver::new(dir.path(), "../a.txt", 1, sha256_hex(b"x")).await.unwrap();
        assert_eq!(r.path, dir.path().join("a (1).txt"));
        assert_eq!(tokio::fs::read(dir.path().join("a.txt")).await.unwrap(), b"keep me");
    }

    #[tokio::test]
    async fn more_than_the_declared_size_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = FileReceiver::new(dir.path(), "f.bin", 4, sha256_hex(b"abcd")).await.unwrap();
        r.write_chunk(b"abcd").await.unwrap();
        assert!(r.write_chunk(b"e").await.is_err());
    }

    #[tokio::test]
    async fn oversized_offers_and_unsafe_names_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(FileReceiver::new(dir.path(), "big", MAX_FILE_BYTES + 1, String::new()).await.is_err());
        assert!(FileReceiver::new(dir.path(), "..", 1, String::new()).await.is_err());
    }

    #[tokio::test]
    async fn a_transfer_cut_off_midway_leaves_no_file() {
        // What a peer disconnecting mid-transfer does (cancel_transfers_with).
        let dir = tempfile::tempdir().unwrap();
        let mut r = FileReceiver::new(dir.path(), "half.bin", 8, sha256_hex(b"abcdefgh")).await.unwrap();
        r.write_chunk(b"abcd").await.unwrap();
        let path = r.path.clone();
        assert!(path.exists());
        r.discard().await;
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn a_failed_transfer_leaves_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = FileReceiver::new(dir.path(), "f.bin", 4, sha256_hex(b"abcd")).await.unwrap();
        r.write_chunk(b"abzz").await.unwrap();
        assert!(r.finalize().await.is_err());
        assert!(!dir.path().join("f.bin").exists());
    }

    #[tokio::test]
    async fn test_receiver_write_and_finalize() {
        let dir = tempfile::tempdir().unwrap();
        let data = b"hello world";
        let hash = sha256_hex(data);

        let mut receiver =
            FileReceiver::new(dir.path(), "test.txt", data.len() as u64, hash).await.unwrap();
        receiver.write_chunk(data).await.unwrap();
        assert_eq!(receiver.bytes_written(), data.len() as u64);

        let path = receiver.finalize().await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello world");
    }

    #[tokio::test]
    async fn test_receiver_multiple_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let full_data = b"chunk1chunk2chunk3";
        let hash = sha256_hex(full_data);

        let mut receiver =
            FileReceiver::new(dir.path(), "multi.bin", full_data.len() as u64, hash).await.unwrap();
        receiver.write_chunk(b"chunk1").await.unwrap();
        receiver.write_chunk(b"chunk2").await.unwrap();
        receiver.write_chunk(b"chunk3").await.unwrap();
        assert_eq!(receiver.bytes_written(), 18);

        let path = receiver.finalize().await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), full_data);
    }

    #[tokio::test]
    async fn test_receiver_hash_mismatch_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mut receiver =
            FileReceiver::new(dir.path(), "bad.txt", 5, "wrong_hash".to_string()).await.unwrap();
        receiver.write_chunk(b"hello").await.unwrap();

        let result = receiver.finalize().await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Hash mismatch"));
    }

    #[tokio::test]
    async fn test_receiver_size_mismatch_fails() {
        let dir = tempfile::tempdir().unwrap();
        let data = b"hello";
        let hash = sha256_hex(data);

        // Declare expected size as 100 but only write 5 bytes
        let mut receiver =
            FileReceiver::new(dir.path(), "short.txt", 100, hash).await.unwrap();
        receiver.write_chunk(data).await.unwrap();

        let result = receiver.finalize().await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Size mismatch"));
    }

    #[tokio::test]
    async fn test_receiver_empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let hash = sha256_hex(b"");

        let receiver =
            FileReceiver::new(dir.path(), "empty.txt", 0, hash).await.unwrap();
        assert_eq!(receiver.bytes_written(), 0);

        let path = receiver.finalize().await.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"");
    }

    #[tokio::test]
    async fn test_receiver_bytes_written_tracking() {
        let dir = tempfile::tempdir().unwrap();
        let mut receiver =
            FileReceiver::new(dir.path(), "track.txt", 100, "ignored".to_string()).await.unwrap();

        assert_eq!(receiver.bytes_written(), 0);
        receiver.write_chunk(b"12345").await.unwrap();
        assert_eq!(receiver.bytes_written(), 5);
        receiver.write_chunk(b"67890").await.unwrap();
        assert_eq!(receiver.bytes_written(), 10);
    }
}
