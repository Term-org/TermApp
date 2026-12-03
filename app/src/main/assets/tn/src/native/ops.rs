//! The operations: update, install, remove, upgrade, search and the rest.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::symlink;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use termcore::{err, ok, sanitize, tmpdir, token, warn};
use xz2::read::XzDecoder;

use super::control::{self, dependencies, valid_name, Alt, Record};
use super::repos::{self, arch, cache_dir, lists_dir, prefix_dir, state_dir, Kind, Repo};
use super::{confirm, db, deb, net, version};
use crate::freeze;

/// Infrastructure of Termux itself; it makes no sense here and is not installed as a dependency.
const TERMUX_ONLY: [&str; 5] = ["termux-tools", "termux-exec", "termux-core", "termux-keyring", "termux-licenses"];

// ------------------------------------------------------------------ state

struct Lock(#[allow(dead_code)] File);

fn lock() -> Result<Lock, String> {
    let dir = state_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    let file = OpenOptions::new()
        .create(true)
        .write(true)
        .open(dir.join("lock"))
        .map_err(|e| format!("cannot open the lock file: {}", e))?;
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err("another tn is running; wait until it has finished".to_string());
    }
    Ok(Lock(file))
}

fn ensure_dirs() -> Result<(), String> {
    let dirs = [
        lists_dir(),
        cache_dir(),
        state_dir().join("installed"),
        state_dir().join("auto"),
        state_dir().join("frozen"),
    ];
    for dir in dirs {
        fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    Ok(())
}

fn first_line(text: &str) -> String {
    sanitize(text.lines().next().unwrap_or(""))
}

// ------------------------------------------------------------------ the index

#[derive(Clone)]
pub struct Cand {
    pub rec: Record,
    pub repo: Repo,
}

pub struct Index {
    map: HashMap<String, Vec<Cand>>,
}

impl Index {
    fn best(&self, name: &str, op: &str, want: &str) -> Option<&Cand> {
        self.map
            .get(name)?
            .iter()
            .find(|c| op.is_empty() || version::satisfies(c.rec.version(), op, want))
    }
}

fn list_file(label: &str) -> PathBuf {
    lists_dir().join(format!("{}.Packages", label))
}

/// All candidates of the active repositories, the preferred repository first and the newest version first.
fn load_index() -> Index {
    let arch = arch();
    let mut map: HashMap<String, Vec<Cand>> = HashMap::new();
    for repo in repos::active() {
        let text = match fs::read_to_string(list_file(&repo.label)) {
            Ok(t) => t,
            Err(_) => continue,
        };
        for rec in control::parse(&text) {
            let name = rec.name().to_string();
            if !valid_name(&name) {
                continue;
            }
            let a = rec.get("architecture");
            if a != arch && a != "all" {
                continue;
            }
            if rec.get("filename").is_empty() || rec.get("sha256").is_empty() {
                continue;
            }
            map.entry(name).or_default().push(Cand { rec, repo: repo.clone() });
        }
    }
    for list in map.values_mut() {
        list.sort_by(|a, b| {
            a.repo
                .priority
                .cmp(&b.repo.priority)
                .then_with(|| version::compare(b.rec.version(), a.rec.version()))
        });
    }
    Index { map }
}

fn release_hashes(text: &str) -> HashMap<String, (String, u64)> {
    let mut map = HashMap::new();
    let mut in_sha = false;
    for line in text.lines() {
        if !line.starts_with(' ') {
            in_sha = line.trim_end() == "SHA256:";
            continue;
        }
        if !in_sha {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() == 3 {
            if let Ok(size) = parts[1].parse::<u64>() {
                map.insert(parts[2].to_string(), (parts[0].to_string(), size));
            }
        }
    }
    map
}

fn decompress(ext: &str, data: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    match ext {
        "xz" => {
            XzDecoder::new(&data[..]).read_to_end(&mut out).map_err(|e| format!("cannot unpack the list: {}", e))?;
        }
        "gz" => {
            GzDecoder::new(&data[..]).read_to_end(&mut out).map_err(|e| format!("cannot unpack the list: {}", e))?;
        }
        _ => return Ok(data),
    }
    Ok(out)
}

fn update_repo(repo: &Repo) -> Result<usize, String> {
    let arch = arch();
    let base = format!("{}/dists/{}", repo.url.trim_end_matches('/'), repo.suite);
    let release = net::get_bytes(&format!("{}/Release", base), 8 << 20)?;
    if let Some(key) = &repo.key {
        let signature = net::get_text(&format!("{}/Release.sig", base), 4096)?;
        if !net::verify(key, &release, &signature) {
            return Err(format!("the signature of {} is not valid; its key may have changed", repo.label));
        }
    } else {
        warn(&format!("{} is not signed: only HTTPS protects it", repo.label));
    }

    let hashes = release_hashes(&String::from_utf8_lossy(&release));
    let mut chosen: Option<(String, &str, String, u64)> = None;
    for ext in ["xz", "gz", ""] {
        let name = if ext.is_empty() {
            format!("{}/binary-{}/Packages", repo.component, arch)
        } else {
            format!("{}/binary-{}/Packages.{}", repo.component, arch, ext)
        };
        if let Some((sha, size)) = hashes.get(&name) {
            chosen = Some((name, ext, sha.clone(), *size));
            break;
        }
    }
    let (name, ext, sha, size) = chosen.ok_or_else(|| format!("{} has no packages for {}", repo.label, arch))?;

    // The signed Release names the checksum of the list. When it is the one that is already stored,
    // the list is not downloaded again.
    let stamp = lists_dir().join(format!("{}.sha256", repo.label));
    if list_file(&repo.label).is_file() && fs::read_to_string(&stamp).map(|s| s.trim() == sha).unwrap_or(false) {
        let existing = fs::read_to_string(list_file(&repo.label)).unwrap_or_default();
        return Ok(control::parse(&existing).len());
    }

    let tmp = tmpdir().join(format!("tn-list-{}", token()));
    let got = net::download(&format!("{}/{}", base, name), &tmp, size, &repo.label)?;
    if got != sha {
        let _ = fs::remove_file(&tmp);
        return Err(format!("checksum mismatch for {}: expected {} but got {}", name, sha, got));
    }
    let data = fs::read(&tmp).map_err(|e| format!("cannot read {}: {}", tmp.display(), e))?;
    let _ = fs::remove_file(&tmp);
    let text = decompress(ext, data)?;
    let count = control::parse(&String::from_utf8_lossy(&text)).len();

    let target = list_file(&repo.label);
    let part = target.with_extension("part");
    fs::write(&part, &text).map_err(|e| format!("cannot write {}: {}", part.display(), e))?;
    fs::rename(&part, &target).map_err(|e| format!("cannot write {}: {}", target.display(), e))?;
    let _ = fs::write(&stamp, &sha);
    Ok(count)
}

fn update_all() -> i32 {
    if let Err(e) = ensure_dirs() {
        err(&e);
        return 1;
    }
    let _lock = match lock() {
        Ok(l) => l,
        Err(e) => {
            err(&e);
            return 1;
        }
    };
    let list = repos::active();
    if list.is_empty() {
        err("no repository is active; is TERM_APP_ID set? Run: tn doctor");
        return 1;
    }
    let mut failed = 0;
    for repo in &list {
        println!("Updating {}...", repo.label);
        match update_repo(repo) {
            Ok(n) => ok(&format!("{}: {} packages", repo.label, n)),
            Err(e) => {
                err(&format!("{}: {}", repo.label, e));
                failed += 1;
            }
        }
    }
    if failed > 0 {
        1
    } else {
        0
    }
}

// ------------------------------------------------------------------ planning

struct Item {
    name: String,
    cand: Cand,
}

struct Planner<'a> {
    index: &'a Index,
    items: Vec<Item>,
    done: HashMap<String, String>,
    visiting: HashSet<String>,
    force: HashSet<String>,
    skipped: Vec<String>,
}

impl<'a> Planner<'a> {
    fn new(index: &'a Index, force: HashSet<String>) -> Planner<'a> {
        Planner { index, items: Vec::new(), done: HashMap::new(), visiting: HashSet::new(), force, skipped: Vec::new() }
    }

    fn visit(&mut self, name: &str, op: &str, want: &str) -> Result<(), String> {
        if let Some(planned) = self.done.get(name) {
            if op.is_empty() || version::satisfies(planned, op, want) {
                return Ok(());
            }
            return Err(format!("{} {} {} is needed, but {} is planned", name, op, want, planned));
        }
        let installed = db::version(name);
        if let Some(have) = &installed {
            if !self.force.contains(name) && (op.is_empty() || version::satisfies(have, op, want)) {
                return Ok(());
            }
        }
        if self.visiting.contains(name) {
            return Ok(());
        }
        let index = self.index;
        let cand = match index.best(name, op, want) {
            Some(c) => c,
            None => {
                return Err(if op.is_empty() {
                    format!("package {} was not found in the active repositories", name)
                } else {
                    format!("no version of {} satisfies ({} {})", name, op, want)
                })
            }
        };
        if self.force.contains(name) {
            if let Some(have) = &installed {
                if version::compare(have, cand.rec.version()) != Ordering::Less {
                    return Ok(());
                }
            }
        }
        self.visiting.insert(name.to_string());
        for group in dependencies(&cand.rec) {
            self.group(&group, cand.repo.kind, name)?;
        }
        self.visiting.remove(name);
        self.done.insert(name.to_string(), cand.rec.version().to_string());
        self.items.push(Item { name: name.to_string(), cand: cand.clone() });
        Ok(())
    }

    fn group(&mut self, group: &[Alt], kind: Kind, owner: &str) -> Result<(), String> {
        for alt in group {
            if let Some(planned) = self.done.get(&alt.name) {
                if alt.op.is_empty() || version::satisfies(planned, &alt.op, &alt.version) {
                    return Ok(());
                }
            }
            if let Some(have) = db::version(&alt.name) {
                let fine = alt.op.is_empty() || version::satisfies(&have, &alt.op, &alt.version);
                if fine && !self.force.contains(&alt.name) {
                    return Ok(());
                }
            }
        }
        if kind == Kind::Termux && group.iter().all(|a| TERMUX_ONLY.contains(&a.name.as_str())) {
            for alt in group {
                if !self.skipped.contains(&alt.name) {
                    self.skipped.push(alt.name.clone());
                }
            }
            return Ok(());
        }
        for alt in group {
            if self.index.best(&alt.name, &alt.op, &alt.version).is_some() {
                return self.visit(&alt.name, &alt.op, &alt.version);
            }
        }
        let wanted: Vec<String> = group
            .iter()
            .map(|a| if a.op.is_empty() { a.name.clone() } else { format!("{} ({} {})", a.name, a.op, a.version) })
            .collect();
        Err(format!("{} needs {}, which is not available", owner, wanted.join(" or ")))
    }
}

// ------------------------------------------------------------------ installing

fn install_one(item: &Item) -> Result<Vec<String>, String> {
    let rec = &item.cand.rec;
    let repo = &item.cand.repo;
    let filename = rec.get("filename");
    if filename.is_empty() || filename.starts_with('/') || filename.contains("..") || !filename.ends_with(".deb") {
        return Err(format!("the list gives an unsafe file name: {}", filename));
    }
    let base = Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "the list gives a bad file name".to_string())?
        .to_string();
    let want = rec.get("sha256").to_ascii_lowercase();
    if want.len() != 64 {
        return Err("the list has no valid SHA-256 for this package".to_string());
    }

    let archive = cache_dir().join(&base);
    let cached = archive.is_file() && net::sha256_file(&archive).map(|h| h == want).unwrap_or(false);
    if !cached {
        let url = format!("{}/{}", repo.url.trim_end_matches('/'), filename);
        let size = rec.get("size").parse::<u64>().unwrap_or(0);
        let got = net::download(&url, &archive, size, &item.name)?;
        if got != want {
            let _ = fs::remove_file(&archive);
            return Err(format!("checksum mismatch: expected {} but got {}", want, got));
        }
    }

    let owners = db::owners();
    let previous_conf: HashSet<String> = db::conffiles(&item.name).into_iter().collect();
    let unpacked = deb::unpack(&archive, repo.kind, &item.name, &owners, &previous_conf)?;

    let mut shadows = db::shadows(&item.name);
    for shadow in &unpacked.shadows {
        if !shadows.contains(shadow) {
            shadows.push(shadow.clone());
        }
    }
    let keep: HashSet<String> = unpacked.files.iter().cloned().collect();
    let prefix = prefix_dir();
    for old in db::files(&item.name) {
        if !keep.contains(&old) {
            let _ = fs::remove_file(prefix.join(&old));
        }
    }

    let mut record = rec.clone();
    record.fields.insert("x-repo".to_string(), repo.label.clone());
    db::save(&item.name, &record, &unpacked.files, &unpacked.conffiles, &shadows)?;

    let mut notes = Vec::new();
    if !unpacked.scripts.is_empty() {
        notes.push(format!("{} has maintainer scripts ({}); tn does not run them", item.name, unpacked.scripts.join(", ")));
    }
    if unpacked.elf > 0 {
        notes.push(format!(
            "{} has {} compiled program(s) built for Termux; they probably cannot run here",
            item.name, unpacked.elf
        ));
    }
    Ok(notes)
}

fn finish(planner: Planner, requested: &[String], before: &HashSet<String>) -> i32 {
    let skipped = planner.skipped;
    let items = planner.items;
    for name in &skipped {
        println!("  (skipping {}: it only exists in Termux)", name);
    }
    if items.is_empty() {
        for name in requested {
            if let Some(v) = db::version(name) {
                db::set_auto(name, false);
                ok(&format!("{} {} is already installed and up to date", name, v));
            }
        }
        return 0;
    }

    println!("These packages will be installed:");
    let mut total = 0u64;
    for item in &items {
        total += item.cand.rec.get("size").parse::<u64>().unwrap_or(0);
        println!(
            "  {} {} ({}){}",
            item.name,
            item.cand.rec.version(),
            item.cand.repo.label,
            if before.contains(&item.name) { "  [upgrade]" } else { "" }
        );
    }
    println!("Download size: {}", net::human(total));
    let extra = items.len() > requested.len() || items.iter().any(|i| i.cand.repo.kind == Kind::Termux);
    if extra && !confirm("Continue?") {
        println!("Cancelled.");
        return 1;
    }

    let _lock = match lock() {
        Ok(l) => l,
        Err(e) => {
            err(&e);
            return 1;
        }
    };
    for (i, item) in items.iter().enumerate() {
        println!("[{}/{}] {} {}", i + 1, items.len(), item.name, item.cand.rec.version());
        match install_one(item) {
            Ok(notes) => {
                for note in notes {
                    warn(&note);
                }
            }
            Err(e) => {
                err(&format!("{}: {}", item.name, e));
                return 1;
            }
        }
    }
    for item in &items {
        if requested.contains(&item.name) {
            db::set_auto(&item.name, false);
        } else if !before.contains(&item.name) {
            db::set_auto(&item.name, true);
        }
    }
    for name in requested {
        if db::exists(name) && !items.iter().any(|i| &i.name == name) {
            db::set_auto(name, false);
        }
    }
    ok(&format!("{} package(s) installed", items.len()));
    0
}

pub fn install(names: &[String]) -> i32 {
    for name in names {
        if !valid_name(name) {
            err(&format!("invalid package name: {}", name));
            return 2;
        }
    }
    if let Err(e) = ensure_dirs() {
        err(&e);
        return 1;
    }
    let index = load_index();
    if index.map.is_empty() {
        err("there are no package lists yet. Run: tn gp:update");
        return 1;
    }
    let before: HashSet<String> = db::names().into_iter().collect();
    let mut planner = Planner::new(&index, HashSet::new());
    for name in names {
        if let Err(e) = planner.visit(name, "", "") {
            err(&e);
            return 1;
        }
    }
    finish(planner, names, &before)
}

// ------------------------------------------------------------------ upgrading

fn upgradable(index: &Index) -> Vec<String> {
    db::names()
        .into_iter()
        .filter(|n| !freeze::is_frozen(n))
        .filter(|n| match (db::version(n), index.best(n, "", "")) {
            (Some(have), Some(cand)) => version::compare(cand.rec.version(), &have) == Ordering::Greater,
            _ => false,
        })
        .collect()
}

pub fn upgrade(names: &[String]) -> i32 {
    for name in names {
        if !valid_name(name) || !db::exists(name) {
            err(&format!("{} is not installed", name));
            return 1;
        }
        if freeze::is_frozen(name) {
            err(&format!("{} is frozen; run: tn {}:unfreeze", name, name));
            return 1;
        }
    }
    if let Err(e) = ensure_dirs() {
        err(&e);
        return 1;
    }
    let index = load_index();
    if index.map.is_empty() {
        err("there are no package lists yet. Run: tn gp:update");
        return 1;
    }
    let before: HashSet<String> = db::names().into_iter().collect();
    let mut planner = Planner::new(&index, names.iter().cloned().collect());
    for name in names {
        if let Err(e) = planner.visit(name, "", "") {
            err(&e);
            return 1;
        }
    }
    if planner.items.is_empty() {
        for name in names {
            ok(&format!("{} is already the newest version", name));
        }
        return 0;
    }
    finish(planner, names, &before)
}

fn upgrade_all() -> i32 {
    if update_all() != 0 {
        warn("some lists could not be refreshed; the old ones are used");
    }
    let names = upgradable(&load_index());
    if names.is_empty() {
        ok("Everything is up to date");
        return 0;
    }
    upgrade(&names)
}

// ------------------------------------------------------------------ removing

fn dependents(removing: &HashSet<String>) -> Vec<(String, String)> {
    let remaining: HashSet<String> = db::names().into_iter().filter(|n| !removing.contains(n)).collect();
    let mut out = Vec::new();
    for pkg in &remaining {
        if let Some(rec) = db::record(pkg) {
            for group in dependencies(&rec) {
                let hit = group.iter().any(|a| removing.contains(&a.name));
                let alive = group.iter().any(|a| remaining.contains(&a.name));
                if hit && !alive {
                    let names: Vec<String> = group.iter().map(|a| a.name.clone()).collect();
                    out.push((pkg.clone(), names.join(" or ")));
                }
            }
        }
    }
    out
}

fn remove_one(name: &str, purge: bool) -> Result<usize, String> {
    let prefix = prefix_dir();
    let conf: HashSet<String> = db::conffiles(name).into_iter().collect();
    let files = db::files(name);
    let mut removed = 0;
    for rel in &files {
        if !purge && conf.contains(rel) {
            continue;
        }
        let path = prefix.join(rel);
        if fs::symlink_metadata(&path).is_ok() {
            fs::remove_file(&path).map_err(|e| format!("cannot remove {}: {}", path.display(), e))?;
            removed += 1;
        }
    }
    for (rel, target) in db::shadows(name) {
        let path = prefix.join(&rel);
        if fs::symlink_metadata(&path).is_err() {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = symlink(&target, &path);
        }
    }
    for rel in &files {
        let mut current = Path::new(rel).parent();
        while let Some(dir) = current {
            if dir.components().count() <= 1 || fs::remove_dir(prefix.join(dir)).is_err() {
                break;
            }
            current = dir.parent();
        }
    }
    db::forget(name);
    Ok(removed)
}

pub fn remove(names: &[String], purge: bool) -> i32 {
    for name in names {
        if !valid_name(name) || !db::exists(name) {
            err(&format!("{} is not installed", name));
            return 1;
        }
        if freeze::is_frozen(name) {
            err(&format!("{} is frozen; run: tn {}:unfreeze", name, name));
            return 1;
        }
    }
    let set: HashSet<String> = names.iter().cloned().collect();
    let broken = dependents(&set);
    if !broken.is_empty() {
        for (pkg, need) in &broken {
            err(&format!("{} needs {}", pkg, need));
        }
        return 1;
    }
    println!("These packages will be removed ({}):", if purge { "with their settings" } else { "settings are kept" });
    for name in names {
        println!("  {} {}", name, db::version(name).unwrap_or_default());
    }
    if (purge || names.len() > 1) && !confirm("Continue?") {
        println!("Cancelled.");
        return 1;
    }
    let _lock = match lock() {
        Ok(l) => l,
        Err(e) => {
            err(&e);
            return 1;
        }
    };
    let mut code = 0;
    for name in names {
        match remove_one(name, purge) {
            Ok(n) => ok(&format!("{} was removed ({} files)", name, n)),
            Err(e) => {
                err(&format!("{}: {}", name, e));
                code = 1;
            }
        }
    }
    code
}

fn autoremove() -> i32 {
    let installed = db::names();
    let mut needed: HashSet<String> = HashSet::new();
    let mut stack: Vec<String> = installed.iter().filter(|n| !db::is_auto(n)).cloned().collect();
    while let Some(name) = stack.pop() {
        if !needed.insert(name.clone()) {
            continue;
        }
        if let Some(rec) = db::record(&name) {
            for group in dependencies(&rec) {
                for alt in group {
                    if db::exists(&alt.name) {
                        stack.push(alt.name);
                    }
                }
            }
        }
    }
    let removable: Vec<String> = installed
        .into_iter()
        .filter(|n| db::is_auto(n) && !needed.contains(n) && !freeze::is_frozen(n))
        .collect();
    if removable.is_empty() {
        ok("Nothing to remove");
        return 0;
    }
    println!("These packages are no longer needed:");
    for name in &removable {
        println!("  {}", name);
    }
    if !confirm("Remove them?") {
        println!("Cancelled.");
        return 1;
    }
    let _lock = match lock() {
        Ok(l) => l,
        Err(e) => {
            err(&e);
            return 1;
        }
    };
    let mut code = 0;
    for name in &removable {
        match remove_one(name, false) {
            Ok(n) => ok(&format!("{} was removed ({} files)", name, n)),
            Err(e) => {
                err(&format!("{}: {}", name, e));
                code = 1;
            }
        }
    }
    code
}

// ------------------------------------------------------------------ the rest of gp

fn list_installed() -> i32 {
    let names = db::names();
    if names.is_empty() {
        println!("No packages are installed.");
        return 0;
    }
    for name in names {
        let frozen = if freeze::is_frozen(&name) { "  [frozen]" } else { "" };
        println!("{} {}{}", name, db::version(&name).unwrap_or_default(), frozen);
    }
    0
}

fn clean() -> i32 {
    let (mut count, mut bytes) = (0u32, 0u64);
    if let Ok(rd) = fs::read_dir(cache_dir()) {
        for entry in rd.flatten() {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    bytes += meta.len();
                    if fs::remove_file(entry.path()).is_ok() {
                        count += 1;
                    }
                }
            }
        }
    }
    ok(&format!("removed {} downloaded file(s), {} freed", count, net::human(bytes)));
    0
}

