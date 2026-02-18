/// Tracks file transfer progress.
#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub transfer_id: String,
    pub filename: String,
    pub bytes_transferred: u64,
    pub bytes_total: u64,
}

impl TransferProgress {
    pub fn new(transfer_id: String, filename: String, bytes_total: u64) -> Self {
        Self {
            transfer_id,
            filename,
            bytes_transferred: 0,
            bytes_total,
        }
    }

    pub fn update(&mut self, bytes: u64) {
        self.bytes_transferred += bytes;
    }

    pub fn percent(&self) -> f64 {
        if self.bytes_total == 0 {
            return 100.0;
        }
        (self.bytes_transferred as f64 / self.bytes_total as f64) * 100.0
    }

    pub fn is_complete(&self) -> bool {
        self.bytes_transferred >= self.bytes_total
    }
}
