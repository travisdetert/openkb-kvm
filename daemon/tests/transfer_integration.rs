use std::io::Write;
use tempfile::{tempdir, NamedTempFile};

use openkb_kvm_daemon::transfer::receiver::FileReceiver;
use openkb_kvm_daemon::transfer::sender::{prepare_file, FileChunkReader};

/// Full sender→receiver roundtrip: prepare file, read chunks, write chunks, finalize.
#[tokio::test]
async fn test_sender_receiver_roundtrip() {
    // Create a source file with known content
    let mut src = NamedTempFile::new().unwrap();
    let content = b"Hello from OpenKB-KVM file transfer!";
    src.write_all(content).unwrap();
    src.flush().unwrap();

    // Sender: prepare and get metadata
    let (filename, size, hash) = prepare_file(src.path()).await.unwrap();
    assert_eq!(size, content.len() as u64);

    // Receiver: create in a download directory
    let download_dir = tempdir().unwrap();
    let mut receiver =
        FileReceiver::new(download_dir.path(), &filename, size, hash).await.unwrap();

    // Sender: stream chunks
    let mut reader = FileChunkReader::new(src.path()).await.unwrap();
    while let Some((_offset, chunk_data)) = reader.next_chunk().await.unwrap() {
        receiver.write_chunk(&chunk_data).await.unwrap();
    }

    // Receiver: finalize and verify
    let received_path = receiver.finalize().await.unwrap();
    let received_content = std::fs::read(&received_path).unwrap();
    assert_eq!(received_content, content);
}

/// Roundtrip with a larger file that spans multiple 64KB chunks.
#[tokio::test]
async fn test_sender_receiver_large_file_roundtrip() {
    let mut src = NamedTempFile::new().unwrap();
    // 150KB file — should produce 3 chunks (64KB + 64KB + 22KB)
    let content: Vec<u8> = (0..150_000).map(|i| (i % 256) as u8).collect();
    src.write_all(&content).unwrap();
    src.flush().unwrap();

    let (filename, size, hash) = prepare_file(src.path()).await.unwrap();
    assert_eq!(size, 150_000);

    let download_dir = tempdir().unwrap();
    let mut receiver =
        FileReceiver::new(download_dir.path(), &filename, size, hash).await.unwrap();

    let mut reader = FileChunkReader::new(src.path()).await.unwrap();
    let mut chunk_count = 0;
    while let Some((_offset, chunk_data)) = reader.next_chunk().await.unwrap() {
        receiver.write_chunk(&chunk_data).await.unwrap();
        chunk_count += 1;
    }

    assert!(chunk_count >= 3, "Expected at least 3 chunks for 150KB file");

    let received_path = receiver.finalize().await.unwrap();
    let received_content = std::fs::read(&received_path).unwrap();
    assert_eq!(received_content, content);
}

/// Verify that corrupted data is detected on finalize.
#[tokio::test]
async fn test_sender_receiver_corruption_detected() {
    let mut src = NamedTempFile::new().unwrap();
    src.write_all(b"original content").unwrap();
    src.flush().unwrap();

    let (filename, size, hash) = prepare_file(src.path()).await.unwrap();

    let download_dir = tempdir().unwrap();
    let mut receiver =
        FileReceiver::new(download_dir.path(), &filename, size, hash).await.unwrap();

    // Corrupted data of exactly the declared length (16 bytes): only the hash
    // can catch it. (A longer write is now refused at write_chunk.)
    receiver.write_chunk(b"corrupted conten").await.unwrap();

    // Finalize should fail with a hash mismatch
    let result = receiver.finalize().await;
    assert!(result.is_err());
}

/// Empty file roundtrip.
#[tokio::test]
async fn test_sender_receiver_empty_file() {
    let src = NamedTempFile::new().unwrap();

    let (filename, size, hash) = prepare_file(src.path()).await.unwrap();
    assert_eq!(size, 0);

    let download_dir = tempdir().unwrap();
    let receiver =
        FileReceiver::new(download_dir.path(), &filename, size, hash).await.unwrap();

    // No chunks to write for empty file
    let received_path = receiver.finalize().await.unwrap();
    let received_content = std::fs::read(&received_path).unwrap();
    assert!(received_content.is_empty());
}