fn list_available() -> i32 {
    let index = load_index();
    if index.map.is_empty() {
        err("there are no package lists yet. Run: tn gp:update");
        return 1;
    }
    let mut names: Vec<&String> = index.map.keys().collect();
    names.sort();
    for name in names {
        let best = &index.map[name][0];
        println!("{} {} ({})", name, best.rec.version(), best.repo.label);
    }
    0
}

pub fn global(action: &str) -> i32 {
    match action {
        "update" => update_all(),
        "upgrade" => upgrade_all(),
        "list" => list_installed(),
        "clean" => clean(),
        "autoremove" => autoremove(),
        "available" => list_available(),
        _ => {
            err(&format!("unknown action for gp: {}", action));
            2
        }
    }
}

// ------------------------------------------------------------------ looking things up

pub fn is_installed(name: &str) -> bool {
    valid_name(name) && db::exists(name)
}

pub fn package_files(name: &str) -> Vec<String> {
    if valid_name(name) {
        db::files(name)
    } else {
        Vec::new()
    }
}

pub fn files(name: &str) -> i32 {
    if !is_installed(name) {
        err(&format!("{} is not installed", name));
        return 1;
    }
    let prefix = prefix_dir();
    for rel in db::files(name) {
        println!("{}", prefix.join(rel).display());
    }
    0
}

