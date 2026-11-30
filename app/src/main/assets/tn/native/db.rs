//! What is installed: one record, one file list and a few marks per package.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use super::control::{parse, Record};
use super::repos::state_dir;

fn installed_dir() -> PathBuf {
    state_dir().join("installed")
}

fn auto_dir() -> PathBuf {
    state_dir().join("auto")
}

fn lines(path: &PathBuf) -> Vec<String> {
    fs::read_to_string(path)
        .map(|t| t.lines().filter(|l| !l.is_empty()).map(|l| l.to_string()).collect())
        .unwrap_or_default()
}

pub fn names() -> Vec<String> {
    let mut out: Vec<String> = match fs::read_dir(installed_dir()) {
        Ok(rd) => rd
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".ctl")).map(|n| n.to_string()))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.sort();
    out
}

pub fn exists(name: &str) -> bool {
    installed_dir().join(format!("{}.ctl", name)).is_file()
}

pub fn record(name: &str) -> Option<Record> {
    let text = fs::read_to_string(installed_dir().join(format!("{}.ctl", name))).ok()?;
    parse(&text).into_iter().next()
}

pub fn version(name: &str) -> Option<String> {
    record(name).map(|r| r.version().to_string())
}

pub fn files(name: &str) -> Vec<String> {
    lines(&installed_dir().join(format!("{}.files", name)))
}

pub fn conffiles(name: &str) -> Vec<String> {
    lines(&installed_dir().join(format!("{}.conf", name)))
}

/// Links of busybox that this package replaced; they come back when it is removed.
pub fn shadows(name: &str) -> Vec<(String, String)> {
    lines(&installed_dir().join(format!("{}.shadow", name)))
        .into_iter()
        .filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect()
}

pub fn is_auto(name: &str) -> bool {
    auto_dir().join(name).is_file()
}

pub fn set_auto(name: &str, auto: bool) {
    let path = auto_dir().join(name);
    if auto {
        let _ = fs::create_dir_all(auto_dir());
        let _ = fs::write(path, "");
    } else {
        let _ = fs::remove_file(path);
    }
}

/// Which package owns which file.
pub fn owners() -> HashMap<String, String> {
    let mut map = HashMap::new();
    for name in names() {
        for file in files(&name) {
            map.insert(file, name.clone());
        }
    }
    map
}

pub fn save(
    name: &str,
    record: &Record,
    files: &[String],
    conffiles: &[String],
    shadows: &[(String, String)],
) -> Result<(), String> {
    let dir = installed_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let write = |suffix: &str, body: String| -> Result<(), String> {
        fs::write(dir.join(format!("{}.{}", name, suffix)), body)
            .map_err(|e| format!("cannot write the package database: {}", e))
    };
    write("files", files.join("\n"))?;
    write("conf", conffiles.join("\n"))?;
    write(
        "shadow",
        shadows.iter().map(|(p, t)| format!("{}\t{}", p, t)).collect::<Vec<String>>().join("\n"),
    )?;
    // The record comes last: its presence is what marks the package as installed.
    write("ctl", record.render())
}

pub fn forget(name: &str) {
    let dir = installed_dir();
    for suffix in ["ctl", "files", "conf", "shadow"] {
        let _ = fs::remove_file(dir.join(format!("{}.{}", name, suffix)));
    }
    let _ = fs::remove_file(auto_dir().join(name));
}