//! Repositories: the built-in ones, the ones the user adds, and their settings.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use termcore::{err, ok, prefix, var, warn};

use super::{confirm, net};

const TP_KEY: &str = include_str!("../../keys/tp.pub");
const TCP_KEY: &str = include_str!("../../keys/tcp.pub");

const TERMUX_WARNING: &str = "The Termux repository holds programs that were built for /data/data/com.termux.\n\
Scripts and data work after tn rewrites their paths, but compiled programs have that path inside them and\n\
most of them will not run here. tn cannot check the signature of this repository; it only relies on HTTPS.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Native,
    Termux,
}

#[derive(Clone)]
pub struct Repo {
    pub label: String,
    pub url: String,
    pub suite: String,
    pub component: String,
    pub key: Option<String>,
    pub kind: Kind,
    pub priority: u8,
}

pub fn prefix_dir() -> PathBuf {
    prefix().unwrap_or_else(|| PathBuf::from("/"))
}

pub fn state_dir() -> PathBuf {
    prefix_dir().join("var/lib/tn")
}

pub fn lists_dir() -> PathBuf {
    state_dir().join("lists")
}

pub fn cache_dir() -> PathBuf {
    prefix_dir().join("var/cache/tn")
}

fn repos_dir() -> PathBuf {
    prefix_dir().join("etc/tn/repos.d")
}

pub fn app_id() -> Option<String> {
    var("TERM_APP_ID")
}

pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "x86") {
        "i686"
    } else {
        "unknown"
    }
}

fn is_builtin(label: &str) -> bool {
    matches!(label, "tp" | "tcp" | "termux-pack")
}

fn builtin(label: &str) -> Option<Repo> {
    match label {
        "tp" => {
            let app = app_id()?;
            Some(Repo {
                label: "tp".to_string(),
                url: var("TN_TP_URL").unwrap_or_else(|| format!("https://term-org.github.io/TP/{}", app)),
                suite: "stable".to_string(),
                component: "main".to_string(),
                key: Some(TP_KEY.trim().to_string()),
                kind: Kind::Native,
                priority: 0,
            })
        }
        "tcp" => {
            let app = app_id()?;
            Some(Repo {
                label: "tcp".to_string(),
                url: format!("https://term-org.github.io/TCP/{}", app),
                suite: "stable".to_string(),
                component: "main".to_string(),
                key: Some(TCP_KEY.trim().to_string()),
                kind: Kind::Native,
                priority: 1,
            })
        }
        "termux-pack" => Some(Repo {
            label: "termux-pack".to_string(),
            url: "https://packages.termux.dev/apt/termux-main".to_string(),
            suite: "stable".to_string(),
            component: "main".to_string(),
            key: None,
            kind: Kind::Termux,
            priority: 9,
        }),
        _ => None,
    }
}

fn parse_toml(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let value = value.trim();
            let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
            map.insert(key.trim().to_string(), value.to_string());
        }
    }
    map
}

fn read_repo(path: &Path) -> Option<(Repo, bool)> {
    let text = fs::read_to_string(path).ok()?;
    let map = parse_toml(&text);
    let label = map.get("label")?.clone();
    if label == "tp" {
        return None;
    }
    let active = map.get("active").map(|v| v == "true").unwrap_or(true);
    if is_builtin(&label) {
        return builtin(&label).map(|repo| (repo, active));
    }
    let key = match map.get("key").map(String::as_str) {
        Some("none") | None => None,
        Some(k) => Some(k.to_string()),
    };
    Some((
        Repo {
            label,
            url: map.get("url")?.clone(),
            suite: map.get("suite").cloned().unwrap_or_else(|| "stable".to_string()),
            component: map.get("component").cloned().unwrap_or_else(|| "main".to_string()),
            key,
            kind: if map.get("kind").map(String::as_str) == Some("termux") { Kind::Termux } else { Kind::Native },
            priority: 5,
        },
        active,
    ))
}