pub fn search(term: &str) -> i32 {
    let needle = term.trim().to_lowercase();
    if needle.is_empty() {
        err("give a word to search for");
        return 2;
    }
    let index = load_index();
    if index.map.is_empty() && db::names().is_empty() {
        err("there are no package lists yet. Run: tn gp:update");
        return 1;
    }
    let mut names: BTreeSet<String> = index.map.keys().cloned().collect();
    names.extend(db::names());
    let mut hits = 0;
    for name in &names {
        let (ver, label, desc) = match index.map.get(name) {
            Some(list) => (
                list[0].rec.version().to_string(),
                list[0].repo.label.clone(),
                first_line(list[0].rec.get("description")),
            ),
            None => (
                db::version(name).unwrap_or_default(),
                "local".to_string(),
                db::record(name).map(|r| first_line(r.get("description"))).unwrap_or_default(),
            ),
        };
        if !name.contains(&needle) && !desc.to_lowercase().contains(&needle) {
            continue;
        }
        println!("{}/{} {}{}", name, label, ver, if db::exists(name) { "  [installed]" } else { "" });
        if !desc.is_empty() {
            println!("  {}", desc);
        }
        hits += 1;
    }
    if hits == 0 {
        println!("Nothing found for \"{}\".", term.trim());
    }
    0
}

