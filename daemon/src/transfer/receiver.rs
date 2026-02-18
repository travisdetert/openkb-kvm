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

    pub async fn finalize(self) -> Result<PathBuf> {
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
