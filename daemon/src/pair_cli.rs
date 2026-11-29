//! `openkb-kvm-daemon pair`: answer pairing requests from a terminal.
//!
//! A machine running the daemon without its window (ADR 0058) has nowhere to
//! show the pairing dialog. This is that dialog, in a terminal: it connects to
//! the running daemon's control socket with the token the daemon left for tools
//! (ADR 0025) and, for each machine asking to pair, has the person **type the
//! six-digit code that machine shows on its own screen**. Only a code equal to
//! the one this daemon derived accepts, sent as the same `AcceptPeer` the app's
//! dialog sends.
//!
//! Typed, not y/n: this terminal never shows the code at all. The other
//! machine chooses its own name, and a name carrying terminal control codes can
//! rewrite what is already on screen. With y/n, an attacker in the middle could
//! paint a matching code into this terminal (auth review, 2026-11-28). Typing
//! the other screen's code makes anything printed here irrelevant to the match.
//! Names are still stripped of control and invisible formatting characters
//! before printing.
//!
//! The daemon accepts only an answer to a pairing question it asked about that
//! key (`accept_answers_open_question`) and only for the key the live
//! connection proved (`accept_matches_live`).
//!
//! The "needs a terminal" check guards against accidents, such as a piped
//! answer, not against a determined program running as this user.

use std::collections::HashSet;
use std::io::{BufRead, IsTerminal, Write};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use crate::ipc::auth::{token_file_path, IpcToken};

/// A peer-supplied string, safe to print: no control characters (escape
/// sequences, carriage returns) and no invisible bidi or formatting characters,
/// at most 64 characters.
pub fn printable(s: &str) -> String {
    let invisible = |c: char| {
        matches!(c,
            '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
    };
    let out: String = s.chars().filter(|&c| !c.is_control() && !invisible(c)).take(64).collect();
    if out.is_empty() { "(unnamed machine)".into() } else { out }
}

/// The daemon's codes are "ddd ddd". Anything else is not a pairing code.
pub fn valid_code(code: &str) -> bool {
    let b = code.as_bytes();
    b.len() == 7 && b[3] == b' ' && b.iter().enumerate().all(|(i, c)| i == 3 || c.is_ascii_digit())
}

#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// The typed code equals ours.
    Match,
    /// Six digits that are not ours.
    Mismatch,
    /// `n`/`no`.
    Reject,
    /// Enter: leave the request open.
    Skip,
    /// Not six digits, and not a word we know: ask again.
    Unclear,
}

/// What a typed line means for the code `ours` ("ddd ddd"). Spaces and dashes
/// in the typed code are ignored.
pub fn judge(line: &str, ours: &str) -> Answer {
    let t = line.trim().to_ascii_lowercase();
    match t.as_str() {
        "" => return Answer::Skip,
        "n" | "no" => return Answer::Reject,
        _ => {}
    }
    let typed: String = t.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if typed.len() != 6 || !typed.bytes().all(|b| b.is_ascii_digit()) {
        return Answer::Unclear;
    }
    let ours: String = ours.chars().filter(char::is_ascii_digit).collect();
    if typed == ours { Answer::Match } else { Answer::Mismatch }
}

/// A pairing request from the daemon's event stream, if this line is one.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub machine_id: String,
    pub hostname: String,
    pub fingerprint: String,
    pub code: String,
    pub key_changed: bool,
}

pub fn parse_request(line: &str) -> Option<Request> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "PeerAuthRequest" {
        return None;
    }
    let p = v.get("payload")?;
    let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let req = Request {
        machine_id: s("machine_id"),
        hostname: s("hostname"),
        fingerprint: s("fingerprint"),
        code: s("pairing_code"),
        key_changed: p.get("key_changed").and_then(Value::as_bool).unwrap_or(false),
    };
    // No valid code, no question: the code is the whole point of asking.
    (!req.machine_id.is_empty() && !req.fingerprint.is_empty() && valid_code(&req.code)).then_some(req)
}

pub fn accept_line(r: &Request) -> String {
    json!({"type": "AcceptPeer", "payload": {"machine_id": r.machine_id, "fingerprint": r.fingerprint}}).to_string()
}