fn row(out: &mut String, label: &str, value: &str) {
    if !value.is_empty() {
        out.push_str(&format!("{:<12}: {}\n", label, value));
    }
}

pub fn details_text(name: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!("invalid package name: {}", name));
    }
    let index = load_index();
    let installed = db::record(name);
    let cand = index.best(name, "", "");
    let rec: &Record = match (cand, installed.as_ref()) {
        (Some(c), _) => &c.rec,
        (None, Some(i)) => i,
        (None, None) => return Err(format!("{} was not found", name)),
    };

    let mut status = match (db::version(name), cand) {
        (Some(have), Some(c)) if version::compare(c.rec.version(), &have) == Ordering::Greater => {
            format!("installed {} (version {} is available)", have, c.rec.version())
        }
        (Some(have), _) => format!("installed {}", have),
        (None, _) => "not installed".to_string(),
    };
    if freeze::is_frozen(name) {
        status.push_str(", frozen");
    }
    let repository = match cand {
        Some(c) => c.repo.label.clone(),
        None => rec.get("x-repo").to_string(),
    };

    let mut out = String::new();
    row(&mut out, "Name", name);
    row(&mut out, "Status", &status);
    row(&mut out, "Version", rec.version());
    row(&mut out, "Repository", &repository);
    row(&mut out, "Section", rec.get("section"));
    row(&mut out, "Maintainer", rec.get("maintainer"));
    row(&mut out, "Homepage", rec.get("homepage"));
    let size = rec.get("installed-size");
    if !size.is_empty() {
        row(&mut out, "Size", &format!("{} KiB", size));
    }
    row(&mut out, "Depends", &rec.get("depends").replace('\n', " "));
    let mut description = rec.get("description").lines();
    out.push('\n');
    out.push_str(description.next().unwrap_or(""));
    out.push('\n');
    for line in description {
        out.push_str("  ");
        out.push_str(if line == "." { "" } else { line });
        out.push('\n');
    }
    Ok(sanitize(&out))
}

