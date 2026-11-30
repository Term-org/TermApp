//! The package manager of tn: repositories, indexes, packages and the database.
//! It needs neither apt nor dpkg.

mod control;
mod db;
mod deb;
mod net;
mod ops;
mod repos;
mod version;

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use termcore::is_tty;

pub use ops::{
    catalog, details, details_text, doctor, files, global, install, is_installed, package_files, readme_text,
    remove, search, source_text, upgrade, versions_text, Row,
};
pub use repos::{community, prefix_dir, state_dir, toggle};

static YES: AtomicBool = AtomicBool::new(false);

pub fn set_yes(value: bool) {
    YES.store(value, Ordering::Relaxed);
}

/// Asks a yes/no question. -y answers yes; without a terminal the answer is no.
pub(crate) fn confirm(question: &str) -> bool {
    if YES.load(Ordering::Relaxed) {
        return true;
    }
    if !is_tty(0) {
        eprintln!("{} (answer with -y to accept without a terminal)", question);
        return false;
    }
    print!("{} [y/N] ", question);
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}