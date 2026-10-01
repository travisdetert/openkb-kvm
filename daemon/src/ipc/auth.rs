//! The control socket's shared secret (ADR 0025).
//!
//! Launched by the app, the daemon reads a per-launch token from its stdin —
//! never an argument, an environment variable or a file, all of which another
//! program running as the same user can read. Every IPC connection must present
//! it first. Started by hand (development), the daemon makes its own and writes
//! it to `<config dir>/ipc-token` (0600) for tools.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use ring::rand::{SecureRandom, SystemRandom};

const TOKEN_BYTES: usize = 32;

#[derive(Clone)]
pub struct IpcToken(String);

impl std::fmt::Debug for IpcToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IpcToken(…)") // never log the secret
    }
}

impl IpcToken {
    pub fn generate() -> Result<Self> {
        let mut bytes = [0u8; TOKEN_BYTES];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| anyhow::anyhow!("system random number generator failed"))?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    /// Read the token the app wrote to our stdin: one line of hex.
    pub fn from_reader(reader: impl BufRead) -> Result<Self> {
        let mut line = String::new();
        reader
            .take(TOKEN_BYTES as u64 * 2 + 2)
            .read_line(&mut line)
            .context("reading the IPC token from stdin")?;
        Self::parse(line.trim())
    }

    pub fn parse(text: &str) -> Result<Self> {
        if text.len() != TOKEN_BYTES * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("the IPC token must be {} hex characters", TOKEN_BYTES * 2);
        }
        Ok(Self(text.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Constant-time: how much of a guess matched must not show in timing.
    pub fn matches(&self, candidate: &str) -> bool {
        let (a, b) = (self.0.as_bytes(), candidate.as_bytes());
        if a.len() != b.len() {
            return false;
        }
        a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }

    /// For a daemon started by hand: leave the token where tools can read it,
    /// private to the user.
    pub fn write_file(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        let _ = std::fs::remove_file(path);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).with_context(|| format!("creating {}", path.display()))?;
        file.write_all(self.0.as_bytes())?;
        Ok(())
    }
}

pub fn token_file_path() -> PathBuf {
    crate::config::config_dir().join("ipc-token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tokens_are_64_hex_and_distinct() {
        let a = IpcToken::generate().unwrap();
        let b = IpcToken::generate().unwrap();
        assert_eq!(a.as_str().len(), 64);
        assert!(IpcToken::parse(a.as_str()).is_ok());
        assert_ne!(a.as_str(), b.as_str());
    }

    #[test]
    fn matches_only_the_exact_token() {
        let t = IpcToken::generate().unwrap();
        assert!(t.matches(t.as_str()));
        assert!(!t.matches(""));
        assert!(!t.matches(&t.as_str()[..63]));
        let mut wrong = t.as_str().to_string();
        wrong.replace_range(0..1, if wrong.starts_with('0') { "1" } else { "0" });
        assert!(!t.matches(&wrong));
    }

    #[test]
    fn reads_one_line_from_stdin() {
        let t = IpcToken::generate().unwrap();
        let input = format!("{}\nmore input that is not ours\n", t.as_str());
        assert!(IpcToken::from_reader(input.as_bytes()).unwrap().matches(t.as_str()));
        assert!(IpcToken::from_reader("not-a-token\n".as_bytes()).is_err());
        assert!(IpcToken::from_reader("".as_bytes()).is_err());
    }

    #[test]
    fn debug_output_never_shows_the_token() {
        let t = IpcToken::generate().unwrap();
        assert!(!format!("{t:?}").contains(t.as_str()));
    }

    #[cfg(unix)]
    #[test]
    fn token_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("okb-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ipc-token");
        let t = IpcToken::generate().unwrap();
        t.write_file(&path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), t.as_str());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
