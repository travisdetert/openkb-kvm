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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_starts_at_zero() {
        let p = TransferProgress::new("t1".into(), "file.txt".into(), 1000);
        assert_eq!(p.bytes_transferred, 0);
        assert_eq!(p.bytes_total, 1000);
    }

    #[test]
    fn update_accumulates() {
        let mut p = TransferProgress::new("t1".into(), "file.txt".into(), 1000);
        p.update(100);
        p.update(200);
        assert_eq!(p.bytes_transferred, 300);
    }

    #[test]
    fn percent_calculates_correctly() {
        let mut p = TransferProgress::new("t1".into(), "file.txt".into(), 200);
        p.update(100);
        assert!((p.percent() - 50.0).abs() < f64::EPSILON);
    }

    #[test]
    fn percent_zero_total_returns_100() {
        let p = TransferProgress::new("t1".into(), "file.txt".into(), 0);
        assert!((p.percent() - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn is_complete_boundary() {
        let mut p = TransferProgress::new("t1".into(), "file.txt".into(), 100);
        p.update(99);
        assert!(!p.is_complete());
        p.update(1);
        assert!(p.is_complete());
    }

    #[test]
    fn is_complete_over() {
        let mut p = TransferProgress::new("t1".into(), "file.txt".into(), 100);
        p.update(200);
        assert!(p.is_complete());
    }
}