pub fn details(name: &str) -> i32 {
    match details_text(name) {
        Ok(text) => {
            print!("{}", text);
            0
        }
        Err(e) => {
            err(&e);
            1
        }
    }
}

pub fn source_text(name: &str) -> String {
    if !valid_name(name) {
        return "Invalid package name.\n".to_string();
    }
    let index = load_index();
    let mut out = String::new();
    match index.map.get(name) {
        Some(list) => {
            for c in list {
                out.push_str(&format!(
                    "{}  {}\n  {}/{}\n",
                    c.repo.label,
                    c.rec.version(),
                    c.repo.url.trim_end_matches('/'),
                    c.rec.get("filename")
                ));
            }
        }
        None => out.push_str("This package is not in any active repository.\n"),
    }
    sanitize(&out)
}

pub fn versions_text(name: &str) -> String {
    if !valid_name(name) {
        return "Invalid package name.\n".to_string();
    }
    let index = load_index();
    let installed = db::version(name);
    let mut out = String::new();
    if let Some(list) = index.map.get(name) {
        for c in list {
            let mark = if installed.as_deref() == Some(c.rec.version()) { "  [installed]" } else { "" };
            out.push_str(&format!("{}  ({}){}\n", c.rec.version(), c.repo.label, mark));
        }
    } else if let Some(v) = installed {
        out.push_str(&format!("{}  [installed, in no repository]\n", v));
    } else {
        out.push_str("No versions are known.\n");
    }
    sanitize(&out)
}

