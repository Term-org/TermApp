//! Downloads and signatures.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ring::digest::{Context, SHA256};
use termcore::is_tty;

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(60))
        .user_agent("tn/2.0 (Term package manager)")
        .build()
}

fn describe(url: &str, error: ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => format!("{} answered with HTTP {}", url, code),
        ureq::Error::Transport(t) => format!("could not reach {}: {}", url, t),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let t = text.trim();
    if t.len() % 2 != 0 || !t.is_ascii() {
        return None;
    }
    (0..t.len()).step_by(2).map(|i| u8::from_str_radix(&t[i..i + 2], 16).ok()).collect()
}

pub fn human(n: u64) -> String {
    if n >= 1 << 20 {
        format!("{:.1} MiB", n as f64 / 1_048_576.0)
    } else if n >= 1024 {
        format!("{} KiB", n / 1024)
    } else {
        format!("{} B", n)
    }
}

pub fn get_bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let response = agent().get(url).call().map_err(|e| describe(url, e))?;
    let mut data = Vec::new();
    response
        .into_reader()
        .take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("reading {} failed: {}", url, e))?;
    if data.len() as u64 > limit {
        return Err(format!("{} is larger than {} bytes", url, limit));
    }
    Ok(data)
}

pub fn get_text(url: &str, limit: u64) -> Result<String, String> {
    String::from_utf8(get_bytes(url, limit)?).map_err(|_| format!("{} is not text", url))
}

fn progress(label: &str, done: u64, total: u64) {
    if total > 0 {
        eprint!("\r  {} {:>3}%  {}\x1b[K", label, (done * 100 / total).min(100), human(done));
    } else {
        eprint!("\r  {} {}\x1b[K", label, human(done));
    }
}

/// Downloads a file and returns its SHA-256. The file only appears at its final name when complete.
pub fn download(url: &str, dest: &Path, expected: u64, label: &str) -> Result<String, String> {
    let response = agent().get(url).call().map_err(|e| describe(url, e))?;
    let total = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(expected);
    let mut part_name = dest.as_os_str().to_owned();
    part_name.push(".part");
    let part = PathBuf::from(part_name);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {}", parent.display(), e))?;
    }
    let mut file = File::create(&part).map_err(|e| format!("cannot write {}: {}", part.display(), e))?;
    let mut reader = response.into_reader();
    let mut context = Context::new(&SHA256);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut done: u64 = 0;
    let show = is_tty(2);
    let mut last = Instant::now();
    loop {
        let n = match reader.read(&mut buffer) {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_file(&part);
                return Err(format!("the download of {} failed: {}", url, e));
            }
        };
        if n == 0 {
            break;
        }
        context.update(&buffer[..n]);
        if let Err(e) = file.write_all(&buffer[..n]) {
            let _ = fs::remove_file(&part);
            return Err(format!("cannot write {}: {}", part.display(), e));
        }
        done += n as u64;
        if show && last.elapsed() >= Duration::from_millis(200) {
            progress(label, done, total);
            last = Instant::now();
        }
    }
    if show {
        progress(label, done, total);
        eprintln!();
    }
    drop(file);
    fs::rename(&part, dest).map_err(|e| format!("cannot move {} into place: {}", part.display(), e))?;
    Ok(hex(context.finish().as_ref()))
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
    let mut context = Context::new(&SHA256);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| format!("cannot read {}: {}", path.display(), e))?;
        if n == 0 {
            break;
        }
        context.update(&buffer[..n]);
    }
    Ok(hex(context.finish().as_ref()))
}

/// Checks an Ed25519 signature. The key and the signature are written as hexadecimal digits.
pub fn verify(key_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    match (unhex(key_hex), unhex(signature_hex)) {
        (Some(key), Some(signature)) if key.len() == 32 && signature.len() == 64 => {
            ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
                .verify(message, &signature)
                .is_ok()
        }
        _ => false,
    }
}