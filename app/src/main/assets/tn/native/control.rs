//! Debian control files (deb822) and dependency lists.

use std::collections::HashMap;

#[derive(Clone, Default)]
pub struct Record {
    pub fields: HashMap<String, String>,
}

impl Record {
    pub fn get(&self, key: &str) -> &str {
        self.fields.get(&key.to_ascii_lowercase()).map(String::as_str).unwrap_or("")
    }

    pub fn name(&self) -> &str {
        self.get("package")
    }

    pub fn version(&self) -> &str {
        self.get("version")
    }

    /// The text that is stored in the database; parse() reads it back.
    pub fn render(&self) -> String {
        let mut keys: Vec<&String> = self.fields.keys().collect();
        keys.sort();
        let mut out = String::new();
        for key in keys {
            out.push_str(key);
            out.push_str(": ");
            out.push_str(&self.fields[key].replace('\n', "\n "));
            out.push('\n');
        }
        out
    }
}

pub fn parse(text: &str) -> Vec<Record> {
    let mut out = Vec::new();
    let mut current = Record::default();
    let mut last = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.fields.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            last.clear();
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if !last.is_empty() {
                if let Some(value) = current.fields.get_mut(&last) {
                    value.push('\n');
                    value.push_str(line.trim());
                }
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            last = key.trim().to_ascii_lowercase();
            current.fields.insert(last.clone(), value.trim().to_string());
        }
    }
    if !current.fields.is_empty() {
        out.push(current);
    }
    out
}

/// Package names become file names, so only a strict set of characters is accepted.
pub fn valid_name(name: &str) -> bool {
    match name.chars().next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '+' || c == '-' || c == '.')
}

#[derive(Clone)]
pub struct Alt {
    pub name: String,
    pub op: String,
    pub version: String,
}

pub fn parse_depends(text: &str) -> Vec<Vec<Alt>> {
    let mut groups = Vec::new();
    for part in text.split(',') {
        let mut alts = Vec::new();
        for alt in part.split('|') {
            let alt = alt.trim();
            let end = alt.find(|c: char| c == ' ' || c == '(' || c == ':' || c == '[' || c == '<').unwrap_or(alt.len());
            let name = alt[..end].trim().to_string();
            if name.is_empty() {
                continue;
            }
            let (mut op, mut version) = (String::new(), String::new());
            if let (Some(a), Some(b)) = (alt.find('('), alt.find(')')) {
                if a < b {
                    let inner = alt[a + 1..b].trim();
                    let split = inner.find(|c: char| !(c == '<' || c == '>' || c == '=')).unwrap_or(inner.len());
                    op = inner[..split].trim().to_string();
                    version = inner[split..].trim().to_string();
                }
            }
            alts.push(Alt { name, op, version });
        }
        if !alts.is_empty() {
            groups.push(alts);
        }
    }
    groups
}

pub fn dependencies(rec: &Record) -> Vec<Vec<Alt>> {
    let mut text = String::new();
    for key in ["pre-depends", "depends"] {
        let value = rec.get(key);
        if !value.is_empty() {
            if !text.is_empty() {
                text.push(',');
            }
            text.push_str(&value.replace('\n', " "));
        }
    }
    parse_depends(&text)
}