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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[tokio::test]
    async fn test_prepare_file_returns_filename_size_hash() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(b"hello world").unwrap();
        tmp.flush().unwrap();

        let (filename, size, hash) = prepare_file(tmp.path()).await.unwrap();
        assert!(!filename.is_empty());
        assert_eq!(size, 11);
        // SHA-256 of "hello world"
        assert_eq!(
            hash,
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }

    #[tokio::test]
    async fn test_prepare_file_empty() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let (_, size, hash) = prepare_file(tmp.path()).await.unwrap();
        assert_eq!(size, 0);
        // SHA-256 of empty input
        assert_eq!(
            hash,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[tokio::test]
    async fn test_chunk_reader_small_file() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(b"small content").unwrap();
        tmp.flush().unwrap();

        let mut reader = FileChunkReader::new(tmp.path()).await.unwrap();
        let chunk = reader.next_chunk().await.unwrap();
        assert!(chunk.is_some());
        let (offset, data) = chunk.unwrap();
        assert_eq!(offset, 0);
        assert_eq!(data, b"small content");

        // Second read should be None
        assert!(reader.next_chunk().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_chunk_reader_large_file_multiple_chunks() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        // Write more than CHUNK_SIZE (64KB) bytes
        let data = vec![0xABu8; CHUNK_SIZE + 100];
        tmp.write_all(&data).unwrap();
        tmp.flush().unwrap();

        let mut reader = FileChunkReader::new(tmp.path()).await.unwrap();

        let (offset1, chunk1) = reader.next_chunk().await.unwrap().unwrap();
        assert_eq!(offset1, 0);
        assert_eq!(chunk1.len(), CHUNK_SIZE);

        let (offset2, chunk2) = reader.next_chunk().await.unwrap().unwrap();
        assert_eq!(offset2, CHUNK_SIZE as u64);
        assert_eq!(chunk2.len(), 100);

        assert!(reader.next_chunk().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_chunk_reader_empty_file() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let mut reader = FileChunkReader::new(tmp.path()).await.unwrap();
        assert!(reader.next_chunk().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn test_prepare_file_nonexistent_errors() {
        let result = prepare_file(Path::new("/tmp/nonexistent-openkb-test-file")).await;
        assert!(result.is_err());
    }
}
