//! Opening a .deb and putting its files into the prefix.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use flate2::read::GzDecoder;
use termcore::{home, prefix, tmpdir, token};
use xz2::read::XzDecoder;

use super::repos::{app_id, Kind};

const TERMUX_USR: &str = "/data/data/com.termux/files/usr";
const TERMUX_HOME: &str = "/data/data/com.termux/files/home";

pub struct Unpacked {
    pub files: Vec<String>,
    pub conffiles: Vec<String>,
    pub shadows: Vec<(String, String)>,
    pub scripts: Vec<String>,
    pub elf: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Dir,
    File,
    Link,
}

fn io_err(e: io::Error) -> String {
    format!("I/O error: {}", e)
}

fn decoder<'a, R: Read + 'a>(name: &str, reader: R) -> Result<Box<dyn Read + 'a>, String> {
    if name.ends_with(".xz") {
        Ok(Box::new(XzDecoder::new(reader)))
    } else if name.ends_with(".gz") {
        Ok(Box::new(GzDecoder::new(reader)))
    } else if name.ends_with(".tar") {
        Ok(Box::new(reader))
    } else {
        Err(format!("unsupported compression of {}", name))
    }
}

pub fn remove_tree(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_dir() && !meta.file_type().is_symlink() {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            if let Ok(rd) = fs::read_dir(path) {
                for entry in rd.flatten() {
                    remove_tree(&entry.path());
                }
            }
            let _ = fs::remove_dir(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

fn walk(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, Item)>) -> Result<(), String> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir).map_err(io_err)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(io_err)?;
        let rel = match path.strip_prefix(base) {
            Ok(r) => r.to_path_buf(),
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() {
            out.push((rel, Item::Link));
        } else if meta.is_dir() {
            out.push((rel, Item::Dir));
            walk(base, &path, out)?;
        } else if meta.is_file() {
            out.push((rel, Item::File));
        }
    }
    Ok(())
}

fn ensure_dir(dest: &Path, src: &Path) -> Result<(), String> {
    match fs::metadata(dest) {
        Ok(m) if m.is_dir() => return Ok(()),
        Ok(_) => return Err(format!("{} is not a directory", dest.display())),
        Err(_) => {}
    }
    fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {}", dest.display(), e))?;
    if let Ok(m) = fs::metadata(src) {
        let _ = fs::set_permissions(dest, fs::Permissions::from_mode((m.permissions().mode() & 0o777) | 0o700));
    }
    Ok(())
}

fn move_into_place(src: &Path, dest: &Path) -> Result<(), String> {
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    let meta = fs::symlink_metadata(src).map_err(io_err)?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(src).map_err(io_err)?;
        symlink(target, dest).map_err(io_err)?;
    } else {
        fs::copy(src, dest).map_err(|e| format!("cannot write {}: {}", dest.display(), e))?;
        fs::set_permissions(dest, meta.permissions()).map_err(io_err)?;
    }
    let _ = fs::remove_file(src);
    Ok(())
}

/// Termux files mention /data/data/com.termux. Text files get the paths of this app; programs cannot
/// be changed. Returns true for a compiled program.
fn prepare_file(path: &Path, prefix: &Path, home: &Path) -> Result<bool, String> {
    let meta = fs::metadata(path).map_err(io_err)?;
    let mut head = vec![0u8; 8192usize.min(meta.len() as usize)];
    {
        let mut file = File::open(path).map_err(io_err)?;
        file.read_exact(&mut head).map_err(io_err)?;
    }
    if head.starts_with(b"\x7fELF") {
        return Ok(true);
    }
    if meta.len() > 2 * 1024 * 1024 || head.contains(&0) {
        return Ok(false);
    }
    let data = fs::read(path).map_err(io_err)?;
    let text = match String::from_utf8(data) {
        Ok(t) => t,
        Err(_) => return Ok(false),
    };
    if !text.contains("/data/data/com.termux") {
        return Ok(false);
    }
    let changed = text
        .replace(TERMUX_USR, &prefix.to_string_lossy())
        .replace(TERMUX_HOME, &home.to_string_lossy());
    let mode = meta.permissions().mode();
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).map_err(io_err)?;
    fs::write(path, changed).map_err(io_err)?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o7777)).map_err(io_err)?;
    Ok(false)
}

fn prepare_link(path: &Path, prefix: &Path, home: &Path) -> Result<(), String> {
    let target = fs::read_link(path).map_err(io_err)?;
    let text = target.to_string_lossy().to_string();
    if text.starts_with("/data/data/com.termux") {
        let changed = text
            .replace(TERMUX_USR, &prefix.to_string_lossy())
            .replace(TERMUX_HOME, &home.to_string_lossy());
        fs::remove_file(path).map_err(io_err)?;
        symlink(changed, path).map_err(io_err)?;
    }
    Ok(())
}

pub fn unpack(
    deb: &Path,
    kind: Kind,
    pkg: &str,
    owners: &HashMap<String, String>,
    previous_conf: &HashSet<String>,
) -> Result<Unpacked, String> {
    let file = File::open(deb).map_err(|e| format!("cannot open {}: {}", deb.display(), e))?;
    let mut reader = BufReader::new(file);
    let mut magic = [0u8; 8];
    reader.read_exact(&mut magic).map_err(io_err)?;
    if &magic != b"!<arch>\n" {
        return Err("this is not a deb package".to_string());
    }
    let staging = tmpdir().join(format!("tn-{}", token()));
    fs::create_dir_all(&staging).map_err(|e| format!("cannot create {}: {}", staging.display(), e))?;
    let result = unpack_into(&mut reader, &staging, kind, pkg, owners, previous_conf);
    remove_tree(&staging);
    result
}

