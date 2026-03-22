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

impl FileReceiver {
    pub async fn new(
        download_dir: &std::path::Path,
        filename: &str,
        expected_size: u64,
        expected_hash: String,
    ) -> Result<Self> {
        let path = download_dir.join(filename);
        let file = File::create(&path).await?;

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
        self.file.write_all(data).await?;
        self.hasher.update(data);
        self.bytes_written += data.len() as u64;
        Ok(())
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    pub async fn finalize(mut self) -> Result<PathBuf> {
        self.file.flush().await?;
        let hash = format!("{:x}", self.hasher.finalize());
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
