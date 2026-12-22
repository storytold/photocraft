//! Names inside the library. Every name that reaches the file system is rebuilt from a restricted
//! character set ([`clean_component`]), and two source files that end up with the same name are
//! kept apart ([`Names`]).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::MAX_NAME_CHARS;

fn reserved(stem: &str) -> bool {
    let up = stem.split('.').next().unwrap_or_default().to_ascii_uppercase();
    matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((up.starts_with("COM") || up.starts_with("LPT")) && up.len() == 4 && up.chars().last().is_some_and(|c| c.is_ascii_digit()))
}

/// A file or folder name that is safe on Windows, macOS and Linux: letters, digits and
/// ` _-.()+,'` only, no leading or trailing dot or space, no reserved device name, at most
/// [`MAX_NAME_CHARS`] characters, never empty.
pub fn clean_component(name: &str) -> String {
    let mapped: String =
        name.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.' | '(' | ')' | '+' | ',' | '\'') { c } else { '_' }).collect();
    let mut out: String = mapped.trim_matches([' ', '.']).chars().take(MAX_NAME_CHARS).collect();
    out = out.trim_end_matches([' ', '.']).to_string();
    if out.is_empty() {
        out = "_".into();
    }
    if reserved(&out) {
        // Still within the limit, so cleaning a cleaned name changes nothing.
        out.insert(0, '_');
        out = out.chars().take(MAX_NAME_CHARS).collect::<String>().trim_end_matches([' ', '.']).to_string();
    }
    out
}

/// The in-pack paths handed out so far. Paths are compared without case, because the library may be
/// on a file system that does.
#[derive(Default)]
pub(super) struct Names {
    taken: HashSet<String>,
    /// The number to try next for a path that was asked for again, so thousands of files with one
    /// name do not each count up from 2.
    next: HashMap<String, u32>,
}

impl Names {
    /// The cleaned in-pack path for `rel` (`dir/dir/name.ext`), different from every earlier one.
    pub(super) fn claim(&mut self, rel: &[String]) -> String {
        let (dirs, file) = match rel.split_last() {
            Some((file, dirs)) => (dirs, file.as_str()),
            None => (&[][..], "_"),
        };
        let ext = Path::new(file).extension().and_then(|e| e.to_str()).unwrap_or("cube").to_ascii_lowercase();
        let stem = clean_component(Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("_"));
        let dirs: Vec<String> = dirs.iter().map(|d| clean_component(d)).collect();
        let build = |s: &str| {
            let mut parts = dirs.clone();
            parts.push(format!("{s}.{ext}"));
            parts.join("/")
        };
        let first = build(&stem);
        let key = first.to_lowercase();
        if self.taken.insert(key.clone()) {
            return first;
        }
        let n = self.next.entry(key).or_insert(2);
        loop {
            let candidate = build(&format!("{stem} {n}"));
            *n += 1;
            if self.taken.insert(candidate.to_lowercase()) {
                return candidate;
            }
        }
    }
}