fn write_repo(repo: &Repo, active: bool) -> Result<(), String> {
    let dir = repos_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let mut text = format!("label = \"{}\"\nactive = {}\n", repo.label, active);
    if !is_builtin(&repo.label) {
        text.push_str(&format!(
            "url = \"{}\"\nsuite = \"{}\"\ncomponent = \"{}\"\nkey = \"{}\"\nkind = \"{}\"\n",
            repo.url,
            repo.suite,
            repo.component,
            repo.key.clone().unwrap_or_else(|| "none".to_string()),
            if repo.kind == Kind::Termux { "termux" } else { "native" }
        ));
    }
    let path = dir.join(format!("{}.toml", repo.label));
    fs::write(&path, text).map_err(|e| format!("cannot write {}: {}", path.display(), e))
}

/// Every repository tn knows, with its state, in the order of preference.
pub fn known() -> Vec<(Repo, bool)> {
    let mut list = Vec::new();
    if let Some(tp) = builtin("tp") {
        list.push((tp, true));
    }
    let mut files: Vec<PathBuf> = match fs::read_dir(repos_dir()) {
        Ok(rd) => rd.flatten().map(|e| e.path()).collect::<Vec<PathBuf>>(),
        Err(_) => Vec::new(),
    };
    files.sort();
    let mut found: Vec<(Repo, bool)> = files
        .iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .filter_map(|p| read_repo(p))
        .collect();
    for label in ["tcp", "termux-pack"] {
        if !found.iter().any(|(r, _)| r.label == label) {
            if let Some(repo) = builtin(label) {
                found.push((repo, false));
            }
        }
    }
    found.sort_by(|a, b| a.0.priority.cmp(&b.0.priority).then_with(|| a.0.label.cmp(&b.0.label)));
    list.extend(found);
    list
}

pub fn active() -> Vec<Repo> {
    known().into_iter().filter(|(_, a)| *a).map(|(r, _)| r).collect()
}

fn list_file(label: &str) -> PathBuf {
    lists_dir().join(format!("{}.Packages", label))
}

pub fn toggle(label: &str, activate: bool) -> i32 {
    if label == "tp" {
        err("tp is always active");
        return 1;
    }
    let entry = known().into_iter().find(|(r, _)| r.label == label);
    let (repo, active) = match entry {
        Some(e) => e,
        None => {
            err(&format!("unknown repository: {} (see: tn -c list)", label));
            return 1;
        }
    };
    if active == activate {
        ok(&format!("{} is already {}", label, if activate { "active" } else { "not active" }));
        return 0;
    }
    if activate {
        let accepted = match label {
            "tcp" => confirm(
                "tcp is the community repository. Its packages are reviewed, but anyone can send one, and you install them at your own risk. Activate it?",
            ),
            "termux-pack" => {
                eprintln!("{}", TERMUX_WARNING);
                confirm("Activate termux-pack?")
            }
            _ => true,
        };
        if !accepted {
            println!("Cancelled.");
            return 1;
        }
    }
    if let Err(e) = write_repo(&repo, activate) {
        err(&e);
        return 1;
    }
    if !activate {
        let _ = fs::remove_file(list_file(label));
    }
    ok(&format!("{} is now {}", label, if activate { "active" } else { "not active" }));
    if activate {
        println!("Run: tn gp:update");
    }
    0
}