pub fn readme_text(name: &str) -> String {
    if !valid_name(name) {
        return "Invalid package name.\n".to_string();
    }
    let dir = prefix_dir().join("share/doc").join(name);
    let mut found: Option<PathBuf> = None;
    if let Ok(rd) = fs::read_dir(&dir) {
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();
        found = paths.into_iter().find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.to_lowercase().starts_with("readme"))
                .unwrap_or(false)
        });
    }
    let path = match found {
        Some(p) => p,
        None => return "This package has no readme.\n".to_string(),
    };
    let mut data = Vec::new();
    let read = File::open(&path).and_then(|f| f.take(65536).read_to_end(&mut data));
    if read.is_err() {
        return "The readme cannot be read.\n".to_string();
    }
    if path.extension().and_then(|e| e.to_str()) == Some("gz") {
        let mut out = Vec::new();
        if GzDecoder::new(&data[..]).read_to_end(&mut out).is_ok() {
            data = out;
        }
    }
    sanitize(&String::from_utf8_lossy(&data))
}

pub struct Row {
    pub name: String,
    pub cand: String,
    pub inst: String,
    pub upg: bool,
    pub desc: String,
}

/// Everything the interface lists: every available package and every installed one.
pub fn catalog() -> Vec<Row> {
    let index = load_index();
    let mut rows: BTreeMap<String, Row> = BTreeMap::new();
    for (name, list) in &index.map {
        let best = &list[0];
        let inst = db::version(name).unwrap_or_default();
        let upg = !inst.is_empty() && version::compare(best.rec.version(), &inst) == Ordering::Greater;
        rows.insert(
            name.clone(),
            Row {
                name: name.clone(),
                cand: best.rec.version().to_string(),
                inst,
                upg,
                desc: first_line(best.rec.get("description")),
            },
        );
    }
    for name in db::names() {
        if rows.contains_key(&name) {
            continue;
        }
        let desc = db::record(&name).map(|r| first_line(r.get("description"))).unwrap_or_default();
        rows.insert(
            name.clone(),
            Row { cand: String::new(), inst: db::version(&name).unwrap_or_default(), upg: false, desc, name },
        );
    }
    rows.into_values().collect()
}

