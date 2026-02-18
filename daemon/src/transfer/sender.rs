use anyhow::Result;
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::fs::File;
use tokio::io::AsyncReadExt;
use tracing::info;

const CHUNK_SIZE: usize = 64 * 1024; // 64KB

/// Prepares a file for transfer by computing its SHA-256 hash.
pub async fn prepare_file(path: &Path) -> Result<(String, u64, String)> {
    let metadata = tokio::fs::metadata(path).await?;
    let size = metadata.len();
    let filename = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    let mut file = File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK_SIZE];

    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    let hash = format!("{:x}", hasher.finalize());
    info!("Prepared file {} ({} bytes, sha256={})", filename, size, hash);

    Ok((filename, size, hash))
}

/// Reads chunks from a file for streaming transfer.
pub struct FileChunkReader {
    file: File,
    buf: Vec<u8>,
    offset: u64,
}

impl FileChunkReader {
    pub async fn new(path: &Path) -> Result<Self> {
        let file = File::open(path).await?;
        Ok(Self {
            file,
            buf: vec![0u8; CHUNK_SIZE],
            offset: 0,
        })
    }

    /// Read the next chunk. Returns None when done.
    pub async fn next_chunk(&mut self) -> Result<Option<(u64, Vec<u8>)>> {
        let n = self.file.read(&mut self.buf).await?;
        if n == 0 {
            return Ok(None);
        }
        let offset = self.offset;
        self.offset += n as u64;
        Ok(Some((offset, self.buf[..n].to_vec())))
    }
}