fn unpack_into(
    reader: &mut BufReader<File>,
    staging: &Path,
    kind: Kind,
    pkg: &str,
    owners: &HashMap<String, String>,
    previous_conf: &HashSet<String>,
) -> Result<Unpacked, String> {
    let mut conffiles_raw = String::new();
    let mut scripts: Vec<String> = Vec::new();
    let mut have_data = false;

    loop {
        let mut header = [0u8; 60];
        let first = reader.read(&mut header[..1]).map_err(io_err)?;
        if first == 0 {
            break;
        }
        reader.read_exact(&mut header[1..]).map_err(io_err)?;
        if &header[58..60] != b"`\n" {
            return Err("the deb package is damaged".to_string());
        }
        let name = String::from_utf8_lossy(&header[0..16]).trim().trim_end_matches('/').to_string();
        let size: u64 = String::from_utf8_lossy(&header[48..58])
            .trim()
            .parse()
            .map_err(|_| "the deb package is damaged".to_string())?;

        {
            let mut member = (&mut *reader).take(size);
            if name.starts_with("control.tar") {
                let decoded = decoder(&name, &mut member)?;
                let mut archive = tar::Archive::new(decoded);
                for entry in archive.entries().map_err(io_err)? {
                    let mut entry = entry.map_err(io_err)?;
                    let path = entry.path().map_err(io_err)?.to_string_lossy().trim_start_matches("./").to_string();
                    match path.as_str() {
                        "conffiles" => {
                            entry.read_to_string(&mut conffiles_raw).map_err(io_err)?;
                        }
                        "preinst" | "postinst" | "prerm" | "postrm" => scripts.push(path),
                        _ => {}
                    }
                }
            } else if name.starts_with("data.tar") {
                let decoded = decoder(&name, &mut member)?;
                let mut archive = tar::Archive::new(decoded);
                archive.set_preserve_permissions(true);
                archive.unpack(staging).map_err(|e| format!("unpacking failed: {}", e))?;
                have_data = true;
            }
            io::copy(&mut member, &mut io::sink()).map_err(io_err)?;
        }
        if size % 2 == 1 {
            let mut pad = [0u8; 1];
            reader.read_exact(&mut pad).map_err(io_err)?;
        }
    }
    if !have_data {
        return Err("the deb package has no data".to_string());
    }

    let app = app_id().ok_or_else(|| "TERM_APP_ID is not set".to_string())?;
    let prefix_dir = prefix().ok_or_else(|| "PREFIX is not set".to_string())?;
    let home_dir = home();
    let termux = kind == Kind::Termux;
    let root_rel = if termux {
        "data/data/com.termux/files/usr".to_string()
    } else {
        format!("data/data/{}/files/rootdir/usr", app)
    };
    let root = staging.join(&root_rel);
    if !root.is_dir() {
        return Err(format!("the package has no files for {} (it was built for another application id)", app));
    }
    if termux && staging.join("data/data/com.termux/files/home").is_dir() {
        eprintln!("  note: files in the home folder of the package were not installed");
    }

    let conf: HashSet<String> = conffiles_raw
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            l.strip_prefix(&format!("/{}/", root_rel)).map(|r| r.to_string())
        })
        .collect();

    let mut items: Vec<(PathBuf, Item)> = Vec::new();
    walk(&root, &root, &mut items)?;

    let mut conflicts: Vec<String> = Vec::new();
    for (rel, item) in &items {
        if *item == Item::Dir {
            continue;
        }
        let rel_s = rel.to_string_lossy().to_string();
        if let Some(owner) = owners.get(&rel_s) {
            if owner != pkg {
                conflicts.push(format!("{} (owned by {})", rel_s, owner));
                continue;
            }
        }
        if let Ok(meta) = fs::symlink_metadata(prefix_dir.join(rel)) {
            if meta.is_dir() && !meta.file_type().is_symlink() {
                conflicts.push(format!("{} is a directory", rel_s));
            }
        }
    }
    if !conflicts.is_empty() {
        return Err(format!("these files conflict with others:\n  {}", conflicts.join("\n  ")));
    }

    let mut files: Vec<String> = Vec::new();
    let mut shadows: Vec<(String, String)> = Vec::new();
    let mut elf = 0usize;
    for (rel, item) in &items {
        let src = root.join(rel);
        let dest = prefix_dir.join(rel);
        if *item == Item::Dir {
            ensure_dir(&dest, &src)?;
            continue;
        }
        let rel_s = rel.to_string_lossy().to_string();
        if conf.contains(&rel_s) && previous_conf.contains(&rel_s) && fs::symlink_metadata(&dest).is_ok() {
            continue;
        }
        if termux {
            if *item == Item::File {
                if prepare_file(&src, &prefix_dir, &home_dir)? {
                    elf += 1;
                }
            } else {
                prepare_link(&src, &prefix_dir, &home_dir)?;
            }
        }
        if let Ok(meta) = fs::symlink_metadata(&dest) {
            if meta.file_type().is_symlink() && !owners.contains_key(&rel_s) {
                if let Ok(target) = fs::read_link(&dest) {
                    if target == Path::new("busybox") {
                        shadows.push((rel_s.clone(), "busybox".to_string()));
                    }
                }
            }
            fs::remove_file(&dest).map_err(|e| format!("cannot replace {}: {}", dest.display(), e))?;
        }
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {}", parent.display(), e))?;
        }
        move_into_place(&src, &dest)?;
        files.push(rel_s);
    }

    Ok(Unpacked { files, conffiles: conf.into_iter().collect(), shadows, scripts, elf })
}