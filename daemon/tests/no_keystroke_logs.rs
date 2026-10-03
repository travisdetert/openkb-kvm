//! Keystrokes never reach a log by default (docs/security/pre-production-plan.md,
//! M13). Every log line that carries a key must use the `openkb_keys` target,
//! which no default or crate-level filter enables.

use std::path::Path;

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn key_bearing_log_lines_use_the_keys_target() {
    let mut files = Vec::new();
    rust_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let log = ["trace!(", "debug!(", "info!(", "warn!(", "error!("];
    let key = ["keycode", "modifiers", "media key", "KeyDown", "KeyUp"];
    let mut offenders = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in text.lines().enumerate() {
            let is_log = log.iter().any(|m| line.contains(m));
            let mentions_key = key.iter().any(|k| line.contains(k)) && line.contains('{');
            if is_log && mentions_key && !line.contains("target: \"openkb_keys\"") {
                offenders.push(format!("{}:{}: {}", file.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(offenders.is_empty(), "log lines that may record keystrokes:\n{}", offenders.join("\n"));
}

#[test]
fn the_default_filter_is_info() {
    let main = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).unwrap();
    assert!(main.contains(r#".unwrap_or_else(|_| "info".into())"#), "the daemon's default log filter must be info");
    assert!(!main.contains("openkb_kvm_daemon=debug,info"), "the old debug default is back");
}