// ------------------------------------------------------------------ doctor

pub fn doctor() -> i32 {
    let mut bad = 0;
    let mut report = |good: bool, text: String| {
        if good {
            ok(&text);
        } else {
            err(&text);
            bad += 1;
        }
    };

    report(termcore::prefix().is_some(), "PREFIX is set".to_string());
    report(repos::app_id().is_some(), "TERM_APP_ID is set".to_string());
    report(arch() != "unknown", format!("architecture: {}", arch()));

    let writable = ensure_dirs().is_ok() && fs::write(state_dir().join(".write-test"), "").is_ok();
    let _ = fs::remove_file(state_dir().join(".write-test"));
    report(writable, format!("the package database is writable ({})", state_dir().display()));

    let repo_list = repos::active();
    report(!repo_list.is_empty(), format!("{} repositor{} active", repo_list.len(), if repo_list.len() == 1 { "y" } else { "ies" }));
    for repo in &repo_list {
        let age = fs::metadata(list_file(&repo.label))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok());
        let text = match age {
            Some(a) => format!(
                "{}: {} list, {} day(s) old{}",
                repo.label,
                if repo.key.is_some() { "signed" } else { "unsigned" },
                a.as_secs() / 86400,
                if repo.key.is_none() { " (HTTPS only)" } else { "" }
            ),
            None => format!("{}: no list yet; run: tn gp:update", repo.label),
        };
        report(age.is_some(), text);
    }
    ok(&format!("{} package(s) installed", db::names().len()));
    if bad > 0 {
        1
    } else {
        0
    }
}