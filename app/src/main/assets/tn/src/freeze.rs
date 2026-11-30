use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use crate::native;

const PROTECTED: [&str; 8] = ["bash", "busybox", "coreutils", "ncurses", "tar", "zlib", "bzip2", "xz-utils"];

fn dir() -> PathBuf {
    native::state_dir().join("frozen")
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
}

pub fn is_frozen(name: &str) -> bool {
    valid(name) && dir().join(name).is_file()
}

/// Removes the execute permission of the programs of a package and keeps its version.
pub fn freeze(name: &str) -> Result<String, String> {
    if !valid(name) || !native::is_installed(name) {
        return Err(format!("{} is not installed", name));
    }
    if PROTECTED.contains(&name) {
        return Err(format!("{} is needed by the system and cannot be frozen", name));
    }
    if is_frozen(name) {
        return Ok(format!("{} is already frozen", name));
    }
    let prefix = native::prefix_dir();
    let mut changed: Vec<String> = Vec::new();
    for rel in native::package_files(name) {
        let path = prefix.join(&rel);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.is_file() {
                let mode = meta.permissions().mode();
                if mode & 0o111 != 0 && fs::set_permissions(&path, fs::Permissions::from_mode(mode & !0o111)).is_ok() {
                    changed.push(rel);
                }
            }
        }
    }
    fs::create_dir_all(dir()).map_err(|e| format!("cannot write the freeze record: {}", e))?;
    fs::write(dir().join(name), changed.join("\n")).map_err(|e| format!("cannot write the freeze record: {}", e))?;
    Ok(format!("{} is frozen: its programs cannot run and it will not be upgraded", name))
}

pub fn unfreeze(name: &str) -> Result<String, String> {
    if !is_frozen(name) {
        return Err(format!("{} is not frozen", name));
    }
    let prefix = native::prefix_dir();
    let record = dir().join(name);
    let text = fs::read_to_string(&record).unwrap_or_default();
    for rel in text.lines().filter(|l| !l.is_empty()) {
        let path = prefix.join(rel);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.is_file() {
                let mode = meta.permissions().mode();
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(mode | ((mode & 0o444) >> 2)));
            }
        }
    }
    fs::remove_file(&record).map_err(|e| format!("cannot remove the freeze record: {}", e))?;
    Ok(format!("{} is unfrozen", name))
}