fn is_hex(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn safe_token(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

fn safe_url(text: &str) -> bool {
    text.starts_with("https://")
        && text.len() < 300
        && text.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\'' && c != '\\')
}

fn resolve_key(arg: &str) -> Result<String, String> {
    let text = if arg.starts_with("https://") {
        net::get_text(arg, 4096)?
    } else if is_hex(arg) {
        arg.to_string()
    } else {
        fs::read_to_string(arg).map_err(|e| format!("cannot read the key {}: {}", arg, e))?
    };
    let key = text.trim().to_lowercase();
    if is_hex(&key) {
        Ok(key)
    } else {
        Err("a key is an Ed25519 public key: 64 hexadecimal digits".to_string())
    }
}

fn list() -> i32 {
    println!("{:<14} {:<8} {:<8} {}", "LABEL", "STATE", "KIND", "ADDRESS");
    let all = known();
    if all.is_empty() {
        warn("no repository is known; TERM_APP_ID is not set (run: tn doctor)");
    }
    for (repo, active) in all {
        println!(
            "{:<14} {:<8} {:<8} {}",
            repo.label,
            if active { "active" } else { "off" },
            if repo.kind == Kind::Termux { "termux" } else { "native" },
            repo.url
        );
    }
    0
}

fn remove(label: &str) -> i32 {
    if is_builtin(label) {
        err(&format!("{} is built in; use: tn {}:non-active", label, label));
        return 1;
    }
    let path = repos_dir().join(format!("{}.toml", label));
    if !safe_token(label) || !path.is_file() {
        err(&format!("unknown repository: {}", label));
        return 1;
    }
    if let Err(e) = fs::remove_file(&path) {
        err(&format!("cannot remove {}: {}", path.display(), e));
        return 1;
    }
    let _ = fs::remove_file(list_file(label));
    ok(&format!("{} was removed", label));
    0
}

fn add(args: &[String]) -> i32 {
    let mut link = String::new();
    let mut label = String::new();
    let mut key_arg = String::new();
    let mut suite = "stable".to_string();
    let mut component = "main".to_string();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        let value = args.get(i + 1).cloned();
        match arg {
            "-l" | "-label" | "--label" | "-k" | "-key" | "--key" | "-s" | "-suite" | "--suite" | "-m" | "-component" | "--component" => {
                let value = match value {
                    Some(v) => v,
                    None => {
                        err(&format!("{} needs a value", arg));
                        return 2;
                    }
                };
                match arg {
                    "-l" | "-label" | "--label" => label = value,
                    "-k" | "-key" | "--key" => key_arg = value,
                    "-s" | "-suite" | "--suite" => suite = value,
                    _ => component = value,
                }
                i += 2;
            }
            s if s.starts_with('-') => {
                err(&format!("unknown option: {}", s));
                return 2;
            }
            _ => {
                if !link.is_empty() {
                    err("only one address is allowed");
                    return 2;
                }
                link = arg.to_string();
                i += 1;
            }
        }
    }

    if !safe_url(&link) {
        err("the address must be an https:// link");
        return 2;
    }
    if label.is_empty() || label.len() > 30 || !label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') || label.starts_with('-') {
        err("give a label with -l: lowercase letters, digits and dashes");
        return 2;
    }
    if is_builtin(&label) {
        err(&format!("{} is reserved", label));
        return 2;
    }
    if repos_dir().join(format!("{}.toml", label)).exists() {
        err(&format!("{} already exists; remove it first", label));
        return 1;
    }
    if !safe_token(&suite) || !safe_token(&component) {
        err("the suite and the component may only contain letters, digits, dots, dashes and underscores");
        return 2;
    }

    let key = if key_arg.is_empty() {
        None
    } else {
        match resolve_key(&key_arg) {
            Ok(k) => Some(k),
            Err(e) => {
                err(&e);
                return 1;
            }
        }
    };

    let base = format!("{}/dists/{}", link.trim_end_matches('/'), suite);
    let release = match net::get_bytes(&format!("{}/Release", base), 8 << 20) {
        Ok(r) => r,
        Err(e) => {
            err(&e);
            return 1;
        }
    };
    match &key {
        Some(k) => {
            let signature = match net::get_text(&format!("{}/Release.sig", base), 4096) {
                Ok(s) => s,
                Err(e) => {
                    err(&e);
                    return 1;
                }
            };
            if !net::verify(k, &release, &signature) {
                err("the signature of the repository does not match this key");
                return 1;
            }
        }
        None => {
            if !confirm("This repository has no key, so tn cannot check who made its packages. Add it anyway?") {
                println!("Cancelled.");
                return 1;
            }
        }
    }

    let repo = Repo {
        label: label.clone(),
        url: link.trim_end_matches('/').to_string(),
        suite,
        component,
        key,
        kind: Kind::Native,
        priority: 5,
    };
    if let Err(e) = write_repo(&repo, true) {
        err(&e);
        return 1;
    }
    ok(&format!("{} was added", label));
    println!("Run: tn gp:update");
    0
}

pub fn community(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("list") => list(),
        Some("remove") => match args.get(1) {
            Some(label) => remove(label),
            None => {
                err("usage: tn -c remove <label>");
                2
            }
        },
        Some("add") => add(&args[1..]),
        _ => {
            eprintln!("usage: tn -c list | tn -c remove <label> | tn -c add <link> -l <label> [-k key] [-s suite] [-m component]");
            2
        }
    }
}