pub fn reject_line(r: &Request) -> String {
    json!({"type": "RejectPeer", "payload": {"machine_id": r.machine_id}}).to_string()
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

async fn connect(endpoint: &str) -> Result<Box<dyn Stream>> {
    #[cfg(unix)]
    {
        let s = tokio::net::UnixStream::connect(endpoint)
            .await
            .with_context(|| format!("connecting to the daemon at {endpoint}. Is it running?"))?;
        Ok(Box::new(s))
    }
    #[cfg(windows)]
    {
        let s = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(endpoint)
            .with_context(|| format!("connecting to the daemon at {endpoint}. Is it running?"))?;
        Ok(Box::new(s))
    }
}

/// One blocking line from the terminal, off the async runtime.
async fn ask(prompt: String) -> Result<String> {
    tokio::task::spawn_blocking(move || -> Result<String> {
        print!("{prompt}");
        std::io::stdout().flush()?;
        let mut line = String::new();
        if std::io::stdin().lock().read_line(&mut line)? == 0 {
            bail!("end of input");
        }
        Ok(line)
    })
    .await?
}

pub async fn run(socket: &str) -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("pair needs a terminal: a person has to read the code off the other machine (over SSH, use ssh -t)");
    }
    let token_path = token_file_path();
    let token = std::fs::read_to_string(&token_path).with_context(|| {
        format!("reading {}. This works with a daemon started without the app.", token_path.display())
    })?;
    let token = IpcToken::parse(token.trim())?;

    let stream = connect(socket).await?;
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();
    let auth = json!({"type": "Authenticate", "payload": {"token": token.as_str()}}).to_string();
    writer.write_all(format!("{auth}\n{}\n", json!({"type": "GetStatus"})).as_bytes()).await?;

    // The daemon answers GetStatus only after accepting the token; a stale
    // token gets the connection closed instead.
    let mut authenticated = false;
    // Asked once per question: the daemon repeats an open one on every status,
    // and a reconnect brings a new code (a new question).
    let mut asked: HashSet<(String, String, String)> = HashSet::new();
    while let Some(line) = lines.next_line().await? {
        if !authenticated {
            if serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("type")?.as_str().map(|t| t == "Status")) == Some(true) {
                authenticated = true;
                println!("Connected. Waiting for machines asking to pair; each one shows a");
                println!("six-digit code on its own screen. Press Ctrl-C to stop.");
            }
            continue;
        }
        let Some(req) = parse_request(&line) else { continue };
        let key = (req.machine_id.clone(), req.fingerprint.clone(), req.code.clone());
        if !asked.insert(key.clone()) {
            continue;
        }
        let name = printable(&req.hostname);
        println!();
        if req.key_changed {
            println!("!! {name} presented a DIFFERENT key from the one paired before.");
            println!("!! Accept only if you know why (a reinstall, a new machine with the same name).");
        }
        println!("{name} ({}) asks to pair.", printable(&req.machine_id));
        let answer = loop {
            let line = ask(format!("Type the code {name} shows, n to reject, or Enter to skip: ")).await?;
            match judge(&line, &req.code) {
                Answer::Unclear => println!("    Type the six digits from the other screen."),
                other => break other,
            }
        };
        match answer {
            Answer::Match => {
                writer.write_all(format!("{}\n", accept_line(&req)).as_bytes()).await?;
                println!("    Codes match. Paired with {name}.");
            }
            Answer::Mismatch => {
                writer.write_all(format!("{}\n", reject_line(&req)).as_bytes()).await?;
                println!("    That is NOT this machine's code. Rejected {name}.");
                println!("    If it was a typo, it asks again when it reconnects.");
            }
            Answer::Reject => {
                writer.write_all(format!("{}\n", reject_line(&req)).as_bytes()).await?;
                println!("    Rejected {name}.");
            }
            Answer::Skip | Answer::Unclear => {
                asked.remove(&key);
                println!("    Left open.");
            }
        }
    }
    if !authenticated {
        bail!("the daemon refused the connection: {} does not match the running daemon (restart it, then try again)", token_path.display());
    }
    println!("The daemon closed the connection.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQ: &str = r#"{"type":"PeerAuthRequest","payload":{"machine_id":"m1","hostname":"framework","fingerprint":"AA:BB","pairing_code":"123 456","key_changed":false}}"#;

    #[test]
    fn only_the_matching_code_accepts() {
        assert_eq!(judge("123456\n", "123 456"), Answer::Match);
        assert_eq!(judge(" 123 456 ", "123 456"), Answer::Match);
        assert_eq!(judge("123-456", "123 456"), Answer::Match);
        assert_eq!(judge("123457", "123 456"), Answer::Mismatch);
        assert_eq!(judge("y", "123 456"), Answer::Unclear, "y/n no longer accepts");
        assert_eq!(judge("yes", "123 456"), Answer::Unclear);
        assert_eq!(judge("12345", "123 456"), Answer::Unclear);
        assert_eq!(judge("n", "123 456"), Answer::Reject);
        assert_eq!(judge("", "123 456"), Answer::Skip);
    }

    #[test]
    fn a_name_cannot_carry_terminal_control_codes() {
        // The review's attack: move up a line, clear it, write a fake code.
        let evil = "x\u{1b}[1A\r\u{1b}[2K    code here:  999 999\u{1b}[1B\r";
        let shown = printable(evil);
        assert!(!shown.chars().any(|c| c.is_control()), "{shown:?}");
        assert!(!printable("a\u{202E}b\u{2066}c\u{200B}d").chars().any(|c| ('\u{2000}'..='\u{2FFF}').contains(&c)));
        assert_eq!(printable("framework.openkb.cloud"), "framework.openkb.cloud");
        assert_eq!(printable("\u{1b}\u{7}"), "(unnamed machine)");
        assert_eq!(printable(&"a".repeat(200)).len(), 64);
    }

    #[test]
    fn reads_a_pairing_request() {
        let r = parse_request(REQ).expect("a request");
        assert_eq!(r.hostname, "framework");
        assert_eq!(r.code, "123 456");
        assert!(!r.key_changed);
    }

    #[test]
    fn ignores_other_events_and_requests_without_a_valid_code() {
        assert!(parse_request(r#"{"type":"Pong"}"#).is_none());
        assert!(parse_request("not json").is_none());
        assert!(parse_request(&REQ.replace("123 456", "")).is_none());
        assert!(parse_request(&REQ.replace("123 456", "12a 456")).is_none());
        assert!(parse_request(&REQ.replace("123 456", "123456")).is_none());
    }

    #[test]
    fn answers_match_the_daemons_requests() {
        use crate::ipc::protocol::UiRequest;
        let r = parse_request(REQ).unwrap();
        match serde_json::from_str::<UiRequest>(&accept_line(&r)).unwrap() {
            UiRequest::AcceptPeer { machine_id, fingerprint } => {
                assert_eq!((machine_id.as_str(), fingerprint.as_str()), ("m1", "AA:BB"));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            serde_json::from_str::<UiRequest>(&reject_line(&r)).unwrap(),
            UiRequest::RejectPeer { machine_id } if machine_id == "m1"
        ));
    }
}
